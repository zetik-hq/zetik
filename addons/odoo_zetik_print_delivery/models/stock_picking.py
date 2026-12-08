# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import logging

from odoo import models

from ..core.dual_output import orchestrate_dual_output

_logger = logging.getLogger(__name__)


class StockPicking(models.Model):
    _inherit = "stock.picking"

    def _matching_zetik_rules(self, trigger_event):
        rules = super()._matching_zetik_rules(trigger_event)
        return rules.filtered(lambda r: r._matches_delivery_carrier(self))

    def _dispatch_dual_output_for_rules(self, rules):
        """Dispatch thermal Zetik labels and optional parallel A4 delivery slip report."""
        self.ensure_one()
        jobs = self.env["zetik.print.job"]
        a4_action = None

        for rule in rules:
            report = rule._resolve_parallel_a4_report()

            def _thermal(active_rule=rule):
                return active_rule.dispatch_for_record(self, raise_on_error=False)

            def _a4(active_report=report):
                if not active_report:
                    return None
                return active_report.report_action(self)

            outcome = orchestrate_dual_output(
                dispatch_thermal_fn=_thermal,
                trigger_a4_report_fn=_a4 if report else None,
            )
            if outcome.thermal_result:
                jobs |= outcome.thermal_result
            if outcome.a4_action and not a4_action:
                a4_action = outcome.a4_action
            for err in outcome.errors:
                _logger.warning("Dual-output warning on stock.picking(%s): %s", self.id, err)

        return jobs, a4_action

    def send_to_shipper(self):
        """Trigger non-blocking Zetik shipping labels when confirming a carrier shipment."""
        res = super().send_to_shipper()
        for picking in self:
            rules = picking._matching_zetik_rules("on_validate")
            if rules:
                picking._dispatch_dual_output_for_rules(rules)
        return res

    def action_zetik_print(self):
        """Manual print action supporting synchronized dual thermal + A4 delivery slip output."""
        jobs = self.env["zetik.print.job"]
        a4_action = None
        for picking in self:
            rules = picking._matching_zetik_rules("manual")
            if not rules:
                rules = picking._matching_zetik_rules("on_validate")
            if not rules:
                return super().action_zetik_print()
            picking_jobs, picking_a4 = picking._dispatch_dual_output_for_rules(rules)
            jobs |= picking_jobs
            if picking_a4 and not a4_action:
                a4_action = picking_a4

        fallback_jobs = jobs.filtered(lambda j: j.status == "failed" and j.lan_fallback_eligible)
        if fallback_jobs:
            return {
                "type": "ir.actions.client",
                "tag": "zetik_lan_fallback_dispatch",
                "params": {"job_ids": fallback_jobs.ids},
            }
        if a4_action:
            return a4_action
        return True
