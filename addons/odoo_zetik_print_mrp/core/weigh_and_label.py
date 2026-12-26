# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Pure-Python shop-floor weight acquisition, UoM conversion, BBD, and INCO allergen helpers."""

from __future__ import annotations

from dataclasses import dataclass
from datetime import date, datetime, timedelta
from decimal import Decimal, InvalidOperation, ROUND_HALF_UP
from typing import Any, Iterable, Mapping

_MG_PER_G = Decimal("1000")
_MG_PER_KG = Decimal("1000000")
_MG_PER_LB = Decimal("453592.37")
_MG_PER_OZ = Decimal("28349.523125")

_UOM_MG_FACTORS: dict[str, Decimal] = {
    "mg": Decimal("1"),
    "milligram": Decimal("1"),
    "milligrams": Decimal("1"),
    "g": _MG_PER_G,
    "gr": _MG_PER_G,
    "gram": _MG_PER_G,
    "grams": _MG_PER_G,
    "kg": _MG_PER_KG,
    "kgs": _MG_PER_KG,
    "kilogram": _MG_PER_KG,
    "kilograms": _MG_PER_KG,
    "t": Decimal("1000000000"),
    "ton": Decimal("1000000000"),
    "tonne": Decimal("1000000000"),
    "lb": _MG_PER_LB,
    "lbs": _MG_PER_LB,
    "pound": _MG_PER_LB,
    "pounds": _MG_PER_LB,
    "oz": _MG_PER_OZ,
    "ounce": _MG_PER_OZ,
    "ounces": _MG_PER_OZ,
}


class WeightAcquisitionError(ValueError):
    """Raised when a valid non-negative integer-milligram weight cannot be resolved."""


@dataclass(frozen=True)
class AcquiredWeight:
    """Resolved shop-floor weight in exact integer milligrams with provenance."""

    net_weight_mg: int
    tare_weight_mg: int
    gross_weight_mg: int
    source: str
    stable: bool
    scale_id: str = ""
    timestamp_utc: str = ""


def _require_int_mg(value: Any, label: str) -> int:
    if type(value) is not int:
        raise WeightAcquisitionError(f"{label} must be an exact integer in milligrams")
    if value < 0:
        raise WeightAcquisitionError(f"{label} must be non-negative")
    return value


def _mg_per_unit(uom_name: str, kg_factor_inv: Decimal | None = None) -> Decimal:
    if kg_factor_inv is not None:
        if not isinstance(kg_factor_inv, Decimal):
            try:
                kg_factor_inv = Decimal(str(kg_factor_inv))
            except InvalidOperation as err:
                raise WeightAcquisitionError(f"Invalid kg_factor_inv: {kg_factor_inv!r}") from err
        if kg_factor_inv <= 0:
            raise WeightAcquisitionError("kg_factor_inv must be strictly positive")
        return kg_factor_inv * _MG_PER_KG

    normalized = (uom_name or "").strip().lower()
    if normalized in _UOM_MG_FACTORS:
        return _UOM_MG_FACTORS[normalized]
    raise WeightAcquisitionError(
        f"Unsupported weight UoM `{uom_name}` without explicit kg_factor_inv"
    )


def kg_per_unit(factor: float, kg_factor: float) -> Decimal:
    """Size of a unit in kilograms, for `kg_factor_inv`, from two Odoo 19 factors with the same root unit."""
    return Decimal(str(factor)) / Decimal(str(kg_factor))


def convert_mg_to_uom(
    weight_mg: int,
    uom_name: str = "kg",
    *,
    kg_factor_inv: Decimal | None = None,
) -> Decimal:
    """Convert exact integer milligrams to an Odoo weight UoM using exact `Decimal` division."""
    mg = _require_int_mg(weight_mg, "weight_mg")
    unit_mg = _mg_per_unit(uom_name, kg_factor_inv=kg_factor_inv)
    result = Decimal(mg) / unit_mg
    return result.normalize() if result != 0 else Decimal("0")


def parse_weight_to_mg(
    value: Decimal | int | float | str,
    uom_name: str = "kg",
    *,
    kg_factor_inv: Decimal | None = None,
) -> int:
    """Parse an operator or theoretical weight into exact integer milligrams via `Decimal`."""
    if isinstance(value, bool) or value is None:
        raise WeightAcquisitionError("Weight value must be numeric")
    try:
        dec_val = value if isinstance(value, Decimal) else Decimal(str(value).strip())
    except (InvalidOperation, AttributeError) as err:
        raise WeightAcquisitionError(f"Invalid weight value: {value!r}") from err
    if not dec_val.is_finite() or dec_val < 0:
        raise WeightAcquisitionError("Weight value must be a finite non-negative number")
    unit_mg = _mg_per_unit(uom_name, kg_factor_inv=kg_factor_inv)
    mg_dec = (dec_val * unit_mg).quantize(Decimal("1"), rounding=ROUND_HALF_UP)
    return int(mg_dec)


def format_weight_kg(weight_mg: int, *, decimals: int = 3) -> str:
    """Format exact integer milligrams as kilograms with fixed decimal places (no float drift)."""
    mg = _require_int_mg(weight_mg, "weight_mg")
    kg = Decimal(mg) / _MG_PER_KG
    quant = Decimal("1").scaleb(-decimals) if decimals > 0 else Decimal("1")
    return f"{kg.quantize(quant, rounding=ROUND_HALF_UP):f}"


def format_weight_g(weight_mg: int) -> str:
    """Format exact integer milligrams as grams, stripping redundant trailing fractional zeros."""
    mg = _require_int_mg(weight_mg, "weight_mg")
    grams = Decimal(mg) / _MG_PER_G
    if grams == grams.to_integral_value():
        return str(int(grams))
    return format(grams.normalize(), "f")


def resolve_workorder_weight(
    *,
    scale_reading: Mapping[str, Any] | None = None,
    manual_weight: Decimal | int | float | str | None = None,
    manual_uom: str = "kg",
    manual_kg_factor_inv: Decimal | None = None,
    theoretical_weight_mg: int | None = None,
) -> AcquiredWeight:
    """Resolve workorder weight via cascade: stabilized scale -> manual entry -> theoretical."""
    if scale_reading is not None:
        is_stable = bool(scale_reading.get("stable"))
        if is_stable:
            net_mg = _require_int_mg(scale_reading.get("weight_mg"), "scale.weight_mg")
            tare_mg = _require_int_mg(scale_reading.get("tare_mg", 0), "scale.tare_mg")
            return AcquiredWeight(
                net_weight_mg=net_mg,
                tare_weight_mg=tare_mg,
                gross_weight_mg=net_mg + tare_mg,
                source="scale",
                stable=True,
                scale_id=str(scale_reading.get("scale_id") or ""),
                timestamp_utc=str(scale_reading.get("timestamp_utc") or ""),
            )

    if manual_weight is not None and str(manual_weight).strip() != "":
        net_mg = parse_weight_to_mg(
            manual_weight,
            manual_uom,
            kg_factor_inv=manual_kg_factor_inv,
        )
        return AcquiredWeight(
            net_weight_mg=net_mg,
            tare_weight_mg=0,
            gross_weight_mg=net_mg,
            source="manual",
            stable=True,
        )

    if theoretical_weight_mg is not None:
        net_mg = _require_int_mg(theoretical_weight_mg, "theoretical_weight_mg")
        return AcquiredWeight(
            net_weight_mg=net_mg,
            tare_weight_mg=0,
            gross_weight_mg=net_mg,
            source="theoretical",
            stable=True,
        )

    if scale_reading is not None and not bool(scale_reading.get("stable")):
        raise WeightAcquisitionError(
            "Scale reading is not stabilized and no manual or theoretical fallback was provided"
        )
    raise WeightAcquisitionError(
        "No weight available from edge scale, manual entry, or theoretical weight"
    )


def compute_best_before_date(
    production_date: date | datetime | None,
    shelf_life_days: int | None,
) -> tuple[str, str]:
    """Compute best-before date as `(YYYY-MM-DD, YYMMDD)` from production date and shelf-life days."""
    if production_date is None or not shelf_life_days or int(shelf_life_days) <= 0:
        return ("", "")
    base_date = production_date.date() if isinstance(production_date, datetime) else production_date
    bbd = base_date + timedelta(days=int(shelf_life_days))
    return (bbd.strftime("%Y-%m-%d"), bbd.strftime("%y%m%d"))


def format_inco_allergens(raw_allergens: str | Iterable[str] | None) -> str:
    """Normalize EU INCO 1169/2011 allergens to a deduplicated, uppercase comma-separated list."""
    if not raw_allergens:
        return ""
    if isinstance(raw_allergens, str):
        tokens = raw_allergens.split(",")
    else:
        tokens = list(raw_allergens)

    seen: set[str] = set()
    ordered: list[str] = []
    for token in tokens:
        cleaned = str(token or "").strip().upper()
        if cleaned and cleaned not in seen:
            seen.add(cleaned)
            ordered.append(cleaned)
    return ", ".join(ordered)


def build_finished_goods_variables(
    *,
    weight: AcquiredWeight,
    produced_qty: Decimal | int | str,
    produced_uom: str = "kg",
    lot_name: str = "",
    best_before_iso: str = "",
    best_before_yymmdd: str = "",
    allergens: str = "",
    workcenter_code: str = "",
    workorder_name: str = "",
    production_name: str = "",
) -> dict[str, str]:
    """Build deterministic string variables for finished-goods thermal label printing."""
    qty_str = format(produced_qty, "f") if isinstance(produced_qty, Decimal) else str(produced_qty)
    return {
        "net_weight_mg": str(weight.net_weight_mg),
        "net_weight_g": format_weight_g(weight.net_weight_mg),
        "net_weight_kg": format_weight_kg(weight.net_weight_mg),
        "tare_weight_mg": str(weight.tare_weight_mg),
        "gross_weight_mg": str(weight.gross_weight_mg),
        "gross_weight_kg": format_weight_kg(weight.gross_weight_mg),
        "weight_source": weight.source,
        "scale_id": weight.scale_id,
        "scale_stable": "true" if weight.stable else "false",
        "produced_qty": qty_str,
        "produced_uom": (produced_uom or "").strip(),
        "lot_name": (lot_name or "").strip(),
        "best_before_date": (best_before_iso or "").strip(),
        "best_before_yymmdd": (best_before_yymmdd or "").strip(),
        "allergens": format_inco_allergens(allergens),
        "workcenter_code": (workcenter_code or "").strip(),
        "workorder_name": (workorder_name or "").strip(),
        "production_name": (production_name or "").strip(),
    }
