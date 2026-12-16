# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Frappe `doc_events` handlers for automatic label printing on ERPNext logistics & manufacturing events."""

from __future__ import annotations

from typing import Any

import frappe

from erpnext_zetik_print.api import (
    SETTINGS_DOCTYPE,
    _current_site,
    build_client_from_settings,
    resolve_rule_for_doctype,
)
from erpnext_zetik_print.core.dispatch import dispatch_document_print
from erpnext_zetik_print.core.errors import ZetikError, format_error_surface


def _handle_doc_event(doc: Any, method: str, doctype: str) -> dict[str, Any] | None:
    settings = frappe.get_single(SETTINGS_DOCTYPE)
    if not bool(settings.get("auto_print_enabled", 0)):
        return None

    rule = resolve_rule_for_doctype(settings, doctype)
    if not rule.enabled or not rule.pool_id:
        return None

    try:
        client = build_client_from_settings(settings)
        return dispatch_document_print(
            client,
            site_name=_current_site(),
            doctype=doctype,
            doc=doc,
            rule=rule,
            trigger=method or "doc_event",
            seq=1,
        )
    except (ZetikError, ValueError) as err:
        surface = format_error_surface(err)
        frappe.log_error(
            title=f"Zetik Print ({doctype} {getattr(doc, 'name', '')}): {surface['title']}",
            message=f"{surface['message']}\n{surface['hint']}",
        )
        frappe.msgprint(
            f"{surface['message']} — {surface['hint']}",
            title=surface["title"],
            indicator="red",
        )
        return None


def on_delivery_note_submit(doc: Any, method: str = "on_submit") -> dict[str, Any] | None:
    """Trigger automatic label printing when a Delivery Note is submitted."""
    return _handle_doc_event(doc, method, "Delivery Note")


def on_stock_entry_submit(doc: Any, method: str = "on_submit") -> dict[str, Any] | None:
    """Trigger automatic label printing when a Stock Entry is submitted."""
    return _handle_doc_event(doc, method, "Stock Entry")


def on_purchase_receipt_submit(doc: Any, method: str = "on_submit") -> dict[str, Any] | None:
    """Trigger automatic label printing when a Purchase Receipt is submitted."""
    return _handle_doc_event(doc, method, "Purchase Receipt")


def on_work_order_submit(doc: Any, method: str = "on_submit") -> dict[str, Any] | None:
    """Trigger automatic label printing when a Work Order is submitted."""
    return _handle_doc_event(doc, method, "Work Order")


def on_batch_insert(doc: Any, method: str = "after_insert") -> dict[str, Any] | None:
    """Trigger automatic label printing when a Batch is created."""
    return _handle_doc_event(doc, method, "Batch")


def on_serial_no_insert(doc: Any, method: str = "after_insert") -> dict[str, Any] | None:
    """Trigger automatic label printing when a Serial No is created."""
    return _handle_doc_event(doc, method, "Serial No")


def on_item_update(doc: Any, method: str = "on_update") -> dict[str, Any] | None:
    """Trigger automatic label printing when an Item is updated."""
    return _handle_doc_event(doc, method, "Item")
