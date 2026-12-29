# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Whitelisted Frappe RPC endpoints for Zetik Edge pairing, connection tests, and manual printing."""

from __future__ import annotations

from typing import Any

import frappe
from frappe import _

from erpnext_zetik_print.core.client import ZetikEdgeClient
from erpnext_zetik_print.core.dispatch import dispatch_document_print
from erpnext_zetik_print.core.errors import ZetikError, format_error_surface
from erpnext_zetik_print.core.idempotency import parse_click_number
from erpnext_zetik_print.core.mapping import DocTypePrintRule, parse_doctype_rules_json
from erpnext_zetik_print.core.pairing import PairingKeyError

SETTINGS_DOCTYPE = "Zetik Print Settings"


def _current_site() -> str:
    local = getattr(frappe, "local", None)
    site = getattr(local, "site", None) if local is not None else None
    return str(site or "erpnext").strip() or "erpnext"


def _current_user() -> str:
    session = getattr(frappe, "session", None)
    user = getattr(session, "user", None) if session is not None else None
    return str(user or "Administrator").strip() or "Administrator"


def _throw_formatted(error: Exception) -> None:
    surface = format_error_surface(error)
    frappe.throw(
        f"{surface['message']} — {surface['hint']}",
        title=surface["title"],
    )


def build_client_from_settings(settings: Any) -> ZetikEdgeClient:
    """Build a `ZetikEdgeClient` from a `Zetik Print Settings` Single DocType record."""
    edge_url = settings.get("edge_url") or ""
    relay_url = settings.get("relay_url") or None
    connection_mode = settings.get("connection_mode") or "lan"
    node_id = settings.get("node_id") or None
    verify_tls = bool(settings.get("verify_tls", 1))
    api_key = settings.get_password("api_key", raise_exception=False) or ""
    if not api_key:
        raise ZetikError("Zetik Connector API Key is not configured; pair with Zetik Edge first.")
    return ZetikEdgeClient(
        base_url=edge_url,
        api_key=api_key,
        connection_mode=connection_mode,
        node_id=node_id,
        relay_url=relay_url,
        verify_tls=verify_tls,
    )


def resolve_rule_for_doctype(
    settings: Any,
    doctype: str,
    *,
    pool_id_override: str | None = None,
    template_commit_id_override: str | None = None,
) -> DocTypePrintRule:
    """Resolve the effective `DocTypePrintRule` from `Zetik Print Settings` and optional overrides."""
    default_pool = (settings.get("default_pool_id") or "").strip()
    default_format = (settings.get("default_format") or "ZPL2").strip() or "ZPL2"
    configured = parse_doctype_rules_json(
        settings.get("doctype_rules_json"),
        default_pool_id=default_pool,
        default_format=default_format,
    )
    base_rule = configured.get(doctype)
    if base_rule is None:
        return DocTypePrintRule(
            doctype=doctype,
            pool_id=(pool_id_override or default_pool).strip(),
            template_commit_id=template_commit_id_override or None,
            format=default_format,
        )
    return DocTypePrintRule(
        doctype=doctype,
        pool_id=(pool_id_override or base_rule.pool_id or default_pool).strip(),
        template_commit_id=template_commit_id_override or base_rule.template_commit_id,
        granularity=base_rule.granularity,
        line_field=base_rule.line_field,
        qty_field=base_rule.qty_field,
        format=base_rule.format or default_format,
        mappings=base_rule.mappings,
        enabled=base_rule.enabled,
    )


@frappe.whitelist()
def pair_with_edge(pairing_key: str | None = None) -> dict[str, Any]:
    """Exchange a single-use `ztk_pair_...` key via `POST /api/v1/auth/pair` and save credentials."""
    frappe.has_permission(SETTINGS_DOCTYPE, "write", throw=True)
    settings = frappe.get_single(SETTINGS_DOCTYPE)
    raw_key = (
        pairing_key
        if pairing_key is not None
        else (settings.get_password("pairing_key", raise_exception=False) or "")
    )
    if not raw_key or not raw_key.strip():
        frappe.throw(
            _("Provide a one-time ztk_pair_... pairing key before pairing."),
            title=_("Missing Pairing Key"),
        )

    try:
        result = ZetikEdgeClient.pair(
            raw_key.strip(),
            connector_name=f"erpnext-{_current_site()}",
            verify_tls=bool(settings.get("verify_tls", 1)),
        )
    except (PairingKeyError, ZetikError) as err:
        _throw_formatted(err)

    settings.connection_mode = result.connection_mode
    settings.node_id = result.node_id
    settings.edge_url = result.edge_url
    settings.relay_url = result.relay_url or ""
    settings.api_key = result.api_key
    settings.api_key_id = result.api_key_id
    settings.webhook_secret = result.webhook_secret
    settings.pairing_key = ""
    settings.save()

    return {
        "node_id": result.node_id,
        "edge_url": result.edge_url,
        "relay_url": result.relay_url,
        "connection_mode": result.connection_mode,
        "api_key_id": result.api_key_id,
        "scope": result.scope,
    }


@frappe.whitelist()
def test_connection() -> dict[str, Any]:
    """Verify live connectivity and connector authentication against `zetik-edge`."""
    frappe.has_permission(SETTINGS_DOCTYPE, "read", throw=True)
    settings = frappe.get_single(SETTINGS_DOCTYPE)
    try:
        client = build_client_from_settings(settings)
        health = client.healthz()
        pools = client.list_pools()
    except ZetikError as err:
        _throw_formatted(err)

    return {
        "ok": True,
        "node_id": settings.get("node_id") or "",
        "connection_mode": settings.get("connection_mode") or "lan",
        "health_status": health.get("status", "ok") if isinstance(health, dict) else "ok",
        "pool_count": len(pools) if isinstance(pools, list) else 0,
    }


@frappe.whitelist()
def list_pools() -> list[dict[str, Any]]:
    """Fetch printer pools from the paired `zetik-edge` node."""
    frappe.has_permission(SETTINGS_DOCTYPE, "read", throw=True)
    settings = frappe.get_single(SETTINGS_DOCTYPE)
    try:
        return build_client_from_settings(settings).list_pools()
    except ZetikError as err:
        _throw_formatted(err)
        return []


@frappe.whitelist()
def list_templates() -> list[dict[str, Any]]:
    """Fetch label templates from the paired `zetik-edge` node."""
    frappe.has_permission(SETTINGS_DOCTYPE, "read", throw=True)
    settings = frappe.get_single(SETTINGS_DOCTYPE)
    try:
        return build_client_from_settings(settings).list_templates()
    except ZetikError as err:
        _throw_formatted(err)
        return []


@frappe.whitelist()
def print_document(
    doctype: str,
    docname: str,
    *,
    pool_id: str | None = None,
    template_commit_id: str | None = None,
    reprint_reason: str | None = None,
    seq: int = 1,
    click_number: int | str | None = None,
) -> dict[str, Any]:
    """Manually print labels for an ERPNext document via `zetik-edge`.

    The form button sends a new `click_number` per click. It takes the place of `seq` in a reprint
    key, so each click prints again and the same request received twice prints once. Without it,
    `seq` and `reprint_reason` build the key.
    """
    doc = frappe.get_doc(doctype, docname)
    frappe.has_permission(doctype, "read", doc=doc, throw=True)
    settings = frappe.get_single(SETTINGS_DOCTYPE)
    try:
        is_click = click_number is not None
        is_reprint = is_click or bool(reprint_reason)
        client = build_client_from_settings(settings)
        rule = resolve_rule_for_doctype(
            settings,
            doctype,
            pool_id_override=pool_id,
            template_commit_id_override=template_commit_id,
        )
        return dispatch_document_print(
            client,
            site_name=_current_site(),
            doctype=doctype,
            doc=doc,
            rule=rule,
            trigger="manual",
            seq=parse_click_number(click_number) if is_click else int(seq),
            is_reprint=is_reprint,
            reprint_reason=reprint_reason,
            reprint_operator=_current_user() if is_reprint else None,
        )
    except (ZetikError, ValueError) as err:
        _throw_formatted(err)
        return {}
