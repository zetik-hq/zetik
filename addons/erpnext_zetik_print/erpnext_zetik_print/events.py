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
from erpnext_zetik_print.core.idempotency import seq_from_save_date
from erpnext_zetik_print.core.mapping import DocTypePrintRule, extract_document_payloads


def _label_data_changed(previous: Any | None, saved: Any, doctype: str, rule: DocTypePrintRule) -> bool:
    """Compare what the field mappings give before and after a save. No previous version is a change."""
    if previous is None:
        return True
    try:
        previous_payloads = extract_document_payloads(doctype, previous, rule=rule)
    except Exception:  # Whatever is wrong with the old version, it must not stop the new label.
        return True
    return previous_payloads != extract_document_payloads(doctype, saved, rule=rule)


def _handle_doc_event(
    doc: Any, method: str, doctype: str, *, on_every_save: bool = False
) -> dict[str, Any] | None:
    """Print the labels of a document. `on_every_save` is for an event that comes back at each save."""
    settings = frappe.get_single(SETTINGS_DOCTYPE)
    if not bool(settings.get("auto_print_enabled", 0)):
        return None

    rule = resolve_rule_for_doctype(settings, doctype)
    if not rule.enabled or not rule.pool_id:
        return None

    seq = 1
    try:
        if on_every_save:
            # During a creation, another handler can make Frappe load a "previous" version with `db_set`.
            previous = None if doc.flags.in_insert else doc.get_doc_before_save()
            # Read the new version back too: a form sends `12` where the database gives `12.0`.
            doc = frappe.get_doc(doctype, doc.name)
            if not _label_data_changed(previous, doc, doctype, rule):
                return None
            seq = seq_from_save_date(doc.get("modified"))
        client = build_client_from_settings(settings)
        result = dispatch_document_print(
            client,
            site_name=_current_site(),
            doctype=doctype,
            doc=doc,
            rule=rule,
            trigger=method or "doc_event",
            seq=seq,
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

    if result["outcome"] == "not_printed_yet":
        frappe.msgprint(
            f"Label job {result['job_id']} is not printed yet (status: {result['status']}).",
            title="Label Not Printed Yet",
            indicator="orange",
        )
    return result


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
    """Trigger automatic label printing when an Item is created or a save changes its label data."""
    return _handle_doc_event(doc, method, "Item", on_every_save=True)
