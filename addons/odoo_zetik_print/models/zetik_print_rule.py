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
from ..core.preview import (
    PreviewPayloadError,
    build_preview_request_payload,
    filter_introspected_fields,
    infer_gs1_ai_hint,
    is_relay_fallback_eligible,
)
from ..core.routing import RoutingError, resolve_printer_pool
from ..core.zetik_client import ZetikClientError, ZetikTransportError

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
            fallback_eligible = is_relay_fallback_eligible(
                node.connection_mode,
                node.edge_url,
                status_code=getattr(err, "status_code", None),
                is_transport_error=isinstance(err, ZetikTransportError),
            )
            job_vals.update(
                {
                    "status": "failed",
                    "total_labels": 0,
                    "error_message": error_text,
                    "lan_fallback_eligible": fallback_eligible,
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

    def action_get_mapper_bootstrap(self):
        """Return template schema (with GS1 AI hints), current mappings, and rule metadata for the OWL mapper."""
        self.ensure_one()
        schema_raw = self.template_id.get_variable_schema() if self.template_id else []
        enriched_schema = []
        for var_def in schema_raw:
            entry = dict(var_def)
            entry["gs1_hint"] = infer_gs1_ai_hint(var_def)
            enriched_schema.append(entry)

        supported_dpi = [203, 300, 600]
        if self.template_id and self.template_id.supported_dpi_json:
            try:
                parsed_dpi = json.loads(self.template_id.supported_dpi_json)
                if isinstance(parsed_dpi, list) and parsed_dpi:
                    supported_dpi = [int(d) for d in parsed_dpi]
            except (ValueError, TypeError):
                pass

        formatter_selection = self.env["zetik.field.mapping"]._fields["formatter"].selection
        formatters = [{"value": val, "label": label} for val, label in formatter_selection]

        mappings = [
            {
                "id": m.id,
                "sequence": m.sequence,
                "variable_name": m.variable_name,
                "field_path": m.field_path or "",
                "formatter": m.formatter or "none",
                "prefix": m.prefix or "",
                "suffix": m.suffix or "",
                "static_fallback": m.static_fallback or "",
            }
            for m in self.mapping_ids.sorted("sequence")
        ]

        return {
            "rule_id": self.id,
            "model_name": self.model_name or "",
            "granularity": self.granularity or "record",
            "line_field": self.line_field or "",
            "qty_field": self.qty_field or "quantity",
            "template": {
                "id": self.template_id.id if self.template_id else False,
                "name": self.template_id.name if self.template_id else "",
                "active_commit_id": self.template_id.active_commit_id if self.template_id else "",
                "default_dpi": self.template_id.default_dpi if self.template_id else 203,
                "supported_dpi": supported_dpi,
                "width_um": self.template_id.width_um if self.template_id else 0,
                "height_um": self.template_id.height_um if self.template_id else 0,
            },
            "schema": enriched_schema,
            "mappings": mappings,
            "formatters": formatters,
        }

    @api.model
    def action_introspect_model_fields(self, model_name, include_one2many=False):
        """Return safe, sorted field descriptors for `model_name` via `fields_get` introspection."""
        cleaned_model = (model_name or "").strip()
        if not cleaned_model or cleaned_model not in self.env:
            return []
        target_model = self.env[cleaned_model]
        if hasattr(target_model, "check_access"):
            target_model.check_access("read")
        else:
            target_model.check_access_rights("read", raise_exception=True)
        meta = target_model.fields_get(attributes=["string", "type", "relation"])
        return filter_introspected_fields(meta, allow_one2many=bool(include_one2many))

    def action_search_sample_records(self, search_term="", limit=20):
        """Search real records of the rule's target model for the 'Test on a real record' preview picker."""
        self.ensure_one()
        if not self.model_name or self.model_name not in self.env:
            return []
        safe_limit = max(1, min(int(limit or 20), 50))
        matches = self.env[self.model_name].name_search(
            name=(search_term or "").strip(),
            limit=safe_limit,
        )
        return [{"id": rec_id, "display_name": label} for rec_id, label in matches]

    def action_preview_for_record(
        self,
        record_id,
        dpi=203,
        line_index=0,
        mapping_overrides=None,
        granularity_override=None,
        line_field_override=None,
        qty_field_override=None,
        validation_profile=None,
    ):
        """Evaluate mappings on a real record, resolve routing cascade, and fetch a 1-bit PNG preview."""
        self.ensure_one()
        if not self.model_name or self.model_name not in self.env:
            return {"error": _("Select an Odoo model on this rule before previewing.")}
        if not self.template_id or not self.template_id.active_commit_id:
            return {"error": _("Select a synced Zetik template with an active commit before previewing.")}

        record = self.env[self.model_name].browse(int(record_id)).exists()
        if not record:
            return {"error": _("Selected sample record #%s no longer exists.") % record_id}

        resolved_pool = {}
        try:
            decision = self.resolve_target_pool(record=record)
            resolved_pool = {
                "pool_id": decision.pool.pool_id,
                "name": decision.pool.name,
                "level": decision.level,
                "reason": decision.reason,
                "health_status": decision.pool.health_status or "unknown",
                "error": False,
            }
        except RoutingError as err:
            resolved_pool = {
                "pool_id": False,
                "name": False,
                "level": False,
                "reason": False,
                "health_status": "unknown",
                "error": str(err),
            }

        effective_granularity = granularity_override or self.granularity
        effective_line_field = (
            line_field_override if line_field_override is not None else (self.line_field or "")
        )
        effective_qty_field = (
            qty_field_override if qty_field_override is not None else (self.qty_field or "quantity")
        )

        if mapping_overrides is not None:
            specs = [
                FieldMappingSpec(
                    variable_name=str(item.get("variable_name") or "").strip(),
                    field_path=str(item.get("field_path") or "").strip(),
                    formatter=str(item.get("formatter") or "none").strip(),
                    prefix=str(item.get("prefix") or ""),
                    suffix=str(item.get("suffix") or ""),
                    static_fallback=str(item.get("static_fallback") or ""),
                )
                for item in mapping_overrides
                if str(item.get("variable_name") or "").strip()
            ]
        else:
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

        try:
            label_payloads = evaluate_mapping_rule(
                record=record,
                mappings=specs,
                granularity=effective_granularity,
                line_field=effective_line_field or None,
                qty_field=effective_qty_field or "quantity",
            )
        except MappingPathError as err:
            return {
                "error": str(err),
                "resolved_pool": resolved_pool,
                "diagnostics": [],
                "line_index": 0,
                "total_labels": 0,
                "variables": {},
            }

        try:
            built = build_preview_request_payload(
                template_commit_id=self.template_id.active_commit_id,
                label_payloads=label_payloads,
                line_index=int(line_index or 0),
                dpi=int(dpi or 203),
                validation_profile=validation_profile,
            )
        except PreviewPayloadError as err:
            return {
                "error": str(err),
                "resolved_pool": resolved_pool,
                "diagnostics": [],
                "line_index": 0,
                "total_labels": len(label_payloads),
                "variables": {},
            }

        try:
            client = self.edge_node_id._build_client()
            preview_resp = client.preview(**built["request"])
        except (ZetikClientError, UserError) as err:
            return {
                "error": str(err),
                "resolved_pool": resolved_pool,
                "diagnostics": [],
                "line_index": built["line_index"],
                "total_labels": built["total_labels"],
                "variables": built["variables"],
            }

        return {
            "error": False,
            "png_base64": preview_resp.get("png_base64") or "",
            "dpi": int(preview_resp.get("dpi") or built["request"]["dpi"]),
            "width_dots": int(preview_resp.get("width_dots") or 0),
            "height_dots": int(preview_resp.get("height_dots") or 0),
            "page_count": int(preview_resp.get("page_count") or 1),
            "diagnostics": preview_resp.get("diagnostics") or [],
            "line_index": built["line_index"],
            "total_labels": built["total_labels"],
            "variables": built["variables"],
            "resolved_pool": resolved_pool,
        }

    def action_save_visual_mappings(
        self,
        mappings,
        granularity=None,
        line_field=None,
        qty_field=None,
    ):
        """Persist visual mapper edits (granularity and field mappings) cleanly."""
        self.ensure_one()
        if not self.env.user.has_group("odoo_zetik_print.group_zetik_admin"):
            raise UserError(_("Only Zetik Administrators can modify mapping rules."))

        vals = {}
        if granularity:
            vals["granularity"] = granularity
        if line_field is not None:
            vals["line_field"] = line_field
        if qty_field is not None:
            vals["qty_field"] = qty_field

        commands = [(5, 0, 0)]
        for idx, row in enumerate(mappings or []):
            var_name = str(row.get("variable_name") or "").strip()
            if not var_name:
                continue
            commands.append(
                (
                    0,
                    0,
                    {
                        "sequence": int(row.get("sequence") or ((idx + 1) * 10)),
                        "variable_name": var_name,
                        "field_path": str(row.get("field_path") or "").strip(),
                        "formatter": str(row.get("formatter") or "none").strip(),
                        "prefix": str(row.get("prefix") or ""),
                        "suffix": str(row.get("suffix") or ""),
                        "static_fallback": str(row.get("static_fallback") or ""),
                    },
                )
            )
        vals["mapping_ids"] = commands
        self.write(vals)
        return self.action_get_mapper_bootstrap()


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
