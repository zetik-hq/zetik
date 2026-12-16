# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Deterministic `Idempotency-Key` builders for ERPNext-to-Zetik print dispatch."""

from __future__ import annotations

import re

_WHITESPACE_RE = re.compile(r"\s+")


def _validate_strict_segment(value: str, field_name: str) -> str:
    if not isinstance(value, str):
        raise ValueError(f"{field_name} must be a string")
    cleaned = value.strip()
    if not cleaned:
        raise ValueError(f"{field_name} must not be empty")
    if ":" in cleaned or any(ch.isspace() for ch in cleaned):
        raise ValueError(f"{field_name} must not contain ':' or whitespace")
    return cleaned


def _normalize_doctype_segment(doctype: str) -> str:
    if not isinstance(doctype, str):
        raise ValueError("doctype must be a string")
    cleaned = doctype.strip()
    if not cleaned:
        raise ValueError("doctype must not be empty")
    if ":" in cleaned:
        raise ValueError("doctype must not contain ':'")
    return _WHITESPACE_RE.sub("_", cleaned)


def _validate_positive_int(value: int, field_name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value <= 0:
        raise ValueError(f"{field_name} must be a positive integer")
    return value


def build_idempotency_key(
    site_name: str,
    doctype: str,
    docname: str,
    trigger: str,
    seq: int = 1,
) -> str:
    """Build a deterministic print Idempotency-Key: `erpnext:{site}:{doctype}:{docname}:{trigger}:v{seq}`."""
    site = _validate_strict_segment(site_name, "site_name")
    dt = _normalize_doctype_segment(doctype)
    name = _validate_strict_segment(docname, "docname")
    trig = _validate_strict_segment(trigger, "trigger")
    version = _validate_positive_int(seq, "seq")
    return f"erpnext:{site}:{dt}:{name}:{trig}:v{version}"


def build_reprint_idempotency_key(
    site_name: str,
    doctype: str,
    docname: str,
    seq: int,
) -> str:
    """Build a controlled reprint Idempotency-Key: `erpnext:{site}:{doctype}:{docname}:reprint:{seq}`."""
    site = _validate_strict_segment(site_name, "site_name")
    dt = _normalize_doctype_segment(doctype)
    name = _validate_strict_segment(docname, "docname")
    reprint_seq = _validate_positive_int(seq, "seq")
    return f"erpnext:{site}:{dt}:{name}:reprint:{reprint_seq}"
