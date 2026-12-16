# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from odoo import fields, models

from ..core.dual_output import rule_matches_carrier


class ZetikPrintRule(models.Model):
    _inherit = "zetik.print.rule"

    carrier_ids = fields.Many2many(
        "delivery.carrier",
        string="Carriers Filter",
        help="Optional filter restricting shipping rules to selected delivery carriers.",
    )
    auto_print_a4_delivery_slip = fields.Boolean(
        string="Auto-Print A4 Delivery Slip",
        default=False,
        help="Trigger the standard Odoo A4 delivery slip PDF alongside thermal label printing.",
    )

    def _matches_delivery_carrier(self, picking):
        self.ensure_one()
        return rule_matches_carrier(
            rule_carrier_ids=self.carrier_ids.ids,
            picking_carrier_id=picking.carrier_id.id if picking and picking.carrier_id else None,
        )

    def _resolve_parallel_a4_report(self):
        self.ensure_one()
        if self.parallel_report_id:
            return self.parallel_report_id
        if self.auto_print_a4_delivery_slip:
            return self.env.ref("stock.action_report_delivery", raise_if_not_found=False)
        return self.env["ir.actions.report"]
