# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Deterministic 4-level contextual Printer Pool routing cascade."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Generic, TypeVar

T = TypeVar("T")


class RoutingError(ValueError):
    """Raised when no Printer Pool can be resolved across all 4 cascade levels."""


@dataclass(frozen=True)
class RoutingDecision(Generic[T]):
    """Resolved Printer Pool and the winning cascade level."""

    pool: T
    level: str
    reason: str


def resolve_printer_pool(
    operator_pool: T | None = None,
    operation_pool: T | None = None,
    location_pool: T | None = None,
    warehouse_pool: T | None = None,
    rule_default_pool: T | None = None,
) -> RoutingDecision[T]:
    """Resolve the target Printer Pool in strict 4-level priority order.

    1. Operator preference (`res.users.zetik_default_pool_id`)
    2. Operation/workcenter (`stock.picking.type` / `mrp.workcenter`) or Location (`stock.location`)
    3. Warehouse default (`stock.warehouse.zetik_default_pool_id`)
    4. Mapping Rule default (`zetik.print.rule.default_pool_id`)
    """
    candidates = (
        (operator_pool, "operator", "Resolved from operator preference"),
        (operation_pool, "operation", "Resolved from operation / workcenter default"),
        (location_pool, "location", "Resolved from stock location default"),
        (warehouse_pool, "warehouse", "Resolved from warehouse default"),
        (rule_default_pool, "rule_default", "Resolved from mapping rule default"),
    )
    for candidate, level, reason in candidates:
        if candidate:
            return RoutingDecision(pool=candidate, level=level, reason=reason)
    raise RoutingError(
        "No Printer Pool configured across operator, operation/location, warehouse, or rule default"
    )
