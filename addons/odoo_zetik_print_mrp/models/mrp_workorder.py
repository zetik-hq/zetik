# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from decimal import Decimal
import json
import logging

from markupsafe import Markup
from odoo import _, api, fields, models

from odoo.addons.odoo_zetik_print.core.chatter import (
    render_failed_badge,
    render_failover_badge,
    render_printed_badge,
)
from odoo.addons.odoo_zetik_print.core.routing import RoutingError
from odoo.addons.odoo_zetik_print.core.zetik_client import ZetikClientError

from ..core.weigh_and_label import (
    WeightAcquisitionError,
    build_finished_goods_variables,
    compute_best_before_date,
    convert_mg_to_uom,
    format_inco_allergens,
    format_weight_g,
    format_weight_kg,
    parse_weight_to_mg,
    resolve_workorder_weight,
)

_logger = logging.getLogger(__name__)


class MrpWorkorder(models.Model):
    _inherit = "mrp.workorder"

    zetik_scale_id = fields.Char(
        related="workcenter_id.zetik_scale_id",
        string="Zetik Scale ID",
        readonly=True,
    )
    zetik_last_weight_mg = fields.Integer(
        string="Last Measured Weight (mg)",
        readonly=True,
        copy=False,
    )
    zetik_last_tare_mg = fields.Integer(
        string="Last Tare Weight (mg)",
        readonly=True,
        copy=False,
    )
    zetik_weight_source = fields.Selection(
        selection=[
            ("scale", "Edge Scale"),
            ("manual", "Manual Entry"),
            ("theoretical", "Theoretical Weight"),
        ],
        string="Weight Source",
        readonly=True,
        copy=False,
    )
    zetik_manual_weight = fields.Float(
        string="Manual Weight",
        digits=(16, 3),
        help="Optional manual weight fallback when no edge scale is configured or reachable.",
    )
    zetik_allergens = fields.Char(
        string="INCO Allergens",
        help="Comma-separated EU INCO 1169/2011 allergens printed on finished-goods labels.",
    )
    zetik_shelf_life_days = fields.Integer(
        string="Shelf Life (Days)",
        default=0,
        help="Days added to the production date to calculate the Best-Before Date (GS1 AI 15).",
    )
    zetik_best_before_date = fields.Date(
        string="Best-Before Date",
        compute="_compute_zetik_best_before_date",
        store=True,
        readonly=False,
    )
    zetik_print_job_count = fields.Integer(
        string="Zetik Print Jobs",
        compute="_compute_zetik_print_job_count",
    )

    @api.depends("zetik_shelf_life_days")
    def _compute_zetik_best_before_date(self):
        today = fields.Date.context_today(self)
        for wo in self:
            iso_bbd, _ = compute_best_before_date(today, wo.zetik_shelf_life_days)
            wo.zetik_best_before_date = iso_bbd or False

    def _compute_zetik_print_job_count(self):
        Job = self.env["zetik.print.job"].sudo()
        for wo in self:
            wo.zetik_print_job_count = Job.search_count(
                [("res_model", "=", "mrp.workorder"), ("res_id", "=", wo.id)]
            )

    def _matching_zetik_rules(self):
        self.ensure_one()
        Rule = self.env["zetik.print.rule"]
        for trigger in ("workorder_step", "manual"):
            rules = Rule.search(
                [
                    ("active", "=", True),
                    ("model_name", "=", "mrp.workorder"),
                    ("trigger_event", "=", trigger),
                ],
                order="sequence, id",
            )
            if rules:
                return rules
        return Rule

    def _resolve_scale_edge_node(self, rule=None):
        self.ensure_one()
        if self.workcenter_id and self.workcenter_id.zetik_default_pool_id:
            return self.workcenter_id.zetik_default_pool_id.edge_node_id
        if rule:
            try:
                return rule.resolve_target_pool(record=self).pool.edge_node_id
            except RoutingError:
                return rule.edge_node_id
        return self.env["zetik.edge.node"].search([("status", "=", "connected")], limit=1)

    def _is_weight_uom(self, uom):
        if not uom:
            return False
        category = getattr(uom, "category_id", None)
        if not category:
            return False
        weight_cat = self.env.ref("uom.product_uom_categ_kgm", raise_if_not_found=False)
        if weight_cat and category.id == weight_cat.id:
            return True
        return (category.name or "").strip().lower() == "weight"

    def _compute_theoretical_weight_mg(self):
        self.ensure_one()
        production = self.production_id
        qty = Decimal(str(self.qty_producing or production.qty_producing or self.qty_production or 0))
        if qty <= 0:
            qty = Decimal("1")

        uom = self.product_uom_id or production.product_uom_id
        if self._is_weight_uom(uom):
            kg_factor_inv = Decimal(str(uom.factor_inv or 1))
            return parse_weight_to_mg(qty, uom.name or "kg", kg_factor_inv=kg_factor_inv)

        unit_weight_kg = Decimal(str(self.product_id.weight or 0))
        if unit_weight_kg > 0:
            return parse_weight_to_mg(unit_weight_kg * qty, "kg")
        return None

    def action_zetik_read_scale(self):
        """Read stabilized weight from `GET /api/v1/scales/{scale_id}/weight` without blocking."""
        self.ensure_one()
        scale_id = (self.zetik_scale_id or "").strip()
        if not scale_id:
            return {
                "ok": False,
                "scale_id": "",
                "error": _("No Zetik Scale ID is configured on workcenter %s.")
                % (self.workcenter_id.display_name or ""),
            }

        rules = self._matching_zetik_rules()
        node = self._resolve_scale_edge_node(rule=rules[:1] if rules else None)
        if not node:
            return {
                "ok": False,
                "scale_id": scale_id,
                "error": _("No connected Zetik Edge Node found for scale %s.") % scale_id,
            }

        try:
            reading = node._build_client().read_scale_weight(scale_id)
        except ZetikClientError as err:
            return {
                "ok": False,
                "scale_id": scale_id,
                "error": str(err),
            }

        return {
            "ok": True,
            "scale_id": reading["scale_id"],
            "weight_mg": reading["weight_mg"],
            "tare_mg": reading["tare_mg"],
            "weight_kg": format_weight_kg(reading["weight_mg"]),
            "weight_g": format_weight_g(reading["weight_mg"]),
            "stable": reading["stable"],
            "timestamp_utc": reading["timestamp_utc"],
            "error": False,
        }

    def _ensure_lot_traceability(self, lot_name=None):
        """Resolve or create lot traceability on workorder and parent manufacturing order."""
        self.ensure_one()
        production = self.production_id
        lot = False
        if "finished_lot_id" in self._fields and self.finished_lot_id:
            lot = self.finished_lot_id
        elif production and "lot_producing_id" in production._fields and production.lot_producing_id:
            lot = production.lot_producing_id

        cleaned_name = (lot_name or "").strip()
        if cleaned_name and (not lot or lot.name != cleaned_name):
            Lot = self.env["stock.lot"]
            lot = Lot.search(
                [
                    ("name", "=", cleaned_name),
                    ("product_id", "=", self.product_id.id),
                    ("company_id", "=", self.company_id.id),
                ],
                limit=1,
            )
            if not lot:
                lot = Lot.create(
                    {
                        "name": cleaned_name,
                        "product_id": self.product_id.id,
                        "company_id": self.company_id.id,
                    }
                )
            if "finished_lot_id" in self._fields:
                self.finished_lot_id = lot
            if production and "lot_producing_id" in production._fields:
                production.lot_producing_id = lot
        return lot

    def _post_production_chatter_for_job(self, job, *, identifier_label=None):
        """Mirror Zetik job audit trail onto `mrp.production` Chatter (`mail.thread`)."""
        self.ensure_one()
        production = self.production_id
        if not production or not hasattr(production, "message_post") or not job:
            return
        printed_map = {}
        if job.printed_by_printer_json:
            try:
                printed_map = json.loads(job.printed_by_printer_json)
            except ValueError:
                printed_map = {}
        failovers = []
        if job.failover_summary:
            try:
                failovers = json.loads(job.failover_summary)
            except ValueError:
                failovers = []

        if job.status == "failed":
            html = render_failed_badge(
                pool_name=job.pool_id.name if job.pool_id else "n/a",
                idempotency_key=job.idempotency_key,
                error_message=job.error_message or "Unknown error",
                station_url=job.edge_node_id._effective_station_url() if job.edge_node_id else None,
            )
        elif job.has_failover:
            html = render_failover_badge(
                job_id=job.remote_job_id or str(job.id),
                pool_name=job.pool_id.name if job.pool_id else "n/a",
                total_labels=job.total_labels,
                printed_by_printer=printed_map,
                failovers=failovers,
                ledger_ref=job.ledger_ref or None,
                identifier_label=identifier_label,
            )
        else:
            html = render_printed_badge(
                job_id=job.remote_job_id or str(job.id),
                pool_name=job.pool_id.name if job.pool_id else "n/a",
                total_labels=job.total_labels,
                printed_by_printer=printed_map,
                deduplicated=(job.status == "deduplicated"),
                ledger_ref=job.ledger_ref or None,
                identifier_label=identifier_label,
            )
        production.message_post(body=Markup(html), subtype_xmlid="mail.mt_note")

    def action_zetik_weigh_and_label(
        self,
        manual_weight=None,
        weight_uom=None,
        lot_name=None,
        allergens=None,
        shelf_life_days=None,
        use_theoretical=False,
    ):
        """Acquire weight (scale -> manual -> theoretical), update MO/WO, and print finished-goods label."""
        self.ensure_one()
        rules = self._matching_zetik_rules()
        if not rules:
            return {
                "ok": False,
                "error": _(
                    "No active Zetik Print Rule is configured for mrp.workorder "
                    "(trigger: workorder_step or manual)."
                ),
                "retry_job_id": False,
                "lan_fallback_eligible": False,
            }

        scale_reading = None
        scale_warning = None
        if not use_theoretical and (manual_weight is None or str(manual_weight).strip() == ""):
            if self.zetik_scale_id:
                scale_resp = self.action_zetik_read_scale()
                if scale_resp.get("ok"):
                    scale_reading = scale_resp
                else:
                    scale_warning = scale_resp.get("error")

        effective_manual = manual_weight
        if effective_manual is None and not scale_reading and self.zetik_manual_weight:
            effective_manual = Decimal(str(self.zetik_manual_weight))

        uom = self.product_uom_id or self.production_id.product_uom_id
        is_weight_uom = self._is_weight_uom(uom)
        effective_uom_name = weight_uom or (uom.name if is_weight_uom else "kg")
        manual_factor_inv = (
            Decimal(str(uom.factor_inv or 1)) if (not weight_uom and is_weight_uom) else None
        )
        theoretical_mg = self._compute_theoretical_weight_mg()

        try:
            acquired = resolve_workorder_weight(
                scale_reading=scale_reading,
                manual_weight=effective_manual if not use_theoretical else None,
                manual_uom=effective_uom_name,
                manual_kg_factor_inv=manual_factor_inv,
                theoretical_weight_mg=theoretical_mg,
            )
        except WeightAcquisitionError as err:
            msg = str(err)
            if scale_warning:
                msg = f"{scale_warning} ({msg})"
            return {
                "ok": False,
                "error": msg,
                "retry_job_id": False,
                "lan_fallback_eligible": False,
            }

        if is_weight_uom:
            produced_qty_dec = convert_mg_to_uom(
                acquired.net_weight_mg,
                uom.name or "kg",
                kg_factor_inv=Decimal(str(uom.factor_inv or 1)),
            )
            produced_uom_name = uom.name or "kg"
            self.qty_producing = float(produced_qty_dec)
            if self.production_id and "qty_producing" in self.production_id._fields:
                self.production_id.qty_producing = float(produced_qty_dec)
        else:
            produced_qty_dec = Decimal(
                str(self.qty_producing or self.production_id.qty_producing or 1)
            )
            produced_uom_name = uom.name if uom else "Units"

        lot = self._ensure_lot_traceability(lot_name=lot_name)
        effective_lot_name = lot.name if lot else (lot_name or "")

        effective_allergens = format_inco_allergens(
            allergens if allergens is not None else self.zetik_allergens
        )
        effective_shelf_days = (
            int(shelf_life_days)
            if shelf_life_days is not None
            else int(self.zetik_shelf_life_days or 0)
        )
        today = fields.Date.context_today(self)
        if effective_shelf_days > 0:
            iso_bbd, gs1_bbd = compute_best_before_date(today, effective_shelf_days)
        elif self.zetik_best_before_date:
            iso_bbd = self.zetik_best_before_date.strftime("%Y-%m-%d")
            gs1_bbd = self.zetik_best_before_date.strftime("%y%m%d")
        else:
            iso_bbd, gs1_bbd = ("", "")

        self.write(
            {
                "zetik_last_weight_mg": acquired.net_weight_mg,
                "zetik_last_tare_mg": acquired.tare_weight_mg,
                "zetik_weight_source": acquired.source,
                "zetik_allergens": effective_allergens or False,
                "zetik_shelf_life_days": effective_shelf_days,
                "zetik_best_before_date": iso_bbd or False,
            }
        )

        extra_vars = build_finished_goods_variables(
            weight=acquired,
            produced_qty=produced_qty_dec,
            produced_uom=produced_uom_name,
            lot_name=effective_lot_name,
            best_before_iso=iso_bbd,
            best_before_yymmdd=gs1_bbd,
            allergens=effective_allergens,
            workcenter_code=self.workcenter_id.code or self.workcenter_id.name or "",
            workorder_name=self.name or "",
            production_name=self.production_id.name or "",
        )

        jobs = self.env["zetik.print.job"]
        for rule in rules:
            job = rule.dispatch_for_record(self, extra_variables=extra_vars, raise_on_error=False)
            if job:
                jobs |= job
                self._post_production_chatter_for_job(
                    job,
                    identifier_label=effective_lot_name or self.production_id.name,
                )

        primary_job = jobs[:1]
        if not primary_job:
            return {
                "ok": False,
                "error": _("No Printer Pool could be resolved for this workorder."),
                "retry_job_id": False,
                "lan_fallback_eligible": False,
            }

        failed = primary_job.status == "failed"
        return {
            "ok": not failed,
            "job_id": primary_job.id,
            "retry_job_id": primary_job.id if failed else False,
            "status": primary_job.status,
            "pool_name": primary_job.pool_id.name if primary_job.pool_id else "",
            "routing_level": primary_job.routing_level or "",
            "has_failover": bool(primary_job.has_failover),
            "lan_fallback_eligible": bool(primary_job.lan_fallback_eligible),
            "weight_mg": acquired.net_weight_mg,
            "tare_mg": acquired.tare_weight_mg,
            "weight_kg": format_weight_kg(acquired.net_weight_mg),
            "weight_g": format_weight_g(acquired.net_weight_mg),
            "weight_source": acquired.source,
            "produced_qty": format(produced_qty_dec, "f"),
            "lot_name": effective_lot_name,
            "best_before_date": iso_bbd,
            "allergens": effective_allergens,
            "error": primary_job.error_message or False,
        }

    def action_zetik_retry_job(self, job_id):
        """Idempotently retry a failed Zetik Print Job directly from the Shop Floor screen."""
        self.ensure_one()
        job = self.env["zetik.print.job"].sudo().browse(int(job_id)).exists()
        if not job or job.res_model != "mrp.workorder" or job.res_id != self.id:
            return {"ok": False, "error": _("Zetik Print Job #%s not found for this workorder.") % job_id}
        try:
            job.action_retry()
        except Exception as err:
            return {
                "ok": False,
                "job_id": job.id,
                "retry_job_id": job.id,
                "lan_fallback_eligible": bool(job.lan_fallback_eligible),
                "error": str(err),
            }
        self._post_production_chatter_for_job(job, identifier_label=self.production_id.name)
        return {
            "ok": job.status in ("completed", "deduplicated"),
            "job_id": job.id,
            "retry_job_id": job.id if job.status == "failed" else False,
            "status": job.status,
            "pool_name": job.pool_id.name if job.pool_id else "",
            "has_failover": bool(job.has_failover),
            "lan_fallback_eligible": bool(job.lan_fallback_eligible),
            "weight_kg": format_weight_kg(self.zetik_last_weight_mg or 0),
            "weight_source": self.zetik_weight_source or "scale",
            "error": job.error_message or False,
        }

    def action_zetik_weigh_and_label_button(self):
        """Standard form button wrapper returning non-blocking notification or LAN fallback action."""
        self.ensure_one()
        result = self.action_zetik_weigh_and_label()
        if not result.get("ok") and result.get("lan_fallback_eligible") and result.get("job_id"):
            return {
                "type": "ir.actions.client",
                "tag": "zetik_lan_fallback_dispatch",
                "params": {"job_ids": [result["job_id"]]},
            }
        if not result.get("ok"):
            return {
                "type": "ir.actions.client",
                "tag": "display_notification",
                "params": {
                    "title": _("Zetik Weigh & Label Failed"),
                    "message": result.get("error") or _("Print dispatch failed."),
                    "type": "danger",
                    "sticky": True,
                },
            }
        return {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": _("Zetik Label Printed"),
                "message": _("Printed %s kg [%s] on %s.")
                % (
                    result.get("weight_kg", "0.000"),
                    result.get("weight_source", "scale"),
                    result.get("pool_name", ""),
                ),
                "type": "warning" if result.get("has_failover") else "success",
                "sticky": False,
            },
        }

    def action_view_zetik_print_jobs(self):
        """Open Zetik Print Jobs filtered to this manufacturing workorder."""
        self.ensure_one()
        return {
            "type": "ir.actions.act_window",
            "name": _("Zetik Print Jobs"),
            "res_model": "zetik.print.job",
            "view_mode": "list,form",
            "domain": [("res_model", "=", "mrp.workorder"), ("res_id", "=", self.id)],
            "context": {"default_res_model": "mrp.workorder", "default_res_id": self.id},
        }
