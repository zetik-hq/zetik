# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Lightweight offline `frappe` stub for running ERPNext addon tests without Bench/MariaDB/Redis."""

from __future__ import annotations

import sys
import types
from typing import Any


class FrappeValidationError(Exception):
    """Raised by `frappe.throw` in offline tests."""

    def __init__(self, message: str, title: str | None = None) -> None:
        super().__init__(message)
        self.title = title


class FrappePermissionError(Exception):
    """Raised by `frappe.has_permission(..., throw=True)` when access is denied."""


class StubDocument:
    """Minimal Frappe Document / Single DocType double supporting Password fields."""

    def __init__(self, doctype: str, name: str, data: dict[str, Any] | None = None) -> None:
        self.doctype = doctype
        self.name = name
        self._data: dict[str, Any] = {"name": name}
        self._passwords: dict[str, str] = {}
        self.saved_count = 0
        if data:
            for key, val in data.items():
                setattr(self, key, val)

    def __setattr__(self, key: str, value: Any) -> None:
        super().__setattr__(key, value)
        if not key.startswith("_") and key not in ("doctype", "saved_count"):
            if hasattr(self, "_data"):
                self._data[key] = value
            if key in ("api_key", "webhook_secret", "pairing_key") and hasattr(self, "_passwords"):
                self._passwords[key] = "" if value is None else str(value)

    def get(self, key: str, default: Any = None) -> Any:
        return self._data.get(key, default)

    def get_password(self, fieldname: str, raise_exception: bool = True) -> str | None:
        val = self._passwords.get(fieldname)
        if val:
            return val
        if raise_exception:
            raise FrappeValidationError(f"Password not found for {fieldname}")
        return None

    def save(self, ignore_permissions: bool = False) -> StubDocument:
        self.saved_count += 1
        return self

    def check_permission(self, ptype: str = "read") -> None:
        import frappe

        frappe.has_permission(self.doctype, ptype=ptype, doc=self, throw=True)


def install_frappe_stub(
    *, site: str = "erp.plant1.local", user: str = "operator@plant1.local"
) -> types.ModuleType:
    """Install a fresh lightweight `frappe` module tree into `sys.modules`."""
    frappe_mod = types.ModuleType("frappe")
    frappe_mod.ValidationError = FrappeValidationError  # type: ignore[attr-defined]
    frappe_mod.PermissionError = FrappePermissionError  # type: ignore[attr-defined]
    frappe_mod.local = types.SimpleNamespace(site=site)  # type: ignore[attr-defined]
    frappe_mod.session = types.SimpleNamespace(user=user)  # type: ignore[attr-defined]
    frappe_mod._singles = {}  # type: ignore[attr-defined]
    frappe_mod._docs = {}  # type: ignore[attr-defined]
    frappe_mod._messages = []  # type: ignore[attr-defined]
    frappe_mod._errors = []  # type: ignore[attr-defined]
    frappe_mod._denied_permissions = set()  # type: ignore[attr-defined]

    def whitelist(*args: Any, **kwargs: Any):
        def decorator(fn):
            fn._is_whitelisted = True
            return fn

        if args and callable(args[0]) and not kwargs:
            return decorator(args[0])
        return decorator

    def get_single(doctype: str) -> StubDocument:
        if doctype not in frappe_mod._singles:
            frappe_mod._singles[doctype] = StubDocument(doctype, doctype)
        return frappe_mod._singles[doctype]

    def get_doc(doctype: str, name: str) -> StubDocument:
        key = (doctype, name)
        if key not in frappe_mod._docs:
            raise FrappeValidationError(f"Document {doctype} {name} not found")
        return frappe_mod._docs[key]

    def throw(msg: str, title: str | None = None, **_kwargs: Any) -> None:
        raise FrappeValidationError(msg, title=title)

    def msgprint(msg: str, title: str | None = None, indicator: str | None = None, **_kwargs: Any) -> None:
        frappe_mod._messages.append({"msg": msg, "title": title, "indicator": indicator})

    def log_error(title: str = "", message: str = "") -> None:
        frappe_mod._errors.append({"title": title, "message": message})

    def has_permission(
        doctype: str,
        ptype: str = "read",
        doc: Any = None,
        *,
        throw: bool = False,
    ) -> bool:
        docname = getattr(doc, "name", None) if doc is not None else None
        denied = (doctype, ptype) in frappe_mod._denied_permissions or (
            doctype,
            ptype,
            docname,
        ) in frappe_mod._denied_permissions
        if denied:
            if throw:
                raise FrappePermissionError(
                    f"User {frappe_mod.session.user} lacks `{ptype}` permission on {doctype}"
                )
            return False
        return True

    def _(text: str) -> str:
        return text

    frappe_mod.whitelist = whitelist  # type: ignore[attr-defined]
    frappe_mod.get_single = get_single  # type: ignore[attr-defined]
    frappe_mod.get_doc = get_doc  # type: ignore[attr-defined]
    frappe_mod.has_permission = has_permission  # type: ignore[attr-defined]
    frappe_mod.throw = throw  # type: ignore[attr-defined]
    frappe_mod.msgprint = msgprint  # type: ignore[attr-defined]
    frappe_mod.log_error = log_error  # type: ignore[attr-defined]
    frappe_mod._ = _  # type: ignore[attr-defined]

    model_mod = types.ModuleType("frappe.model")
    document_mod = types.ModuleType("frappe.model.document")
    document_mod.Document = StubDocument  # type: ignore[attr-defined]
    model_mod.document = document_mod  # type: ignore[attr-defined]
    frappe_mod.model = model_mod  # type: ignore[attr-defined]

    sys.modules["frappe"] = frappe_mod
    sys.modules["frappe.model"] = model_mod
    sys.modules["frappe.model.document"] = document_mod
    return frappe_mod


def uninstall_frappe_stub() -> None:
    """Remove the stubbed `frappe` modules from `sys.modules`."""
    for name in ("frappe.model.document", "frappe.model", "frappe"):
        sys.modules.pop(name, None)
