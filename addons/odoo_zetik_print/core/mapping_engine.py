# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Zero-eval typed dotted-path field traversal and granularity expansion engine."""

from __future__ import annotations

from dataclasses import dataclass
from datetime import date, datetime
from decimal import Decimal, InvalidOperation, ROUND_HALF_UP
import math
import re
from typing import Any, Callable, Iterable, Mapping, Sequence

_SAFE_SEGMENT_RE = re.compile(r"^[a-z][a-z0-9_]*$")
_MULTI_RECORD_TYPES = frozenset({"one2many", "many2many"})
_RELATIONAL_TYPES = _MULTI_RECORD_TYPES | {"many2one"}
_DEFAULT_MAX_PER_UNIT_LABELS = 1000

# Gives the fields of a model from its name.
FieldsOf = Callable[[str], Mapping[str, Any]]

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


class MappingPathError(ValueError):
    """Raised when a dotted field path is invalid, unsafe, or does not match ORM metadata."""


@dataclass(frozen=True)
class FieldDescriptor:
    """Minimal typed field metadata mirroring Odoo's `fields.Field` attributes."""

    type: str
    comodel_name: str | None = None


class DictRecord:
    """Lightweight pure-Python record double exposing `_name` and `_fields` like Odoo ORM."""

    def __init__(
        self,
        model: str,
        fields: dict[str, FieldDescriptor],
        values: dict[str, Any],
    ) -> None:
        self._name = model
        self._fields = fields
        self._values = values

    def __getitem__(self, key: str) -> Any:
        return self._values.get(key)

    def __bool__(self) -> bool:
        return True


@dataclass(frozen=True)
class FieldMappingSpec:
    """Declarative binding from an Odoo dotted field path to a Zetik template variable."""

    variable_name: str
    field_path: str
    formatter: str = "none"
    prefix: str = ""
    suffix: str = ""
    static_fallback: str = ""


def _get_fields_map(record: Any) -> Mapping[str, Any]:
    fields_map = getattr(record, "_fields", None)
    if not isinstance(fields_map, Mapping):
        raise MappingPathError(
            f"Record {type(record).__name__} does not expose an ORM `_fields` descriptor map"
        )
    return fields_map


def _read_field_value(record: Any, field_name: str) -> Any:
    if isinstance(record, DictRecord):
        return record[field_name]
    # Odoo ORM recordsets support `record[field_name]` without dynamic attribute execution.
    return record[field_name]


def _field_type(descriptor: Any) -> str:
    ftype = getattr(descriptor, "type", None)
    if not isinstance(ftype, str):
        raise MappingPathError("Field descriptor is missing a string `type` attribute")
    return ftype


def _is_empty_record(value: Any) -> bool:
    if value is None or value is False:
        return True
    # Odoo empty recordsets evaluate to False while non-empty recordsets are truthy.
    if hasattr(value, "_fields") and not bool(value):
        return True
    return False


def _validate_path_segments(field_path: str) -> list[str]:
    if not isinstance(field_path, str):
        raise MappingPathError("field_path must be a string")
    cleaned = field_path.strip()
    if not cleaned:
        raise MappingPathError("field_path must not be empty")
    segments = cleaned.split(".")
    for segment in segments:
        if not _SAFE_SEGMENT_RE.match(segment):
            raise MappingPathError(
                f"Illegal field path segment `{segment}` in `{field_path}`"
            )
    return segments


def _segment_descriptor(
    fields_map: Mapping[str, Any], model_name: str, segments: Sequence[str], idx: int
) -> Any:
    """Return the field that a segment names on a model, or say why the path cannot go through it."""
    segment = segments[idx]
    path = ".".join(segments)
    if segment not in fields_map:
        raise MappingPathError(f"Field `{segment}` does not exist on model `{model_name}` (path `{path}`)")
    descriptor = fields_map[segment]
    ftype = _field_type(descriptor)
    if idx < len(segments) - 1 and ftype not in _RELATIONAL_TYPES:
        raise MappingPathError(
            f"Cannot traverse through non-relational field `{model_name}.{segment}` "
            f"of type `{ftype}` (path `{path}`)"
        )
    return descriptor


def _follow_path(record: Any, field_path: str) -> Any:
    """Read the last field of a dotted path as Odoo gives it. A relation gives its records."""
    segments = _validate_path_segments(field_path)
    current = record

    for idx, segment in enumerate(segments):
        if _is_empty_record(current):
            return None

        model_name = getattr(current, "_name", type(current).__name__)
        is_last = idx == len(segments) - 1
        ftype = _field_type(_segment_descriptor(_get_fields_map(current), model_name, segments, idx))

        value = _read_field_value(current, segment)
        if not is_last and ftype in _MULTI_RECORD_TYPES:
            # On multi-record relations mid-path, take the first record if present.
            items = list(value) if value else []
            current = items[0] if items else None
        else:
            current = value

    return None if _is_empty_record(current) else current


def resolve_field_path(record: Any, field_path: str) -> Any:
    """Resolve a dotted field path (`a.b.c`) strictly via `_fields` metadata, with zero `eval`."""
    current = _follow_path(record, field_path)
    # For a terminal many2one record, return its display name or name if available.
    if hasattr(current, "_fields"):
        if hasattr(current, "__len__") and len(current) > 1:
            raise MappingPathError(
                f"`{field_path.strip()}` gives {len(current)} `{current._name}` records, but a label value needs only one"
            )
        fields_map = _get_fields_map(current)
        if "display_name" in fields_map:
            return _read_field_value(current, "display_name")
        if "name" in fields_map:
            return _read_field_value(current, "name")
    return current


def _try_resolve_with_fallback_record(
    primary_record: Any,
    parent_record: Any | None,
    field_path: str,
) -> Any:
    """Resolve `field_path` on `primary_record`, falling back to `parent_record` if first segment belongs to parent."""
    parent_fields = None if parent_record is None else _get_fields_map(parent_record)
    if _starts_from_parent(field_path, _get_fields_map(primary_record), parent_fields):
        return resolve_field_path(parent_record, field_path)
    # When neither has the field, the error names the primary model.
    return resolve_field_path(primary_record, field_path)


def _starts_from_parent(
    field_path: str, primary_fields: Mapping[str, Any], parent_fields: Mapping[str, Any] | None
) -> bool:
    """Tell whether only the parent record has the first field of `field_path`."""
    first = _validate_path_segments(field_path)[0]
    return first not in primary_fields and parent_fields is not None and first in parent_fields


def _check_path(model_name: str, field_path: str, fields_of: FieldsOf) -> tuple[str, str, Any]:
    """Follow `field_path` from model to model. Returns the model and the name of its last field, and the field."""
    segments = _validate_path_segments(field_path)
    last = len(segments) - 1
    for idx in range(last):
        model_name = _segment_descriptor(fields_of(model_name), model_name, segments, idx).comodel_name
    return model_name, segments[last], _segment_descriptor(fields_of(model_name), model_name, segments, last)


def check_rule_paths(
    model_name: str,
    field_paths: Iterable[str],
    fields_of: FieldsOf,
    granularity: str = "record",
    line_field: str | None = None,
    qty_field: str = "quantity",
) -> None:
    """Refuse the paths that `evaluate_mapping_rule` could not read on any record of `model_name`.

    `fields_of` gives the fields of a model from its name. No record is read, so an empty relation does not
    hide a wrong field after it. An empty path is valid: the static fallback gives the value.
    """
    target_model, parent_fields = model_name, None
    if granularity != "record":
        lines_owner, lines_name, lines = _check_path(
            model_name, _required_line_field(granularity, line_field), fields_of
        )
        if _field_type(lines) not in _MULTI_RECORD_TYPES:
            raise MappingPathError(
                f"Field `{lines_name}` on model `{lines_owner}` is not a list of lines (type `{lines.type}`)"
            )
        target_model, parent_fields = lines.comodel_name, fields_of(model_name)
        if granularity == "per_unit":
            _check_path(target_model, qty_field, fields_of)

    for field_path in field_paths:
        if not field_path or not field_path.strip():
            continue
        from_parent = _starts_from_parent(field_path, fields_of(target_model), parent_fields)
        _check_path(model_name if from_parent else target_model, field_path, fields_of)


def format_value(
    raw_value: Any,
    formatter: str = "none",
    prefix: str = "",
    suffix: str = "",
    static_fallback: str = "",
) -> str:
    """Apply declarative formatting and prefix/suffix/fallback to a resolved value."""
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
        rendered = str(int(round(_finite_number(raw_value))))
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


def _finite_number(value: Any) -> float:
    try:
        number = float(value)
    except (TypeError, ValueError) as err:
        raise MappingPathError(f"Cannot read value {value!r} as a number") from err
    if not math.isfinite(number):
        raise MappingPathError(f"Cannot read value {value!r} as a number")
    return number


def _format_decimal(value: Any, quant: str) -> str:
    try:
        dec = Decimal(str(value)).quantize(Decimal(quant), rounding=ROUND_HALF_UP)
    except (InvalidOperation, ValueError) as err:
        raise MappingPathError(f"Cannot format value {value!r} as decimal") from err
    return str(dec)


def _evaluate_single_context(
    primary_record: Any,
    parent_record: Any | None,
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
        raw_value = _try_resolve_with_fallback_record(
            primary_record, parent_record, spec.field_path
        )
        try:
            result[var_name] = format_value(
                raw_value,
                formatter=spec.formatter,
                prefix=spec.prefix,
                suffix=spec.suffix,
                static_fallback=spec.static_fallback,
            )
        except MappingPathError as err:
            raise MappingPathError(f"{err} (path `{spec.field_path.strip()}`)") from err
    return result


def _required_line_field(granularity: str, line_field: str | None) -> str:
    if not line_field:
        raise MappingPathError(
            f"`line_field` is required for granularity `{granularity}`"
        )
    return line_field


def evaluate_mapping_rule(
    record: Any,
    mappings: Sequence[FieldMappingSpec],
    granularity: str = "record",
    line_field: str | None = None,
    qty_field: str = "quantity",
    max_labels: int = _DEFAULT_MAX_PER_UNIT_LABELS,
) -> list[dict[str, str]]:
    """Evaluate a mapping rule into one deterministic variable dictionary per label."""
    if granularity not in VALID_GRANULARITIES:
        raise MappingPathError(
            f"Unsupported granularity `{granularity}`; expected one of {VALID_GRANULARITIES}"
        )

    if granularity == "record":
        return [_evaluate_single_context(record, None, mappings)]

    lines_raw = _follow_path(record, _required_line_field(granularity, line_field))
    if not lines_raw:
        return []
    lines: Iterable[Any] = lines_raw

    payloads: list[dict[str, str]] = []
    for line in lines:
        if granularity == "per_line":
            payloads.append(_evaluate_single_context(line, record, mappings))
            continue

        # per_unit
        qty_raw = resolve_field_path(line, qty_field)
        qty_count = math.ceil(_finite_number(qty_raw)) if qty_raw else 0
        if qty_count <= 0:
            continue
        if len(payloads) + qty_count > max_labels:
            raise MappingPathError(
                f"per_unit expansion exceeds safety limit of {max_labels} labels"
            )
        unit_payload = _evaluate_single_context(line, record, mappings)
        for _ in range(qty_count):
            payloads.append(dict(unit_payload))

    return payloads
