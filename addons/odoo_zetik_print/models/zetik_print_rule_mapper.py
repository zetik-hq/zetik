# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json

from odoo import _, api, models
from odoo.exceptions import UserError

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
)
from ..core.routing import RoutingError
from ..core.zetik_client import ZetikClientError


class ZetikPrintRuleMapper(models.Model):
    _inherit = "zetik.print.rule"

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
