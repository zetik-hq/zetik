# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json

from markupsafe import Markup
from odoo import _, api, fields, models
from odoo.exceptions import UserError

from ..core.chatter import (
    render_failed_badge,
    render_failover_badge,
    render_printed_badge,
)
from ..core.zetik_client import ZetikClientError


class ZetikPrintJob(models.Model):
    _name = "zetik.print.job"
    _description = "Zetik Print Job Audit Log"
    _order = "create_date desc, id desc"

    name = fields.Char(compute="_compute_name", store=True)
    res_model = fields.Char(string="Source Model", required=True, index=True, readonly=True)
    res_id = fields.Integer(string="Source Record ID", required=True, index=True, readonly=True)
    rule_id = fields.Many2one("zetik.print.rule", string="Mapping Rule", ondelete="set null", readonly=True)
    edge_node_id = fields.Many2one("zetik.edge.node", string="Edge Node", required=True, ondelete="restrict", readonly=True)
    pool_id = fields.Many2one("zetik.printer.pool", string="Printer Pool", required=True, ondelete="restrict", readonly=True)
    routing_level = fields.Char(string="Routing Cascade Level", readonly=True)
    template_id = fields.Many2one("zetik.template", string="Template", ondelete="set null", readonly=True)
    template_commit_id = fields.Char(string="Template Commit ID", readonly=True)
    payload_format = fields.Char(string="Protocol Format", default="ZPL2", readonly=True)
    idempotency_key = fields.Char(string="Idempotency-Key", required=True, index=True, readonly=True)
    remote_job_id = fields.Char(string="Edge Job ID", index=True, readonly=True)
    status = fields.Selection(
        selection=[
            ("completed", "Completed"),
            ("deduplicated", "Deduplicated"),
            ("failed", "Failed"),
        ],
        required=True,
        readonly=True,
    )
    total_labels = fields.Integer(string="Labels Printed", default=0, readonly=True)
    printed_by_printer_json = fields.Text(string="Printed by Printer", readonly=True)
    has_failover = fields.Boolean(string="Auto-Failover Triggered", default=False, readonly=True)
    failover_summary = fields.Text(string="Failover Details", readonly=True)
    ledger_ref = fields.Char(string="Ledger Reference", readonly=True)
    error_message = fields.Text(string="Error Message", readonly=True)
    payload_json = fields.Text(string="Dispatched Payload JSON", readonly=True)
    is_reprint = fields.Boolean(string="Controlled Reprint", default=False, readonly=True)
    reprint_reason = fields.Char(string="Reprint Reason", readonly=True)
    reprint_note = fields.Text(string="Reprint Note", readonly=True)
    requested_by_id = fields.Many2one(
        "res.users",
        string="Requested By",
        default=lambda self: self.env.user,
        readonly=True,
    )

    @api.depends("remote_job_id", "idempotency_key")
    def _compute_name(self):
        for job in self:
            job.name = job.remote_job_id or job.idempotency_key or f"Job #{job.id}"

    def _get_source_record(self):
        self.ensure_one()
        if self.res_model and self.res_id and self.res_model in self.env:
            return self.env[self.res_model].browse(self.res_id).exists()
        return None

    def action_retry(self):
        """Retry a FAILED print job using its exact original `Idempotency-Key` and payload."""
        for job in self:
            if job.status != "failed":
                raise UserError(_("Only FAILED print jobs can be retried."))
            if not job.payload_json:
                raise UserError(_("Cannot retry job '%s': stored payload is empty.") % job.name)

            items = json.loads(job.payload_json)
            node = job.edge_node_id
            pool = job.pool_id
            commit_id = job.template_commit_id or None
            height_um = job.template_id.height_um if job.template_id else None
            gap_um = job.template_id.gap_um if job.template_id else None
            source_record = job._get_source_record()

            try:
                client = node._build_client()
                if len(items) == 1:
                    response = client.print_single(
                        pool_id=pool.pool_id,
                        idempotency_key=job.idempotency_key,
                        variables=items[0].get("variables") or {},
                        template_commit_id=commit_id,
                        format=job.payload_format or "ZPL2",
                        quantity=1,
                        height_um=height_um or None,
                        gap_um=gap_um or None,
                    )
                else:
                    response = client.print_batch(
                        pool_id=pool.pool_id,
                        idempotency_key=job.idempotency_key,
                        items=items,
                        template_commit_id=commit_id,
                        format=job.payload_format or "ZPL2",
                        height_um=height_um or None,
                        gap_um=gap_um or None,
                    )
            except (ZetikClientError, UserError) as err:
                error_text = str(err)
                job.sudo().write({"error_message": error_text})
                if source_record and hasattr(source_record, "message_post"):
                    source_record.message_post(
                        body=Markup(
                            render_failed_badge(
                                pool_name=pool.name,
                                idempotency_key=job.idempotency_key,
                                error_message=error_text,
                                station_url=node._effective_station_url(),
                            )
                        ),
                        subtype_xmlid="mail.mt_note",
                    )
                continue

            failovers = response.get("failovers") or []
            deduplicated = bool(response.get("deduplicated"))
            printed_by_printer = response.get("printed_by_printer") or {}
            total_labels = int(response.get("total_labels") or len(items))
            remote_job_id = str(response.get("job_id") or "")
            ledger_ref = str(response.get("ledger_ref") or response.get("ledger_hash") or "")

            job.sudo().write(
                {
                    "remote_job_id": remote_job_id,
                    "status": "deduplicated" if deduplicated else "completed",
                    "total_labels": total_labels,
                    "printed_by_printer_json": json.dumps(printed_by_printer, sort_keys=True),
                    "has_failover": bool(failovers),
                    "failover_summary": json.dumps(failovers, sort_keys=True) if failovers else False,
                    "ledger_ref": ledger_ref or False,
                    "error_message": False,
                }
            )

            if source_record and hasattr(source_record, "message_post"):
                if failovers:
                    badge_html = render_failover_badge(
                        job_id=remote_job_id,
                        pool_name=pool.name,
                        total_labels=total_labels,
                        printed_by_printer=printed_by_printer,
                        failovers=failovers,
                        ledger_ref=ledger_ref or None,
                    )
                else:
                    badge_html = render_printed_badge(
                        job_id=remote_job_id,
                        pool_name=pool.name,
                        total_labels=total_labels,
                        printed_by_printer=printed_by_printer,
                        deduplicated=deduplicated,
                        ledger_ref=ledger_ref or None,
                    )
                source_record.message_post(
                    body=Markup(badge_html),
                    subtype_xmlid="mail.mt_note",
                )
        return True
