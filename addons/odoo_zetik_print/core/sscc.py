# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""GS1 SSCC-18 Modulo-10 validation, Edge allocation orchestration, and EDI DESADV sync helpers."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any


class SsccValidationError(ValueError):
    """Raised when an SSCC-18 identifier fails GS1 format or Modulo-10 validation."""


@dataclass(frozen=True)
class SsccResolution:
    """Result of allocating or validating an SSCC-18 identifier through `zetik-edge`."""

    sscc: str
    mode: str
    extension_digit: int
    check_digit: int
    pool_id: str | None = None
    lease_id: str | None = None
    company_prefix: str | None = None
    serial_reference: str | None = None


def compute_sscc_check_digit(body_17: str) -> str:
    """Compute the GS1 Modulo-10 check digit for a 17-digit SSCC body."""
    if not isinstance(body_17, str):
        raise SsccValidationError("SSCC body must be a string")
    cleaned = body_17.strip()
    if len(cleaned) != 17 or not cleaned.isascii() or not cleaned.isdigit():
        raise SsccValidationError("SSCC body must be exactly 17 ASCII digits")

    # GS1 Modulo-10: from right to left, alternate weights 3 and 1 starting with 3.
    total = 0
    for idx, ch in enumerate(reversed(cleaned)):
        weight = 3 if idx % 2 == 0 else 1
        total += int(ch) * weight
    check = (10 - (total % 10)) % 10
    return str(check)


def validate_sscc18(sscc: str) -> str:
    """Validate an 18-digit GS1 SSCC-18 string and its Modulo-10 check digit."""
    if not isinstance(sscc, str):
        raise SsccValidationError("SSCC-18 must be a string")
    cleaned = sscc.strip()
    if len(cleaned) != 18 or not cleaned.isascii() or not cleaned.isdigit():
        raise SsccValidationError("SSCC-18 must be exactly 18 ASCII digits")
    expected = compute_sscc_check_digit(cleaned[:17])
    if cleaned[17] != expected:
        raise SsccValidationError(
            f"Invalid SSCC-18 Modulo-10 check digit: expected {expected}, got {cleaned[17]}"
        )
    return cleaned


def resolve_package_sscc(
    client: Any,
    existing_sscc: str | None = None,
    *,
    pool_id: str | None = None,
    extension_digit: int | None = None,
    company_prefix: str | None = None,
) -> SsccResolution:
    """Allocate a fresh SSCC-18 or validate an existing one via `zetik-edge`."""
    cleaned_existing = (existing_sscc or "").strip() if isinstance(existing_sscc, str) else ""
    if cleaned_existing:
        validated_local = validate_sscc18(cleaned_existing)
        resp = client.validate_sscc(validated_local)
        if not resp.get("valid"):
            raise SsccValidationError(f"Edge rejected SSCC-18 '{validated_local}'")
        sscc_out = validate_sscc18(str(resp.get("sscc") or validated_local))
        return SsccResolution(
            sscc=sscc_out,
            mode=str(resp.get("mode") or "validated"),
            extension_digit=int(resp.get("extension_digit", int(sscc_out[0]))),
            check_digit=int(resp.get("check_digit", int(sscc_out[17]))),
        )

    kwargs: dict[str, Any] = {}
    if pool_id:
        kwargs["pool_id"] = pool_id
    if extension_digit is not None:
        kwargs["extension_digit"] = int(extension_digit)
    if company_prefix:
        kwargs["company_prefix"] = company_prefix.strip()
    resp = client.allocate_sscc(**kwargs)
    sscc_out = validate_sscc18(str(resp.get("sscc") or ""))
    return SsccResolution(
        sscc=sscc_out,
        mode=str(resp.get("mode") or "allocated"),
        extension_digit=int(resp.get("extension_digit", int(sscc_out[0]))),
        check_digit=int(resp.get("check_digit", int(sscc_out[17]))),
        pool_id=resp.get("pool_id"),
        lease_id=resp.get("lease_id"),
        company_prefix=resp.get("company_prefix"),
        serial_reference=resp.get("serial_reference"),
    )


def build_package_sync_values(sscc: str, *, sync_package_name: bool = False) -> dict[str, str]:
    """Build Odoo `stock.quant.package` write values, optionally syncing `name` for EDI DESADV."""
    validated = validate_sscc18(sscc)
    vals = {"zetik_sscc": validated}
    if sync_package_name:
        vals["name"] = validated
    return vals
