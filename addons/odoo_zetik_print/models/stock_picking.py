# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import logging

from odoo import _, fields, models
from odoo.exceptions import UserError

_logger = logging.getLogger(__name__)


class StockPicking(models.Model):
    _inherit = "stock.picking"

    zetik_print_job_count = fields.Integer(
        string="Zetik Print Jobs",
        compute="_compute_zetik_print_job_count",
    )

    def _compute_zetik_print_job_count(self):
        Job = self.env["zetik.print.job"].sudo()
        for picking in self:
            picking.zetik_print_job_count = Job.search_count(
                [("res_model", "=", "stock.picking"), ("res_id", "=", picking.id)]
            )

    def _matching_zetik_rules(self, trigger_event):
        self.ensure_one()
        rules = self.env["zetik.print.rule"].search(
            [
                ("active", "=", True),
                ("model_name", "=", "stock.picking"),
                ("trigger_event", "=", trigger_event),
            ],
            order="sequence, id",
        )
        return rules.filtered(
            lambda r: not r.picking_type_ids or self.picking_type_id in r.picking_type_ids
        )

    def button_validate(self):
        """Run standard Odoo validation and trigger non-blocking automatic Zetik label printing."""
        res = super().button_validate()
        for picking in self:
            if picking.state != "done":
                continue
            rules = picking._matching_zetik_rules("on_validate")
            for rule in rules:
                try:
                    rule.dispatch_for_record(picking, raise_on_error=False)
                except Exception:  # pragma: no cover - defensive guard so validation never blocks
                    _logger.exception(
                        "Unexpected Zetik auto-print error on stock.picking(%s) with rule %s",
                        picking.id,
                        rule.id,
                    )
        return res

    def action_put_in_pack(self):
        """Hook Put in Pack to allocate/validate SSCC-18 and print GS1-128 pallet labels non-blockingly."""
        res = super().action_put_in_pack()
        if hasattr(res, "_name") and res._name == "stock.quant.package":
            picking = self[:1]
            rules = res._matching_zetik_package_rules("on_pack", picking=picking)
            if rules:
                try:
                    res.action_zetik_allocate_and_print(
                        picking=picking,
                        rule=rules,
                        raise_on_error=False,
                    )
                except Exception:  # pragma: no cover - defensive guard so packing never blocks
                    _logger.exception(
                        "Unexpected Zetik auto-pack SSCC print error on stock.quant.package(%s)",
                        res.id,
                    )
        return res

    def action_zetik_print(self):
        """Manually dispatch Zetik labels for the selected stock pickings."""
        jobs = self.env["zetik.print.job"]
        for picking in self:
            rules = picking._matching_zetik_rules("manual")
            if not rules:
                rules = picking._matching_zetik_rules("on_validate")
            if not rules:
                raise UserError(
                    _(
                        "No active Zetik Print Rule is configured for stock.picking "
                        "(operation type: %s)."
                    )
                    % (picking.picking_type_id.display_name or _("Any"))
                )
            for rule in rules:
                jobs |= rule.dispatch_for_record(picking, raise_on_error=False)
        fallback_jobs = jobs.filtered(lambda j: j.status == "failed" and j.lan_fallback_eligible)
        if fallback_jobs:
            return {
                "type": "ir.actions.client",
                "tag": "zetik_lan_fallback_dispatch",
                "params": {"job_ids": fallback_jobs.ids},
            }
        return True

    def action_zetik_relabel_gs1_datamatrix(self):
        """On-the-fly GS1 DataMatrix relabeling for damaged supplier cartons."""
        jobs = self.env["zetik.print.job"]
        for picking in self:
            rules = picking._matching_zetik_rules("manual")
            if not rules:
                rules = picking._matching_zetik_rules("on_validate")
            if not rules:
                raise UserError(
                    _("No active Zetik Print Rule is configured for GS1 DataMatrix relabeling.")
                )
            for rule in rules:
                jobs |= rule.dispatch_for_record(
                    picking,
                    extra_variables={"relabel_mode": "gs1_datamatrix"},
                    raise_on_error=False,
                )
        fallback_jobs = jobs.filtered(lambda j: j.status == "failed" and j.lan_fallback_eligible)
        if fallback_jobs:
            return {
                "type": "ir.actions.client",
                "tag": "zetik_lan_fallback_dispatch",
                "params": {"job_ids": fallback_jobs.ids},
            }
        return True

    def action_view_zetik_print_jobs(self):
        """Open the Zetik Print Jobs list filtered to this picking."""
        self.ensure_one()
        return {
            "type": "ir.actions.act_window",
            "name": _("Zetik Print Jobs"),
            "res_model": "zetik.print.job",
            "view_mode": "list,form",
            "domain": [("res_model", "=", "stock.picking"), ("res_id", "=", self.id)],
            "context": {"default_res_model": "stock.picking", "default_res_id": self.id},
        }
