# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Pool status derived from the `live_printers` snapshots of `GET /api/v1/pools`."""

from __future__ import annotations

from typing import Any

# `PrinterHealth` states and alerting `WearAlertLevel` values in the `zetik-spool` crate.
STATE_ONLINE = "online"
STATE_FAULTED = "faulted"
WEAR_ALERT_LEVELS = ("AMBER", "RED")


def derive_pool_health(live_printers: list[dict[str, Any]]) -> str:
    """Return the `zetik.printer.pool` `health_status` for the pool's live printers.

    A pool with no live printer, or with a state this addon does not know, is
    `unknown`: reporting it `offline` would send an operator to a working printer.
    """
    states = {_printer_state(printer) for printer in live_printers}
    if not states or not states <= {STATE_ONLINE, STATE_FAULTED}:
        return "unknown"
    if states == {STATE_ONLINE}:
        return "ready"
    if states == {STATE_FAULTED}:
        return "offline"
    return "degraded"


def has_wear_alert(live_printers: list[dict[str, Any]]) -> bool:
    """Return whether at least one live printer reached a printhead wear threshold."""
    return any(printer.get("wear_level") in WEAR_ALERT_LEVELS for printer in live_printers)


def _printer_state(printer: dict[str, Any]) -> str | None:
    health = printer.get("health")
    state = health.get("state") if isinstance(health, dict) else None
    return state if isinstance(state, str) else None
