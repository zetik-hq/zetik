# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Zero-eval declarative DocType-to-label variable mapping and granularity expansion."""

from __future__ import annotations

import math
import re
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import date, datetime
from decimal import ROUND_HALF_UP, Decimal, InvalidOperation
from typing import Any

_SAFE_SEGMENT_RE = re.compile(r"^[a-z][a-z0-9_]*$")
DEFAULT_MAX_LABELS = 1000

VALID_GRANULARITIES = ("record", "per_line", "per_unit")
VALID_FORMATTERS = (
    "none",
    "upper",
    "lower",
    "strip",
    "date_yymmdd",
    "date_iso",
    "decimal_2",
    "decimal_3",
    "int",
)

SUPPORTED_DOCTYPES = (
    "Delivery Note",
    "Stock Entry",
    "Purchase Receipt",
    "Work Order",
    "Batch",
    "Serial No",
    "Item",
)


class MappingPathError(ValueError):
    """Raised when a dotted field path, formatter, or expansion rule is invalid."""


@dataclass(frozen=True)
class FieldMappingSpec:
    """Declarative binding from an ERPNext dotted field path to a Zetik template variable."""

    variable_name: str
    field_path: str
    formatter: str = "none"
    prefix: str = ""
    suffix: str = ""
    static_fallback: str = ""


@dataclass(frozen=True)
class DocTypePrintRule:
    """Print dispatch configuration for an ERPNext DocType."""

    doctype: str
    pool_id: str
    template_commit_id: str | None = None
    granularity: str | None = None
    line_field: str | None = None
    qty_field: str = "qty"
    format: str = "ZPL2"  # noqa: A002
    mappings: tuple[FieldMappingSpec, ...] | None = None
    enabled: bool = True


DEFAULT_DOCTYPE_CONFIGS: dict[str, dict[str, Any]] = {
    "Delivery Note": {
        "granularity": "per_line",
        "line_field": "items",
        "qty_field": "qty",
        "mappings": (
            FieldMappingSpec("document_name", "name"),
            FieldMappingSpec("customer", "customer"),
            FieldMappingSpec("posting_date", "posting_date", formatter="date_yymmdd"),
            FieldMappingSpec("item_code", "item_code"),
            FieldMappingSpec("item_name", "item_name"),
            FieldMappingSpec("qty", "qty", formatter="int"),
            FieldMappingSpec("batch_no", "batch_no"),
            FieldMappingSpec("serial_no", "serial_no"),
            FieldMappingSpec("warehouse", "warehouse"),
        ),
    },
    "Stock Entry": {
        "granularity": "per_line",
        "line_field": "items",
        "qty_field": "qty",
        "mappings": (
            FieldMappingSpec("document_name", "name"),
            FieldMappingSpec("stock_entry_type", "stock_entry_type"),
            FieldMappingSpec("posting_date", "posting_date", formatter="date_yymmdd"),
            FieldMappingSpec("item_code", "item_code"),
            FieldMappingSpec("item_name", "item_name"),
            FieldMappingSpec("qty", "qty", formatter="int"),
            FieldMappingSpec("batch_no", "batch_no"),
            FieldMappingSpec("serial_no", "serial_no"),
            FieldMappingSpec("s_warehouse", "s_warehouse"),
            FieldMappingSpec("t_warehouse", "t_warehouse"),
        ),
    },
    "Purchase Receipt": {
        "granularity": "per_line",
        "line_field": "items",
        "qty_field": "qty",
        "mappings": (
            FieldMappingSpec("document_name", "name"),
            FieldMappingSpec("supplier", "supplier"),
            FieldMappingSpec("posting_date", "posting_date", formatter="date_yymmdd"),
            FieldMappingSpec("item_code", "item_code"),
            FieldMappingSpec("item_name", "item_name"),
            FieldMappingSpec("qty", "qty", formatter="int"),
            FieldMappingSpec("batch_no", "batch_no"),
            FieldMappingSpec("warehouse", "warehouse"),
        ),
    },
    "Work Order": {
        "granularity": "record",
        "line_field": None,
        "qty_field": "qty",
        "mappings": (
            FieldMappingSpec("document_name", "name"),
            FieldMappingSpec("production_item", "production_item"),
            FieldMappingSpec("item_name", "item_name"),
            FieldMappingSpec("qty", "qty", formatter="int"),
            FieldMappingSpec("wip_warehouse", "wip_warehouse"),
            FieldMappingSpec("fg_warehouse", "fg_warehouse"),
            FieldMappingSpec("planned_start_date", "planned_start_date", formatter="date_yymmdd"),
        ),
    },
    "Batch": {
        "granularity": "record",
        "line_field": None,
        "qty_field": "batch_qty",
        "mappings": (
            FieldMappingSpec("batch_id", "name"),
            FieldMappingSpec("item", "item"),
            FieldMappingSpec("item_name", "item_name"),
            FieldMappingSpec("manufacturing_date", "manufacturing_date", formatter="date_yymmdd"),
            FieldMappingSpec("expiry_date", "expiry_date", formatter="date_yymmdd"),
            FieldMappingSpec("batch_qty", "batch_qty", formatter="decimal_2"),
        ),
    },
    "Serial No": {
        "granularity": "record",
        "line_field": None,
        "qty_field": "qty",
        "mappings": (
            FieldMappingSpec("serial_no", "name"),
            FieldMappingSpec("item_code", "item_code"),
            FieldMappingSpec("item_name", "item_name"),
            FieldMappingSpec("batch_no", "batch_no"),
            FieldMappingSpec("warehouse", "warehouse"),
        ),
    },
    "Item": {
        "granularity": "record",
        "line_field": None,
        "qty_field": "qty",
        "mappings": (
            FieldMappingSpec("item_code", "item_code"),
            FieldMappingSpec("item_name", "item_name"),
            FieldMappingSpec("item_group", "item_group"),
            FieldMappingSpec("stock_uom", "stock_uom"),
            FieldMappingSpec("barcode", "barcodes.barcode"),
        ),
    },
}


def _validate_path_segments(field_path: str) -> list[str]:
    if not isinstance(field_path, str):
        raise MappingPathError("field_path must be a string")
    cleaned = field_path.strip()
    if not cleaned:
        raise MappingPathError("field_path must not be empty")
    segments = cleaned.split(".")
    for segment in segments:
        if not _SAFE_SEGMENT_RE.match(segment):
            raise MappingPathError(f"Illegal field path segment `{segment}` in `{field_path}`")
    return segments


def _read_field(obj: Any, key: str) -> tuple[bool, Any]:
    """Read a field from a dict-like or Frappe Document object without invoking arbitrary callables."""
    if isinstance(obj, Mapping):
        if key in obj:
            return True, obj[key]
        return False, None
    get_fn = getattr(obj, "get", None)
    if callable(get_fn):
        sentinel = object()
        val = get_fn(key, sentinel)
        if val is not sentinel:
            return True, val
    if hasattr(obj, "__dict__") and key in obj.__dict__:
        return True, obj.__dict__[key]
    return False, None


def resolve_field_path(doc: Any, field_path: str) -> Any:
    """Resolve a dotted field path strictly on data fields, with zero `eval`."""
    segments = _validate_path_segments(field_path)
    current: Any = doc
    for segment in segments:
        if current is None:
            return None
        if isinstance(current, (list, tuple)):
            if not current:
                return None
            current = current[0]
        found, value = _read_field(current, segment)
        if not found:
            return None
        current = value
    return current


def _resolve_with_parent(primary: Any, parent: Any | None, field_path: str) -> Any:
    segments = _validate_path_segments(field_path)
    found, _ = _read_field(primary, segments[0])
    if found:
        return resolve_field_path(primary, field_path)
    if parent is not None:
        return resolve_field_path(parent, field_path)
    return None


def format_value(
    raw_value: Any,
    formatter: str = "none",
    prefix: str = "",
    suffix: str = "",
    static_fallback: str = "",
) -> str:
    """Apply declarative formatting, prefix, suffix, and static fallback."""
    if raw_value is None or raw_value is False or raw_value == "":
        return static_fallback

    fmt = (formatter or "none").strip()
    if fmt == "none":
        rendered = str(raw_value)
    elif fmt == "upper":
        rendered = str(raw_value).upper()
    elif fmt == "lower":
        rendered = str(raw_value).lower()
    elif fmt == "strip":
        rendered = str(raw_value).strip()
    elif fmt == "date_yymmdd":
        rendered = _format_date(raw_value, "%y%m%d")
    elif fmt == "date_iso":
        rendered = _format_date(raw_value, "%Y-%m-%d")
    elif fmt == "decimal_2":
        rendered = _format_decimal(raw_value, "0.01")
    elif fmt == "decimal_3":
        rendered = _format_decimal(raw_value, "0.001")
    elif fmt == "int":
        try:
            rendered = str(int(round(float(raw_value))))
        except (TypeError, ValueError, OverflowError) as err:
            raise MappingPathError(f"Cannot format value {raw_value!r} as integer") from err
    else:
        raise MappingPathError(f"Unsupported formatter `{fmt}`")

    if not rendered:
        return static_fallback
    return f"{prefix or ''}{rendered}{suffix or ''}"


def _format_date(value: Any, fmt: str) -> str:
    if isinstance(value, (datetime, date)):
        return value.strftime(fmt)
    if isinstance(value, str):
        cleaned = value.strip()
        for pattern in ("%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d"):
            try:
                return datetime.strptime(cleaned[:19], pattern).strftime(fmt)
            except ValueError:
                continue
    raise MappingPathError(f"Cannot format value {value!r} as date `{fmt}`")


def _format_decimal(value: Any, quant: str) -> str:
    try:
        dec = Decimal(str(value)).quantize(Decimal(quant), rounding=ROUND_HALF_UP)
    except (InvalidOperation, ValueError) as err:
        raise MappingPathError(f"Cannot format value {value!r} as decimal") from err
    return str(dec)


def _evaluate_context(
    primary: Any,
    parent: Any | None,
    mappings: Sequence[FieldMappingSpec],
) -> dict[str, str]:
    result: dict[str, str] = {}
    for spec in mappings:
        var_name = spec.variable_name.strip()
        if not var_name:
            raise MappingPathError("Mapping variable_name must not be empty")
        if not spec.field_path or not spec.field_path.strip():
            result[var_name] = spec.static_fallback or ""
            continue
        raw = _resolve_with_parent(primary, parent, spec.field_path)
        result[var_name] = format_value(
            raw,
            formatter=spec.formatter,
            prefix=spec.prefix,
            suffix=spec.suffix,
            static_fallback=spec.static_fallback,
        )
    return result


def evaluate_mapping_rule(
    doc: Any,
    mappings: Sequence[FieldMappingSpec],
    *,
    granularity: str = "record",
    line_field: str | None = None,
    qty_field: str = "qty",
    max_labels: int = DEFAULT_MAX_LABELS,
) -> list[dict[str, str]]:
    """Evaluate a mapping rule into one deterministic variable dictionary per label."""
    if granularity not in VALID_GRANULARITIES:
        raise MappingPathError(
            f"Unsupported granularity `{granularity}`; expected one of {VALID_GRANULARITIES}"
        )

    if granularity == "record":
        return [_evaluate_context(doc, None, mappings)]

    if not line_field:
        raise MappingPathError(f"`line_field` is required for granularity `{granularity}`")

    lines = resolve_field_path(doc, line_field)
    if not lines:
        return []
    if not isinstance(lines, (list, tuple)):
        raise MappingPathError(f"Line field `{line_field}` must resolve to a list of rows")

    payloads: list[dict[str, str]] = []
    for line in lines:
        if granularity == "per_line":
            if len(payloads) + 1 > max_labels:
                raise MappingPathError(f"per_line expansion exceeds safety limit of {max_labels} labels")
            payloads.append(_evaluate_context(line, doc, mappings))
            continue

        qty_raw = resolve_field_path(line, qty_field)
        qty_count = int(math.ceil(float(qty_raw))) if qty_raw else 0
        if qty_count <= 0:
            continue
        if len(payloads) + qty_count > max_labels:
            raise MappingPathError(f"per_unit expansion exceeds safety limit of {max_labels} labels")
        unit_payload = _evaluate_context(line, doc, mappings)
        for _ in range(qty_count):
            payloads.append(dict(unit_payload))

    return payloads


def extract_document_payloads(
    doctype: str,
    doc: Any,
    *,
    rule: DocTypePrintRule | None = None,
    max_labels: int = DEFAULT_MAX_LABELS,
) -> list[dict[str, str]]:
    """Extract label variable dictionaries for an ERPNext DocType using rule overrides or defaults."""
    defaults = DEFAULT_DOCTYPE_CONFIGS.get(doctype)
    if defaults is None and (rule is None or not rule.mappings):
        raise MappingPathError(f"Unsupported DocType `{doctype}` with no custom field mappings configured")

    granularity = (
        rule.granularity if rule and rule.granularity else (defaults["granularity"] if defaults else "record")
    )
    line_field = (
        rule.line_field
        if rule and rule.line_field is not None
        else (defaults["line_field"] if defaults else None)
    )
    qty_field = rule.qty_field if rule and rule.qty_field else (defaults["qty_field"] if defaults else "qty")
    mappings = rule.mappings if rule and rule.mappings else (defaults["mappings"] if defaults else ())

    return evaluate_mapping_rule(
        doc,
        mappings,
        granularity=granularity,
        line_field=line_field,
        qty_field=qty_field,
        max_labels=max_labels,
    )


def parse_doctype_rules_json(
    raw_json: str | None, default_pool_id: str = "", default_format: str = "ZPL2"
) -> dict[str, DocTypePrintRule]:
    """Parse `Zetik Print Settings.doctype_rules_json` into typed `DocTypePrintRule` records."""
    import json

    if not raw_json or not raw_json.strip():
        return {}
    data = json.loads(raw_json)
    if not isinstance(data, dict):
        raise MappingPathError("doctype_rules_json must be a JSON object keyed by DocType name")

    rules: dict[str, DocTypePrintRule] = {}
    for doctype, cfg in data.items():
        if not isinstance(cfg, dict):
            raise MappingPathError(f"Rule for `{doctype}` must be a JSON object")
        raw_mappings = cfg.get("mappings")
        specs: tuple[FieldMappingSpec, ...] | None = None
        if raw_mappings is not None:
            if not isinstance(raw_mappings, list):
                raise MappingPathError(f"Mappings for `{doctype}` must be a JSON list")
            specs = tuple(
                FieldMappingSpec(
                    variable_name=str(item["variable_name"]),
                    field_path=str(item.get("field_path", "")),
                    formatter=str(item.get("formatter", "none")),
                    prefix=str(item.get("prefix", "")),
                    suffix=str(item.get("suffix", "")),
                    static_fallback=str(item.get("static_fallback", "")),
                )
                for item in raw_mappings
            )
        rules[str(doctype)] = DocTypePrintRule(
            doctype=str(doctype),
            pool_id=str(cfg.get("pool_id") or default_pool_id),
            template_commit_id=cfg.get("template_commit_id") or None,
            granularity=cfg.get("granularity") or None,
            line_field=cfg.get("line_field"),
            qty_field=str(cfg.get("qty_field") or "qty"),
            format=str(cfg.get("format") or default_format),
            mappings=specs,
            enabled=bool(cfg.get("enabled", True)),
        )
    return rules
