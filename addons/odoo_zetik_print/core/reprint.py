# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Supervisor-gated controlled reprint validation and deterministic idempotency-key planning."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any, Sequence

from .idempotency import build_reprint_idempotency_key

REPRINT_REASON_CHOICES: tuple[tuple[str, str], ...] = (
    ("damaged_label", "Damaged Label"),
    ("unreadable_barcode", "Unreadable Barcode"),
    ("lost_at_dock", "Lost at Dock"),
    ("quality_audit", "Quality / Compliance Audit"),
)

REPRINT_REASON_LABELS: dict[str, str] = dict(REPRINT_REASON_CHOICES)


class ReprintPermissionError(PermissionError):
    """Raised when a non-supervisor attempts to execute a controlled reprint."""


class ReprintValidationError(ValueError):
    """Raised when a controlled reprint request is missing a valid reason or payload."""


@dataclass(frozen=True)
class ReprintDispatchPlan:
    """Validated plan for dispatching an identical controlled reprint to `zetik-edge`."""

    seq: int
    idempotency_key: str
    reason: str
    reason_label: str
    note: str
    operator_name: str
    items: list[dict[str, Any]]


def validate_reprint_request(
    *,
    is_supervisor: bool,
    reason: str | None,
    note: str | None = "",
) -> tuple[str, str, str]:
    """Enforce supervisor authorization and mandatory reason selection for controlled reprints."""
    if not is_supervisor:
        raise ReprintPermissionError(
            "Controlled reprints require the Zetik Supervisor security group."
        )
    cleaned_reason = (reason or "").strip() if isinstance(reason, str) else ""
    if not cleaned_reason or cleaned_reason not in REPRINT_REASON_LABELS:
        raise ReprintValidationError(
            "A valid reprint reason must be selected (damaged_label, unreadable_barcode, lost_at_dock, quality_audit)."
        )
    cleaned_note = (note or "").strip() if isinstance(note, str) else ""
    return cleaned_reason, REPRINT_REASON_LABELS[cleaned_reason], cleaned_note


def reprint_reason_with_note(reason_label: str, note: str | None) -> str:
    """The reason of a reprint as `zetik-edge` records it in its ledger, for the first attempt and each Retry."""
    return f"{reason_label}: {note}" if note else reason_label


def build_reprint_dispatch_plan(
    *,
    db_name: str,
    res_model: str,
    res_id: int,
    existing_reprint_count: int,
    is_supervisor: bool,
    reason: str | None,
    note: str | None = "",
    operator_name: str = "",
    original_items: Sequence[dict[str, Any]] = (),
) -> ReprintDispatchPlan:
    """Validate permissions/reason and mint the next `odoo:{db}:{model}:{id}:reprint:{seq}` key."""
    cleaned_reason, reason_label, cleaned_note = validate_reprint_request(
        is_supervisor=is_supervisor,
        reason=reason,
        note=note,
    )
    if isinstance(existing_reprint_count, bool) or not isinstance(existing_reprint_count, int) or existing_reprint_count < 0:
        raise ReprintValidationError("existing_reprint_count must be a non-negative integer")
    if not original_items:
        raise ReprintValidationError("Original print job payload is empty and cannot be reprinted")

    next_seq = existing_reprint_count + 1
    key = build_reprint_idempotency_key(
        db_name=db_name,
        model=res_model,
        record_id=res_id,
        seq=next_seq,
    )

    cloned_items: list[dict[str, Any]] = []
    for item in original_items:
        if not isinstance(item, dict):
            raise ReprintValidationError("Each original payload item must be a dict")
        raw_vars = item.get("variables")
        cloned_vars = dict(raw_vars) if isinstance(raw_vars, dict) else {}
        cloned_entry = dict(item)
        cloned_entry["variables"] = cloned_vars
        cloned_items.append(cloned_entry)

    return ReprintDispatchPlan(
        seq=next_seq,
        idempotency_key=key,
        reason=cleaned_reason,
        reason_label=reason_label,
        note=cleaned_note,
        operator_name=(operator_name or "").strip() or "Supervisor",
        items=cloned_items,
    )
