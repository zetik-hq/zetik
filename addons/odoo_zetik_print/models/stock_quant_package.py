# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import logging

from odoo import _, api, fields, models
from odoo.exceptions import UserError, ValidationError

from ..core.chatter import render_printed_badge
from ..core.sscc import (
    SsccValidationError,
    build_package_sync_values,
    resolve_package_sscc,
    validate_sscc18,
)
from ..core.zetik_client import ZetikClientError
from .chatter_note import post_chatter_note
from .failed_print import failed_print_action
from .read_access import can_read_print_rules, check_read_access

_logger = logging.getLogger(__name__)


class StockQuantPackage(models.Model):
    _name = "stock.quant.package"
    _inherit = ["stock.quant.package", "mail.thread"]

    zetik_sscc = fields.Char(
        string="GS1 SSCC-18",
        index=True,
        copy=False,
        tracking=True,
        help="Validated 18-digit GS1 Serial Shipping Container Code (AI 00), unique per company.",
    )
    zetik_print_job_count = fields.Integer(
        string="Zetik Print Jobs",
        compute="_compute_zetik_print_job_count",
    )

    # Odoo 19 ignores `_sql_constraints`. Both forms create the same constraint.
    if hasattr(models, "Constraint"):
        _zetik_sscc_company_unique = models.Constraint(
            "UNIQUE(zetik_sscc, company_id)",
            "A GS1 SSCC-18 code must be unique per company.",
        )
    else:
        _sql_constraints = [
            (
                "zetik_sscc_company_unique",
                "UNIQUE(zetik_sscc, company_id)",
                "A GS1 SSCC-18 code must be unique per company.",
            ),
        ]

    @api.constrains("zetik_sscc")
    def _check_zetik_sscc_modulo10(self):
        for package in self:
            if package.zetik_sscc:
                try:
                    validate_sscc18(package.zetik_sscc)
                except SsccValidationError as err:
                    raise ValidationError(str(err)) from err

    def _compute_zetik_print_job_count(self):
        Job = self.env["zetik.print.job"].sudo()
        for package in self:
            package.zetik_print_job_count = Job.search_count(
                [("res_model", "=", "stock.quant.package"), ("res_id", "=", package.id)]
            )

    def _matching_zetik_package_rules(self, trigger_event, picking=None):
        rules = self.env["zetik.print.rule"].search(
            [
                ("active", "=", True),
                ("model_name", "=", "stock.quant.package"),
                ("trigger_event", "=", trigger_event),
            ],
            order="sequence, id",
        )
        if picking and picking.picking_type_id:
            rules = rules.filtered(
                lambda r: not r.picking_type_ids or picking.picking_type_id in r.picking_type_ids
            )
        return rules

    def _post_put_in_pack_hook(self):
        """Print the label of a package that holds other packages. Only Odoo 19 has this hook."""
        res = super()._post_put_in_pack_hook()
        self._zetik_print_on_pack(self.picking_ids[:1])
        return res

    def _zetik_print_on_pack(self, picking):
        """Print the label of a package just packed, once: a second label is a controlled reprint.

        One click of Odoo 19 can pack twice into the same package, or into a package that has its label.
        An error never blocks the packing.
        """
        self.ensure_one()
        if not can_read_print_rules(self.env):
            return
        printed = [("res_model", "=", self._name), ("res_id", "=", self.id)]
        if self.env["zetik.print.job"].sudo().search_count(printed):
            return
        rules = self._matching_zetik_package_rules("on_pack", picking=picking)
        if not rules:
            return
        try:
            self.action_zetik_allocate_and_print(picking=picking, rule=rules, raise_on_error=False)
        except Exception:  # pragma: no cover - defensive guard so packing never blocks
            _logger.exception("Unexpected Zetik auto-pack SSCC print error on %s(%s)", self._name, self.id)

    def action_zetik_allocate_and_print(self, picking=None, rule=None, raise_on_error=True):
        """Allocate or validate SSCC-18 via `zetik-edge`, persist it, and print the GS1-128 pallet label.

        With `raise_on_error`, an error raises only while no job is recorded. After that, it would roll back
        jobs whose labels may be out: the other labels still print, and the returned action shows each reason.
        """
        # The Operator group is enough to print, without write access on packages. Only this group can read
        # the print rules.
        check_read_access(self.env["zetik.print.rule"])
        check_read_access(self)
        jobs = self.env["zetik.print.job"]
        fallback_job_ids = []
        reasons = []
        for package in self:
            rules = rule if rule else package._matching_zetik_package_rules("on_pack", picking=picking)
            if not rules:
                rules = package._matching_zetik_package_rules("manual", picking=picking)
            if not rules:
                if raise_on_error:
                    raise UserError(
                        _("No active Zetik Print Rule is configured for stock.quant.package.")
                    )
                continue

            for active_rule in rules:
                reason = None
                try:
                    job = package._zetik_print_with_rule(active_rule, picking, raise_on_error)
                except UserError as err:
                    if not jobs:
                        raise
                    _logger.warning("Zetik rule %s failed for package %s: %s", active_rule.id, package.id, err)
                    reason = str(err)
                else:
                    jobs |= job
                    if job.status == "failed":
                        if job.lan_fallback_eligible:
                            fallback_job_ids.append(job.id)
                        else:
                            reason = job._failure_text()
                if reason:
                    reasons.append(f"{package.name}, {active_rule.name}: {reason}")

        if raise_on_error and (reasons or fallback_job_ids):
            return failed_print_action(_("Zetik Print Failed"), reasons, fallback_job_ids)
        return jobs

    def _zetik_print_with_rule(self, rule, picking, raise_on_error):
        """Give the package its SSCC, and print its label with one rule. Returns the job, if there is one."""
        self.ensure_one()
        node = rule.edge_node_id
        try:
            client = node._build_client()
            resolution = resolve_package_sscc(
                client,
                existing_sscc=self.zetik_sscc or None,
                pool_id=node.sscc_pool_id or None,
                extension_digit=node.sscc_extension_digit,
                company_prefix=node.sscc_company_prefix or None,
            )
        except (SsccValidationError, ZetikClientError, UserError) as err:
            if raise_on_error:
                raise UserError(_("SSCC-18 allocation/validation failed: %s") % err) from err
            _logger.warning("SSCC-18 allocation/validation failed for package %s: %s", self.id, err)
            return self.env["zetik.print.job"]

        sync_vals = build_package_sync_values(resolution.sscc, sync_package_name=bool(rule.sync_package_name))
        # Only these values are written with more rights than the user has. The caller has checked read access.
        self.sudo().write(sync_vals)

        extra_vars = {
            "sscc": resolution.sscc,
            "sscc18": resolution.sscc,
            "ai_00": resolution.sscc,
        }
        if picking:
            extra_vars.setdefault("picking_name", picking.name or "")
            if picking.partner_id:
                extra_vars.setdefault("partner_name", picking.partner_id.name or "")

        job = rule.dispatch_for_record(self, extra_variables=extra_vars, raise_on_error=raise_on_error)
        if picking and job and job.status in ("completed", "deduplicated"):
            post_chatter_note(
                picking,
                render_printed_badge(
                    job_id=job.remote_job_id or job.name,
                    pool_name=job.pool_id.name,
                    total_labels=job.total_labels,
                    deduplicated=(job.status == "deduplicated"),
                    ledger_ref=job.ledger_ref or None,
                    identifier_label=resolution.sscc,
                ),
            )
        return job

    def action_zetik_print(self):
        """Manual action on a package form to allocate/validate SSCC-18 and print the pallet label."""
        result = self.action_zetik_allocate_and_print(raise_on_error=True)
        if isinstance(result, dict):
            return result
        return True

    def action_view_zetik_print_jobs(self):
        """Open the Zetik Print Jobs list filtered to this package."""
        self.ensure_one()
        return {
            "type": "ir.actions.act_window",
            "name": _("Zetik Print Jobs"),
            "res_model": "zetik.print.job",
            "view_mode": "list,form",
            "domain": [("res_model", "=", "stock.quant.package"), ("res_id", "=", self.id)],
            "context": {"default_res_model": "stock.quant.package", "default_res_id": self.id},
        }
