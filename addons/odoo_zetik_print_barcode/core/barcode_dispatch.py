# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Pure-Python payload and toast builders for Odoo Enterprise `stock_barcode` handheld printing."""

from __future__ import annotations

from typing import Any, Mapping, Sequence


def resolve_barcode_scan_context(
    *,
    picking_name: str = "",
    line_id: int | None = None,
    package_name: str = "",
    lot_name: str = "",
    product_code: str = "",
    scanned_barcode: str = "",
) -> dict[str, str]:
    """Build normalized extra template variables from the active mobile barcode screen state."""
    context: dict[str, str] = {
        "dispatch_channel": "stock_barcode",
    }
    if picking_name and str(picking_name).strip():
        context["picking_name"] = str(picking_name).strip()
    if line_id is not None and int(line_id) > 0:
        context["active_line_id"] = str(int(line_id))
    if package_name and str(package_name).strip():
        context["package_name"] = str(package_name).strip()
    if lot_name and str(lot_name).strip():
        context["lot_name"] = str(lot_name).strip()
    if product_code and str(product_code).strip():
        context["product_code"] = str(product_code).strip()
    if scanned_barcode and str(scanned_barcode).strip():
        context["scanned_barcode"] = str(scanned_barcode).strip()
    return context


def _format_failover_summary(failovers: Sequence[Mapping[str, Any]] | None) -> str:
    if not failovers:
        return "standby printer engaged"
    parts = []
    for item in failovers:
        src = str(item.get("from_printer_id") or "primary")
        dst = str(item.get("to_printer_id") or "standby")
        reason = str(item.get("reason") or "hardware fault")
        parts.append(f"{src} -> {dst} ({reason})")
    return "; ".join(parts)


def build_barcode_dispatch_result(
    *,
    ok: bool,
    job_id: int | None = None,
    status: str = "",
    pool_name: str = "",
    routing_level: str = "",
    total_labels: int = 0,
    has_failover: bool = False,
    failovers: Sequence[Mapping[str, Any]] | None = None,
    error_message: str = "",
    lan_fallback_eligible: bool = False,
) -> dict[str, Any]:
    """Format a compact handheld scanner toast payload with zero page reload / zero PDF popup."""
    is_belt_printer = routing_level == "operator"
    pool_label = pool_name or "Zetik pool"
    target_desc = f"belt printer ({pool_label})" if is_belt_printer else pool_label
    failover_text = _format_failover_summary(failovers) if has_failover else ""

    if not ok:
        err_text = (error_message or "Zetik print dispatch failed").strip()
        return {
            "ok": False,
            "severity": "danger",
            "title": "Zetik Print Failed",
            "message": f"{pool_label}: {err_text}",
            "job_id": job_id or False,
            "retry_job_id": job_id or False,
            "status": status or "failed",
            "pool_name": pool_label,
            "routing_level": routing_level,
            "is_belt_printer": is_belt_printer,
            "total_labels": 0,
            "has_failover": False,
            "failover_summary": "",
            "can_retry": bool(job_id),
            "lan_fallback_eligible": bool(lan_fallback_eligible),
            "error": err_text,
        }

    label_word = "label" if int(total_labels) == 1 else "labels"
    if has_failover:
        return {
            "ok": True,
            "severity": "warning",
            "title": "Zetik Auto-Failover",
            "message": f"Printed {int(total_labels)} {label_word} on {target_desc} — failover: {failover_text}.",
            "job_id": job_id or False,
            "retry_job_id": False,
            "status": status or "completed",
            "pool_name": pool_label,
            "routing_level": routing_level,
            "is_belt_printer": is_belt_printer,
            "total_labels": int(total_labels),
            "has_failover": True,
            "failover_summary": failover_text,
            "can_retry": False,
            "lan_fallback_eligible": False,
            "error": False,
        }

    return {
        "ok": True,
        "severity": "success",
        "title": "Zetik Printed",
        "message": f"Printed {int(total_labels)} {label_word} to {target_desc}.",
        "job_id": job_id or False,
        "retry_job_id": False,
        "status": status or "completed",
        "pool_name": pool_label,
        "routing_level": routing_level,
        "is_belt_printer": is_belt_printer,
        "total_labels": int(total_labels),
        "has_failover": False,
        "failover_summary": "",
        "can_retry": False,
        "lan_fallback_eligible": False,
        "error": False,
    }
