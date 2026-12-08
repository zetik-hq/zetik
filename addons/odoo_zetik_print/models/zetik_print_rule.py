# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json
import logging

from markupsafe import Markup
from odoo import _, api, fields, models
from odoo.exceptions import UserError

from ..core.chatter import (
    render_failed_badge,
    render_failover_badge,
    render_printed_badge,
)
from ..core.idempotency import build_initial_idempotency_key
from ..core.mapping_engine import (
    FieldMappingSpec,
    MappingPathError,
    evaluate_mapping_rule,
)
from ..core.routing import RoutingError, resolve_printer_pool
from ..core.zetik_client import ZetikClientError

_logger = logging.getLogger(__name__)


class ZetikPrintRule(models.Model):
    _name = "zetik.print.rule"
    _description = "Zetik No-Code Label Mapping Rule"
    _order = "sequence, name, id"

    name = fields.Char(required=True)
    active = fields.Boolean(default=True)
    sequence = fields.Integer(default=10)
    model_id = fields.Many2one(
        "ir.model",
        string="Odoo Model",
        required=True,
        ondelete="cascade",
        domain=[("transient", "=", False)],
    )
    model_name = fields.Char(related="model_id.model", store=True, index=True, readonly=True)
    trigger_event = fields.Selection(
        selection=[
            ("manual", "Manual Action"),
            ("on_validate", "On Picking Validation"),
            ("on_pack", "On Put in Pack / Palletize"),
            ("workorder_step", "On Manufacturing Workorder Step"),
        ],
        default="manual",
        required=True,
    )
    granularity = fields.Selection(
        selection=[
            ("record", "One Label per Record"),
            ("per_line", "One Label per Line"),
            ("per_unit", "One Label per Unit"),
        ],
        default="record",
        required=True,
    )
    line_field = fields.Char(
        string="Line Relation Field",
        default="move_line_ids",
        help="One2many field traversed for per_line and per_unit granularities.",
    )
    qty_field = fields.Char(
        string="Quantity Field",
        default="quantity",
        help="Numeric field on each line used to expand per_unit label counts.",
    )
    template_id = fields.Many2one(
        "zetik.template",
        string="Zetik Template",
        required=True,
        ondelete="restrict",
    )
    edge_node_id = fields.Many2one(
        "zetik.edge.node",
        related="template_id.edge_node_id",
        store=True,
        readonly=True,
    )
    default_pool_id = fields.Many2one(
        "zetik.printer.pool",
        string="Default Printer Pool",
        domain="[('edge_node_id', '=', edge_node_id)]",
        help="Level 4 fallback Printer Pool in the 4-level contextual routing cascade.",
    )
    payload_format = fields.Selection(
        selection=[
            ("ZPL2", "ZPL II (Zebra)"),
            ("TSPL2", "TSPL2 (TSC / Godex)"),
            ("SBPL", "SBPL (SATO)"),
            ("DPL", "DPL (Datamax / Honeywell)"),
            ("PDF", "PDF/A"),
        ],
        default="ZPL2",
        required=True,
    )
    picking_type_ids = fields.Many2many(
        "stock.picking.type",
        string="Operation Types Filter",
        help="Optional filter restricting stock.picking rules to selected operation types.",
    )
    sync_package_name = fields.Boolean(
        string="Sync SSCC to Package Name",
        default=False,
        help="When enabled on packing rules, writes the allocated SSCC-18 to stock.quant.package.name.",
    )
    parallel_report_id = fields.Many2one(
        "ir.actions.report",
        string="Parallel A4 QWeb Report",
        help="Optional standard Odoo PDF report triggered alongside thermal label printing.",
    )
    mapping_ids = fields.One2many(
        "zetik.field.mapping",
        "rule_id",
        string="Field Mappings",
        copy=True,
    )

    def action_populate_mappings_from_schema(self):
        """Seed missing `zetik.field.mapping` rows from the linked template's variable schema."""
        for rule in self:
            existing_vars = set(rule.mapping_ids.mapped("variable_name"))
            schema = rule.template_id.get_variable_schema()
            next_seq = (max(rule.mapping_ids.mapped("sequence")) if rule.mapping_ids else 0) + 10
            to_create = []
            for var_def in schema:
                var_name = (var_def.get("name") or "").strip()
                if not var_name or var_name in existing_vars:
                    continue
                to_create.append(
                    {
                        "rule_id": rule.id,
                        "sequence": next_seq,
                        "variable_name": var_name,
                        "field_path": "",
                        "formatter": "date_yymmdd" if var_def.get("type") == "date" else "none",
                    }
                )
                next_seq += 10
            if to_create:
                self.env["zetik.field.mapping"].create(to_create)
        return True

    def _extract_routing_candidates(self, record=None, user=None):
        """Extract candidate Printer Pools for the 4-level cascade from user, record, and rule."""
        self.ensure_one()
        active_user = user or self.env.user
        operator_pool = active_user.zetik_default_pool_id or None

        operation_pool = None
        location_pool = None
        warehouse_pool = None

        if record:
            if "workcenter_id" in record._fields and record.workcenter_id:
                wc = record.workcenter_id
                if "zetik_default_pool_id" in wc._fields and wc.zetik_default_pool_id:
                    operation_pool = wc.zetik_default_pool_id

            if not operation_pool and "picking_type_id" in record._fields and record.picking_type_id:
                ptype = record.picking_type_id
                if ptype.zetik_default_pool_id:
                    operation_pool = ptype.zetik_default_pool_id
                if ptype.warehouse_id and ptype.warehouse_id.zetik_default_pool_id:
                    warehouse_pool = ptype.warehouse_id.zetik_default_pool_id

            for loc_field in ("location_dest_id", "location_id"):
                if not location_pool and loc_field in record._fields and record[loc_field]:
                    loc = record[loc_field]
                    if loc.zetik_default_pool_id:
                        location_pool = loc.zetik_default_pool_id

            if not warehouse_pool and "warehouse_id" in record._fields and record.warehouse_id:
                if record.warehouse_id.zetik_default_pool_id:
                    warehouse_pool = record.warehouse_id.zetik_default_pool_id

        return {
            "operator_pool": operator_pool,
            "operation_pool": operation_pool,
            "location_pool": location_pool,
            "warehouse_pool": warehouse_pool,
            "rule_default_pool": self.default_pool_id or None,
        }

    def resolve_target_pool(self, record=None, user=None):
        """Resolve the target `zetik.printer.pool` via the deterministic 4-level cascade."""
        self.ensure_one()
        candidates = self._extract_routing_candidates(record=record, user=user)
        return resolve_printer_pool(**candidates)

    def evaluate_for_record(self, record, extra_variables=None):
        """Evaluate all field mappings on `record` without `eval`, returning 1..N variable dicts."""
        self.ensure_one()
        specs = [
            FieldMappingSpec(
                variable_name=m.variable_name,
                field_path=m.field_path or "",
                formatter=m.formatter or "none",
                prefix=m.prefix or "",
                suffix=m.suffix or "",
                static_fallback=m.static_fallback or "",
            )
            for m in self.mapping_ids.sorted("sequence")
        ]
        payloads = evaluate_mapping_rule(
            record=record,
            mappings=specs,
            granularity=self.granularity,
            line_field=self.line_field or None,
            qty_field=self.qty_field or "quantity",
        )
        if extra_variables:
            for item in payloads:
                for key, val in extra_variables.items():
                    item.setdefault(key, str(val))
        return payloads

    def _next_sequence_for_record(self, record):
        self.ensure_one()
        existing = self.env["zetik.print.job"].sudo().search_count(
            [
                ("res_model", "=", record._name),
                ("res_id", "=", record.id),
                ("rule_id", "=", self.id),
                ("is_reprint", "=", False),
            ]
        )
        return existing + 1

    def dispatch_for_record(
        self,
        record,
        *,
        user=None,
        idempotency_key=None,
        seq=None,
        extra_variables=None,
        is_reprint=False,
        reprint_reason=False,
        reprint_note=False,
        raise_on_error=False,
    ):
        """Evaluate mappings, resolve printer pool, dispatch to `zetik-edge`, log job, and post Chatter."""
        self.ensure_one()
        record.ensure_one()

        try:
            decision = self.resolve_target_pool(record=record, user=user)
        except RoutingError as err:
            if raise_on_error:
                raise UserError(str(err)) from err
            _logger.warning("Zetik routing failed for %s(%s): %s", record._name, record.id, err)
            return self.env["zetik.print.job"]

        pool = decision.pool
        node = pool.edge_node_id

        try:
            label_payloads = self.evaluate_for_record(record, extra_variables=extra_variables)
        except MappingPathError as err:
            if raise_on_error:
                raise UserError(_("Zetik mapping evaluation failed: %s") % err) from err
            _logger.warning("Zetik mapping failed for %s(%s): %s", record._name, record.id, err)
            return self.env["zetik.print.job"]

        if not label_payloads:
            return self.env["zetik.print.job"]

        key_seq = seq or self._next_sequence_for_record(record)
        effective_key = idempotency_key or build_initial_idempotency_key(
            db_name=self.env.cr.dbname,
            model=record._name,
            record_id=record.id,
            rule_id=self.id,
            seq=key_seq,
        )

        items = [{"variables": payload} for payload in label_payloads]
        commit_id = self.template_id.active_commit_id or None
        height_um = self.template_id.height_um or None
        gap_um = self.template_id.gap_um or None
        identifier_label = _extract_identifier_label(label_payloads, record)

        Job = self.env["zetik.print.job"].sudo()
        job_vals = {
            "res_model": record._name,
            "res_id": record.id,
            "rule_id": self.id,
            "edge_node_id": node.id,
            "pool_id": pool.id,
            "routing_level": decision.level,
            "template_id": self.template_id.id,
            "template_commit_id": commit_id or "",
            "payload_format": self.payload_format,
            "idempotency_key": effective_key,
            "payload_json": json.dumps(items, sort_keys=True),
            "is_reprint": bool(is_reprint),
            "reprint_reason": reprint_reason or False,
            "reprint_note": reprint_note or False,
            "requested_by_id": (user or self.env.user).id,
        }

        try:
            client = node._build_client()
            if len(items) == 1:
                response = client.print_single(
                    pool_id=pool.pool_id,
                    idempotency_key=effective_key,
                    variables=items[0]["variables"],
                    template_commit_id=commit_id,
                    format=self.payload_format,
                    quantity=1,
                    height_um=height_um,
                    gap_um=gap_um,
                )
            else:
                response = client.print_batch(
                    pool_id=pool.pool_id,
                    idempotency_key=effective_key,
                    items=items,
                    template_commit_id=commit_id,
                    format=self.payload_format,
                    height_um=height_um,
                    gap_um=gap_um,
                )
        except (ZetikClientError, UserError) as err:
            error_text = str(err)
            job_vals.update(
                {
                    "status": "failed",
                    "total_labels": 0,
                    "error_message": error_text,
                }
            )
            job = Job.create(job_vals)
            _post_chatter_html(
                record,
                render_failed_badge(
                    pool_name=pool.name,
                    idempotency_key=effective_key,
                    error_message=error_text,
                    station_url=node._effective_station_url(),
                ),
            )
            if raise_on_error:
                raise UserError(_("Zetik print failed: %s") % error_text) from err
            return job

        failovers = response.get("failovers") or []
        deduplicated = bool(response.get("deduplicated"))
        printed_by_printer = response.get("printed_by_printer") or {}
        total_labels = int(response.get("total_labels") or len(items))
        remote_job_id = str(response.get("job_id") or "")
        ledger_ref = str(response.get("ledger_ref") or response.get("ledger_hash") or "")

        job_vals.update(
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
        job = Job.create(job_vals)

        if failovers:
            badge_html = render_failover_badge(
                job_id=remote_job_id,
                pool_name=pool.name,
                total_labels=total_labels,
                printed_by_printer=printed_by_printer,
                failovers=failovers,
                ledger_ref=ledger_ref or None,
                identifier_label=identifier_label,
            )
        else:
            badge_html = render_printed_badge(
                job_id=remote_job_id,
                pool_name=pool.name,
                total_labels=total_labels,
                printed_by_printer=printed_by_printer,
                deduplicated=deduplicated,
                ledger_ref=ledger_ref or None,
                identifier_label=identifier_label,
            )
        _post_chatter_html(record, badge_html)
        return job


class ZetikFieldMapping(models.Model):
    _name = "zetik.field.mapping"
    _description = "Zetik Template Variable Field Mapping"
    _order = "sequence, id"

    rule_id = fields.Many2one(
        "zetik.print.rule",
        string="Mapping Rule",
        required=True,
        ondelete="cascade",
        index=True,
    )
    sequence = fields.Integer(default=10)
    variable_name = fields.Char(
        string="Template Variable",
        required=True,
        help="Exact variable name declared in the Zetik template IR schema.",
    )
    field_path = fields.Char(
        string="Odoo Field Path",
        help="Typed dotted ORM path (e.g., partner_id.name or product_id.default_code). Never eval'd.",
    )
    formatter = fields.Selection(
        selection=[
            ("none", "None (Raw String)"),
            ("upper", "Uppercase"),
            ("lower", "Lowercase"),
            ("strip", "Trim Whitespace"),
            ("date_yymmdd", "GS1 Date (YYMMDD)"),
            ("date_iso", "ISO Date (YYYY-MM-DD)"),
            ("decimal_2", "Decimal (2 digits)"),
            ("decimal_3", "Decimal (3 digits)"),
            ("int", "Integer"),
        ],
        default="none",
        required=True,
    )
    prefix = fields.Char(default="")
    suffix = fields.Char(default="")
    static_fallback = fields.Char(
        string="Static Fallback",
        default="",
        help="Used when the resolved field path is empty or blank.",
    )


def _extract_identifier_label(payloads, record):
    for key in ("sscc", "sscc18", "lot", "lot_name", "serial"):
        for payload in payloads:
            val = payload.get(key)
            if val:
                return str(val)
    if "name" in record._fields and record.name:
        return str(record.name)
    return None


def _post_chatter_html(record, html_body):
    if hasattr(record, "message_post"):
        record.message_post(
            body=Markup(html_body),
            subtype_xmlid="mail.mt_note",
        )
