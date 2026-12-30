# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Safe HTML Chatter status badge renderers for Odoo `mail.thread`."""

from __future__ import annotations

from html import escape
from typing import Any, Mapping, Sequence
from urllib.parse import urlparse


def _safe_http_url(url: str | None) -> str | None:
    if not url or not isinstance(url, str):
        return None
    cleaned = url.strip()
    parsed = urlparse(cleaned)
    if parsed.scheme not in ("http", "https") or not parsed.netloc:
        return None
    return cleaned


def _format_printer_breakdown(printed_by_printer: Mapping[str, int] | None) -> str:
    if not printed_by_printer:
        return "n/a"
    parts = [
        f"{escape(str(printer))} ({int(count)})"
        for printer, count in sorted(printed_by_printer.items())
    ]
    return ", ".join(parts)


def render_printed_badge(
    job_id: str,
    pool_name: str,
    total_labels: int,
    printed_by_printer: Mapping[str, int] | None = None,
    deduplicated: bool = False,
    ledger_ref: str | None = None,
    identifier_label: str | None = None,
) -> str:
    """Render a green Chatter confirmation badge for a completed or deduplicated print job."""
    status_text = "Deduplicated" if deduplicated else "Printed"
    printers_html = _format_printer_breakdown(printed_by_printer)
    details = [
        f"<strong>Pool:</strong> {escape(pool_name)}",
        f"<strong>Labels:</strong> {int(total_labels)}",
        f"<strong>Printers:</strong> {printers_html}",
        f"<strong>Job ID:</strong> <code>{escape(job_id)}</code>",
    ]
    if identifier_label:
        details.append(f"<strong>Ref / Lot / SSCC:</strong> <code>{escape(identifier_label)}</code>")
    if ledger_ref:
        details.append(f"<strong>Ledger:</strong> <code>{escape(ledger_ref)}</code>")

    return (
        "<div class=\"o_zetik_chatter_badge\">"
        f"<span class=\"badge rounded-pill bg-success text-white\">Zetik: {status_text}</span> "
        + " &middot; ".join(details)
        + "</div>"
    )


def render_failover_badge(
    job_id: str,
    pool_name: str,
    total_labels: int,
    printed_by_printer: Mapping[str, int] | None = None,
    failovers: Sequence[Mapping[str, Any]] = (),
    ledger_ref: str | None = None,
    identifier_label: str | None = None,
) -> str:
    """Render an orange Chatter alert badge when automatic printer failover occurred."""
    printers_html = _format_printer_breakdown(printed_by_printer)
    transitions = []
    for item in failovers:
        src = escape(str(item.get("from_printer_id") or "primary"))
        dst = escape(str(item.get("to_printer_id") or "standby"))
        reason = escape(str(item.get("reason") or "hardware fault"))
        transitions.append(f"<code>{src}</code> &rarr; <code>{dst}</code> ({reason})")
    transition_html = "; ".join(transitions) if transitions else "standby printer engaged"

    details = [
        f"<strong>Pool:</strong> {escape(pool_name)}",
        f"<strong>Failover:</strong> {transition_html}",
        f"<strong>Labels:</strong> {int(total_labels)}",
        f"<strong>Printers:</strong> {printers_html}",
        f"<strong>Job ID:</strong> <code>{escape(job_id)}</code>",
    ]
    if identifier_label:
        details.append(f"<strong>Ref / Lot / SSCC:</strong> <code>{escape(identifier_label)}</code>")
    if ledger_ref:
        details.append(f"<strong>Ledger:</strong> <code>{escape(ledger_ref)}</code>")

    return (
        "<div class=\"o_zetik_chatter_badge\">"
        "<span class=\"badge rounded-pill bg-warning text-dark\">Zetik: Auto-failover</span> "
        + " &middot; ".join(details)
        + "</div>"
    )


def render_failed_badge(
    pool_name: str,
    idempotency_key: str,
    error_message: str,
    station_url: str | None = None,
    next_step: str | None = None,
) -> str:
    """Render a red Chatter alert badge for a non-blocking print dispatch failure.

    Without `next_step`, the badge tells the operator to use Retry.
    """
    details = [
        f"<strong>Pool:</strong> {escape(pool_name)}",
        f"<strong>Error:</strong> {escape(error_message)}",
        f"<strong>Idempotency-Key:</strong> <code>{escape(idempotency_key)}</code>",
        escape(next_step)
        if next_step
        else "Use the <strong>Retry</strong> button on the failed Zetik Print Job to resend safely.",
    ]
    safe_station = _safe_http_url(station_url)
    if safe_station:
        escaped_url = escape(safe_station, quote=True)
        details.append(
            f"<a href=\"{escaped_url}\" target=\"_blank\" rel=\"noopener noreferrer\">"
            "Open local Zetik Station</a>"
        )

    return (
        "<div class=\"o_zetik_chatter_badge\">"
        "<span class=\"badge rounded-pill bg-danger text-white\">Zetik: Print Failed</span> "
        + " &middot; ".join(details)
        + "</div>"
    )


def render_not_started_badge(rule_name: str, reason: str) -> str:
    """Render a red Chatter badge for a print that stopped before there was a job, so there is no Retry."""
    return (
        "<div class=\"o_zetik_chatter_badge\">"
        "<span class=\"badge rounded-pill bg-danger text-white\">Zetik: Print Not Started</span> "
        f"<strong>Rule:</strong> {escape(rule_name)}"
        f" &middot; <strong>Error:</strong> {escape(reason)}"
        "</div>"
    )


def render_hardware_alert_badge(
    event_type: str,
    pool_name: str,
    message: str,
    *,
    printer_id: str | None = None,
    event_id: str | None = None,
) -> str:
    """Render an orange or red Chatter badge for an out-of-band Edge hardware webhook event."""
    is_danger = event_type == "printer_faulted"
    badge_class = "bg-danger text-white" if is_danger else "bg-warning text-dark"
    label = {
        "printer_faulted": "Printer Fault",
        "failover_triggered": "Auto-Failover",
        "wear_alert": "Printhead Wear Alert",
    }.get(event_type, f"Edge Alert ({event_type})")

    details = [
        f"<strong>Pool:</strong> {escape(pool_name)}",
        f"<strong>Details:</strong> {escape(message)}",
    ]
    if printer_id:
        details.append(f"<strong>Printer:</strong> <code>{escape(printer_id)}</code>")
    if event_id:
        details.append(f"<strong>Event:</strong> <code>{escape(event_id)}</code>")

    return (
        "<div class=\"o_zetik_chatter_badge\">"
        f"<span class=\"badge rounded-pill {badge_class}\">Zetik: {escape(label)}</span> "
        + " &middot; ".join(details)
        + "</div>"
    )


def render_reprint_badge(
    job_id: str,
    pool_name: str,
    idempotency_key: str,
    operator_name: str,
    reason_label: str,
    *,
    note: str | None = None,
    total_labels: int = 1,
    ledger_ref: str | None = None,
) -> str:
    """Render a supervisor-authorized Controlled Reprint badge in Chatter."""
    details = [
        f"<strong>Pool:</strong> {escape(pool_name)}",
        f"<strong>Supervisor:</strong> {escape(operator_name)}",
        f"<strong>Reason:</strong> {escape(reason_label)}",
        f"<strong>Labels:</strong> {int(total_labels)}",
        f"<strong>Idempotency-Key:</strong> <code>{escape(idempotency_key)}</code>",
        f"<strong>Job ID:</strong> <code>{escape(job_id)}</code>",
    ]
    if note:
        details.append(f"<strong>Note:</strong> {escape(note)}")
    if ledger_ref:
        details.append(f"<strong>Ledger:</strong> <code>{escape(ledger_ref)}</code>")

    return (
        "<div class=\"o_zetik_chatter_badge\">"
        "<span class=\"badge rounded-pill bg-info text-dark\">Zetik: Controlled Reprint</span> "
        + " &middot; ".join(details)
        + "</div>"
    )
