# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Pure-Python carrier filtering, and label + A4 delivery slip output of the manual print button."""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any, Callable, Collection


@dataclass
class DualOutputResult:
    """Outcome of one rule: its Zetik label jobs, and the Odoo A4 report action if it has one."""

    thermal_triggered: bool = False
    thermal_result: Any = None
    a4_triggered: bool = False
    a4_action: dict[str, Any] | None = None
    errors: list[str] = field(default_factory=list)


def rule_matches_carrier(
    *,
    rule_carrier_ids: Collection[int],
    picking_carrier_id: int | None,
) -> bool:
    """Return True when a rule's carrier filter accepts `picking_carrier_id` (empty filter matches all)."""
    if not rule_carrier_ids:
        return True
    if not picking_carrier_id:
        return False
    return int(picking_carrier_id) in {int(cid) for cid in rule_carrier_ids}


def orchestrate_dual_output(
    *,
    dispatch_thermal_fn: Callable[[], Any] | None,
    trigger_a4_report_fn: Callable[[], dict[str, Any] | None] | None,
) -> DualOutputResult:
    """Execute thermal dispatch and A4 QWeb report trigger independently without cross-blocking."""
    result = DualOutputResult()

    if dispatch_thermal_fn is not None:
        try:
            result.thermal_result = dispatch_thermal_fn()
            result.thermal_triggered = True
        except Exception as err:  # noqa: BLE001
            result.errors.append(f"Thermal dispatch failed: {err}")

    if trigger_a4_report_fn is not None:
        try:
            action = trigger_a4_report_fn()
            result.a4_action = action
            result.a4_triggered = action is not None
        except Exception as err:  # noqa: BLE001
            result.errors.append(f"A4 delivery slip trigger failed: {err}")

    return result
