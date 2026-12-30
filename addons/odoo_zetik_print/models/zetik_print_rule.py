# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json
import logging

from odoo import _, api, fields, models
from odoo.exceptions import UserError, ValidationError

from ..core.chatter import render_not_started_badge
from ..core.idempotency import build_initial_idempotency_key
from ..core.mapping_engine import (
    FieldMappingSpec,
    MappingPathError,
    check_rule_paths,
    evaluate_mapping_rule,
)
from ..core.print_response import print_job_values
from ..core.routing import RoutingError, resolve_printer_pool
from ..core.zetik_client import ZetikClientError
from .chatter_note import post_chatter_note
from .first_print import announce_first_print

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
        help="Optional Odoo PDF report that you get when you click Print Zetik Labels on a transfer. "
        "It needs the Zetik delivery module. Validating the transfer prints only the labels.",
    )
    mapping_ids = fields.One2many(
        "zetik.field.mapping",
        "rule_id",
        string="Field Mappings",
        copy=True,
    )

    @api.constrains("model_id", "granularity", "line_field", "qty_field")
    def _check_mapping_paths(self):
        """Check every path again, because these fields decide where a path starts."""
        for rule in self:
            rule._check_field_paths(rule.mapping_ids.mapped("field_path"))

    def _check_field_paths(self, field_paths):
        """Refuse the field paths that no record of the model of this rule can have."""
        self.ensure_one()
        try:
            check_rule_paths(
                self.model_id.model,
                field_paths,
                self._fields_of_model,
                granularity=self.granularity,
                line_field=self.line_field or None,
                qty_field=self.qty_field or "quantity",
            )
        except MappingPathError as err:
            raise ValidationError(str(err)) from err

    def _fields_of_model(self, model_name):
        if model_name not in self.env:
            raise MappingPathError(f"Model `{model_name}` does not exist")
        return self.env[model_name]._fields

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
        not_started=None,
    ):
        """Evaluate mappings, resolve printer pool, dispatch to `zetik-edge`, log job, and post Chatter.

        `raise_on_error` is only for a print that cannot start: no pool for the record, or a mapping that
        fails. After a job is recorded, a failure never raises, because a rollback would remove the job.
        The caller reads the `status` of the job, and `_failure_text()` for the operator.

        Without `raise_on_error`, a print that cannot start returns no job, and a Chatter note says why. A
        caller with a screen of its own passes a list as `not_started`, and gets the text to show in it.

        A record without lines is not an error: it never raises and has no note. Only `not_started` tells it.
        """
        self.ensure_one()
        record.ensure_one()

        try:
            decision = self.resolve_target_pool(record=record, user=user)
        except RoutingError as err:
            if raise_on_error:
                raise UserError(str(err)) from err
            return self._report_not_started(record, str(err), not_started)

        pool = decision.pool
        node = pool.edge_node_id

        try:
            label_payloads = self.evaluate_for_record(record, extra_variables=extra_variables)
        except MappingPathError as err:
            if raise_on_error:
                raise UserError(_("Zetik mapping evaluation failed: %s") % err) from err
            return self._report_not_started(record, str(err), not_started)

        if not label_payloads:
            # Not an error, so no note: a record without lines has no label to print.
            if not_started is not None:
                not_started.append(f"{self.name}: {_('There is no line to print a label for.')}")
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
            fallback_eligible = node._can_fall_back_to_lan(err)
            job_vals.update(
                {
                    "status": "failed",
                    "total_labels": 0,
                    "error_message": error_text,
                    "lan_fallback_eligible": fallback_eligible,
                }
            )
            job = Job.create(job_vals)
            post_chatter_note(record, job._render_chatter_badge())
            return job

        job_vals.update(print_job_values(response, len(items)))
        job = Job.create(job_vals)
        post_chatter_note(
            record,
            job._render_chatter_badge(identifier_label=identifier_label),
        )
        announce_first_print(job, response)
        return job

    def _report_not_started(self, record, reason, not_started):
        """Say in the Chatter why no print started. Returns the empty job that the caller expects."""
        _logger.warning("Zetik rule %s printed nothing for %s(%s): %s", self.id, record._name, record.id, reason)
        post_chatter_note(self._zetik_note_record(record), render_not_started_badge(self.name, reason))
        if not_started is not None:
            not_started.append(f"{self.name}: {reason}")
        return self.env["zetik.print.job"]

    def _zetik_note_record(self, record):
        """The record whose Chatter gets the note. Other modules override it for a record without a Chatter."""
        return record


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

    @api.constrains("rule_id", "field_path")
    def _check_field_path(self):
        for mapping in self.filtered("field_path"):
            mapping.rule_id._check_field_paths([mapping.field_path])


def _extract_identifier_label(payloads, record):
    for key in ("sscc", "sscc18", "lot", "lot_name", "serial"):
        for payload in payloads:
            val = payload.get(key)
            if val:
                return str(val)
    if "name" in record._fields and record.name:
        return str(record.name)
    return None
