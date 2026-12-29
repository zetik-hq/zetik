# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json

from odoo import _, api, fields, models
from odoo.exceptions import AccessError, UserError

from ..core.chatter import (
    render_failed_badge,
    render_failover_badge,
    render_printed_badge,
)
from ..core.preview import (
    PreviewPayloadError,
    build_lan_fallback_descriptor,
)
from ..core.print_response import failure_text, print_job_values
from ..core.reprint import reprint_reason_with_note
from ..core.zetik_client import ZetikClientError
from .chatter_note import post_chatter_note
from .failed_print import failed_print_action
from .first_print import announce_first_print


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
    next_step = fields.Text(
        string="What to Do",
        readonly=True,
        help="Set when Zetik Edge already has this job and did not print it, so that Retry alone is not enough.",
    )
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
    lan_fallback_eligible = fields.Boolean(
        string="LAN Browser Fallback Eligible",
        default=False,
        readonly=True,
        help="True when a Cloud Relay print failed with 502/timeout and can be retried directly from the operator browser over LAN.",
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

    def _failure_text(self):
        """What to show to the operator of a failed job: its error, then what to do if Retry cannot help."""
        self.ensure_one()
        return failure_text(self.error_message, self.next_step)

    def _render_chatter_badge(self, *, identifier_label=None):
        """Render the HTML Chatter audit badge for this print job's current state."""
        self.ensure_one()
        pool_name = self.pool_id.name if self.pool_id else "n/a"
        if self.status == "failed":
            station_url = self.edge_node_id._effective_station_url() if self.edge_node_id else None
            return render_failed_badge(
                pool_name=pool_name,
                idempotency_key=self.idempotency_key,
                error_message=self.error_message or "Unknown error",
                station_url=station_url,
                next_step=self.next_step or None,
            )

        printed_map = {}
        if self.printed_by_printer_json:
            try:
                printed_map = json.loads(self.printed_by_printer_json)
            except ValueError:
                printed_map = {}

        failovers = []
        if self.failover_summary:
            try:
                failovers = json.loads(self.failover_summary)
            except ValueError:
                failovers = []

        if self.has_failover:
            return render_failover_badge(
                job_id=self.remote_job_id or str(self.id),
                pool_name=pool_name,
                total_labels=self.total_labels,
                printed_by_printer=printed_map,
                failovers=failovers,
                ledger_ref=self.ledger_ref or None,
                identifier_label=identifier_label,
            )

        return render_printed_badge(
            job_id=self.remote_job_id or str(self.id),
            pool_name=pool_name,
            total_labels=self.total_labels,
            printed_by_printer=printed_map,
            deduplicated=(self.status == "deduplicated"),
            ledger_ref=self.ledger_ref or None,
            identifier_label=identifier_label,
        )

    def _apply_edge_print_response(self, response, item_count):
        """Record the answer of `zetik-edge` to a new attempt of this failed job and post the Chatter badge."""
        self.ensure_one()
        values = print_job_values(response, item_count)
        if values["status"] == "failed" and self.error_message:
            # The answer never says why a job failed. The error of an earlier attempt may.
            del values["error_message"]
        self.sudo().write(values)

        post_chatter_note(self._get_source_record(), self._render_chatter_badge())
        announce_first_print(self, response)

    def _reprint_audit_values(self):
        """What `zetik-edge` records about a reprint: its reason, and who asked for it, not who clicks Retry."""
        self.ensure_one()
        if not self.is_reprint:
            return {}
        requester = self.sudo().requested_by_id
        return {
            "reprint_reason": reprint_reason_with_note(self.reprint_reason or "", self.reprint_note),
            "reprint_operator": requester.name or requester.login or None,
        }

    def action_get_lan_fallback_descriptor(self):
        """Return a direct LAN dispatch descriptor for a Cloud Relay 502/timeout failed job."""
        self.ensure_one()
        if self.status != "failed" or not self.lan_fallback_eligible:
            return False
        node_sudo = self.edge_node_id.sudo()
        if node_sudo.connection_mode != "cloud_relay" or not node_sudo.edge_url or not node_sudo.api_key:
            return False
        if not self.payload_json:
            return False

        items = json.loads(self.payload_json)
        try:
            descriptor = build_lan_fallback_descriptor(
                job_id=self.id,
                edge_url=node_sudo.edge_url,
                pool_id=self.pool_id.pool_id,
                idempotency_key=self.idempotency_key,
                items=items,
                api_key=node_sudo.api_key,
                template_commit_id=self.template_commit_id or None,
                payload_format=self.payload_format or "ZPL2",
                height_um=self.template_id.height_um if self.template_id and self.template_id.height_um else None,
                gap_um=self.template_id.gap_um if self.template_id and self.template_id.gap_um else None,
                **self._reprint_audit_values(),
            )
        except PreviewPayloadError:
            return False
        descriptor["pool_name"] = self.pool_id.name
        descriptor["station_url"] = node_sudo._effective_station_url()
        return descriptor

    def action_report_lan_fallback_result(self, response_payload):
        """Record the answer of `zetik-edge` to a direct LAN print from the browser and update Chatter."""
        self.ensure_one()
        if self.status != "failed":
            return {"status": self.status, "job_id": self.id, "updated": False}
        if not isinstance(response_payload, dict):
            raise UserError(_("Invalid LAN fallback response payload."))
        items = json.loads(self.payload_json) if self.payload_json else []
        self._apply_edge_print_response(response_payload, len(items) or 1)
        return {
            "status": self.status,
            "job_id": self.id,
            "remote_job_id": self.remote_job_id,
            "total_labels": self.total_labels,
            "updated": True,
            "error": self._failure_text() or False,
        }

    def action_retry(self):
        """Retry a FAILED print job using its exact original `Idempotency-Key` and payload.

        `zetik-edge` prints a job only once: if it already has this one, it answers with what became of it.
        """
        fallback_job_ids = []
        reasons = []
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
                        **job._reprint_audit_values(),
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
                        **job._reprint_audit_values(),
                    )
            except (ZetikClientError, UserError) as err:
                error_text = str(err)
                fallback_eligible = node._can_fall_back_to_lan(err)
                values = {"lan_fallback_eligible": fallback_eligible}
                if not job.next_step:
                    values["error_message"] = error_text
                job.sudo().write(values)
                if fallback_eligible:
                    fallback_job_ids.append(job.id)
                elif job.next_step:
                    # Zetik Edge already has this job, so the job keeps its error and what to do.
                    # Only this message tells about the attempt that just failed.
                    reasons.append(failure_text(error_text, job.next_step))
                post_chatter_note(source_record, job._render_chatter_badge())
                continue

            job._apply_edge_print_response(response, len(items))
            if job.status == "failed":
                reasons.append(job._failure_text())
        if reasons or fallback_job_ids:
            return failed_print_action(_("Retry Did Not Print"), reasons, fallback_job_ids)
        return True

    def action_open_reprint_wizard(self):
        """Open the supervisor-only Controlled Reprint wizard for this print job."""
        self.ensure_one()
        if not self.env.user.has_group("odoo_zetik_print.group_zetik_supervisor"):
            raise AccessError(
                _("Only Zetik Supervisors can initiate a Controlled Reprint.")
            )
        if self.status not in ("completed", "deduplicated"):
            raise UserError(
                _("Controlled Reprint is only available for completed or deduplicated jobs. Use Retry for failed jobs.")
            )
        return {
            "type": "ir.actions.act_window",
            "name": _("Controlled Reprint"),
            "res_model": "zetik.reprint.wizard",
            "view_mode": "form",
            "target": "new",
            "context": {
                "default_job_id": self.id,
                "default_pool_id": self.pool_id.id,
            },
        }
