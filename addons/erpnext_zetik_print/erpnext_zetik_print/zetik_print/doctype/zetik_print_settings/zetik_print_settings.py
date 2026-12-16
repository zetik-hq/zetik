# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Controller for the `Zetik Print Settings` Single DocType."""

from __future__ import annotations

from frappe.model.document import Document

from erpnext_zetik_print.core.mapping import parse_doctype_rules_json


class ZetikPrintSettings(Document):
    """Validates DocType print rule JSON before persisting Zetik Print Settings."""

    def validate(self) -> None:
        raw_rules = self.get("doctype_rules_json")
        if raw_rules and str(raw_rules).strip():
            parse_doctype_rules_json(
                str(raw_rules),
                default_pool_id=str(self.get("default_pool_id") or ""),
                default_format=str(self.get("default_format") or "ZPL2"),
            )
