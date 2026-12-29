# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json

from odoo import _, api, fields, models
from odoo.exceptions import AccessError, UserError

from ..core.chatter import render_reprint_badge
from ..core.print_response import print_job_values
from ..core.reprint import (
    REPRINT_REASON_CHOICES,
    ReprintPermissionError,
    ReprintValidationError,
    build_reprint_dispatch_plan,
    reprint_reason_with_note,
)
from ..core.zetik_client import ZetikClientError
from .chatter_note import post_chatter_note
from .failed_print import failed_print_action
from .first_print import announce_first_print


class ZetikReprintWizard(models.TransientModel):
    _name = "zetik.reprint.wizard"
    _description = "Zetik Supervisor Controlled Reprint Wizard"

    job_id = fields.Many2one(
        "zetik.print.job",
        string="Original Print Job",
        required=True,
        readonly=True,
        ondelete="cascade",
    )
    res_model = fields.Char(related="job_id.res_model", readonly=True)
    res_id = fields.Integer(related="job_id.res_id", readonly=True)
    edge_node_id = fields.Many2one(related="job_id.edge_node_id", readonly=True)
    pool_id = fields.Many2one(
        "zetik.printer.pool",
        string="Target Printer Pool",
        required=True,
        domain="[('edge_node_id', '=', edge_node_id)]",
    )
    reason = fields.Selection(
        selection=list(REPRINT_REASON_CHOICES),
        string="Reprint Reason",
        required=True,
        help="Mandatory compliance reason recorded in both Odoo Chatter and zetik-edge print_ledger.",
    )
    note = fields.Text(
        string="Supervisor Note",
        help="Optional operator/dock context recorded alongside the controlled reprint audit entry.",
    )

    @api.model
    def default_get(self, fields_list):
        if not self.env.user.has_group("odoo_zetik_print.group_zetik_supervisor"):
            raise AccessError(
                _("Only Zetik Supervisors can open the Controlled Reprint wizard.")
            )
        res = super().default_get(fields_list)
        job_id = res.get("job_id") or self.env.context.get("default_job_id")
        if job_id:
            job = self.env["zetik.print.job"].browse(job_id).exists()
            if job and not res.get("pool_id"):
                res["pool_id"] = job.pool_id.id
        return res

    def action_confirm_reprint(self):
        """Authorize and dispatch an identical controlled reprint with a distinct reprint Idempotency-Key."""
        self.ensure_one()
        is_supervisor = self.env.user.has_group("odoo_zetik_print.group_zetik_supervisor")
        job = self.job_id

        try:
            original_items = json.loads(job.payload_json) if job.payload_json else []
        except ValueError as err:
            raise UserError(_("Original print job payload is malformed JSON.")) from err

        Job = self.env["zetik.print.job"].sudo()
        existing_reprints = Job.search_count(
            [
                ("res_model", "=", job.res_model),
                ("res_id", "=", job.res_id),
                ("is_reprint", "=", True),
            ]
        )

        try:
            plan = build_reprint_dispatch_plan(
                db_name=self.env.cr.dbname,
                res_model=job.res_model,
                res_id=job.res_id,
                existing_reprint_count=existing_reprints,
                is_supervisor=is_supervisor,
                reason=self.reason,
                note=self.note or "",
                operator_name=self.env.user.name or self.env.user.login,
                original_items=original_items,
            )
        except ReprintPermissionError as err:
            raise AccessError(str(err)) from err
        except ReprintValidationError as err:
            raise UserError(str(err)) from err

        pool = self.pool_id or job.pool_id
        node = pool.edge_node_id
        commit_id = job.template_commit_id or None
        height_um = job.template_id.height_um if job.template_id else None
        gap_um = job.template_id.gap_um if job.template_id else None

        reprint_vals = {
            "res_model": job.res_model,
            "res_id": job.res_id,
            "rule_id": job.rule_id.id if job.rule_id else False,
            "edge_node_id": node.id,
            "pool_id": pool.id,
            "routing_level": "supervisor_reprint",
            "template_id": job.template_id.id if job.template_id else False,
            "template_commit_id": commit_id or "",
            "payload_format": job.payload_format or "ZPL2",
            "idempotency_key": plan.idempotency_key,
            "payload_json": json.dumps(plan.items, sort_keys=True),
            "is_reprint": True,
            "reprint_reason": plan.reason_label,
            "reprint_note": plan.note or False,
            "requested_by_id": self.env.user.id,
        }

        reprint_reason_audit = reprint_reason_with_note(plan.reason_label, plan.note)
        source_record = job._get_source_record()
        try:
            client = node._build_client()
            if len(plan.items) == 1:
                response = client.print_single(
                    pool_id=pool.pool_id,
                    idempotency_key=plan.idempotency_key,
                    variables=plan.items[0].get("variables") or {},
                    template_commit_id=commit_id,
                    format=job.payload_format or "ZPL2",
                    quantity=1,
                    height_um=height_um or None,
                    gap_um=gap_um or None,
                    reprint_reason=reprint_reason_audit,
                    reprint_operator=plan.operator_name,
                )
            else:
                response = client.print_batch(
                    pool_id=pool.pool_id,
                    idempotency_key=plan.idempotency_key,
                    items=plan.items,
                    template_commit_id=commit_id,
                    format=job.payload_format or "ZPL2",
                    height_um=height_um or None,
                    gap_um=gap_um or None,
                    reprint_reason=reprint_reason_audit,
                    reprint_operator=plan.operator_name,
                )
        except (ZetikClientError, UserError) as err:
            error_text = str(err)
            fallback_eligible = node._can_fall_back_to_lan(err)
            reprint_vals.update(
                {
                    "status": "failed",
                    "total_labels": 0,
                    "error_message": error_text,
                    "lan_fallback_eligible": fallback_eligible,
                }
            )
            failed_job = Job.create(reprint_vals)
            post_chatter_note(source_record, failed_job._render_chatter_badge())
            return failed_print_action(
                _("Controlled Reprint Failed"),
                reasons=[] if fallback_eligible else [error_text],
                fallback_job_ids=failed_job.ids if fallback_eligible else [],
            )

        reprint_vals.update(print_job_values(response, len(plan.items)))
        new_job = Job.create(reprint_vals)
        if new_job.status == "failed":
            post_chatter_note(source_record, new_job._render_chatter_badge())
            return failed_print_action(_("Controlled Reprint Failed"), reasons=[new_job._failure_text()])

        post_chatter_note(
            source_record,
            render_reprint_badge(
                job_id=new_job.name,
                pool_name=pool.name,
                idempotency_key=plan.idempotency_key,
                operator_name=plan.operator_name,
                reason_label=plan.reason_label,
                note=plan.note or None,
                total_labels=new_job.total_labels,
                ledger_ref=new_job.ledger_ref or None,
            ),
        )
        announce_first_print(new_job, response)

        return {
            "type": "ir.actions.act_window",
            "name": _("Controlled Reprint Job"),
            "res_model": "zetik.print.job",
            "res_id": new_job.id,
            "view_mode": "form",
            "target": "current",
        }
