# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Deterministic `Idempotency-Key` builders for ERPNext-to-Zetik print dispatch."""

from __future__ import annotations

import re
from datetime import datetime
from urllib.parse import quote

MAX_CLICK_NUMBER = 2**53 - 1  # JavaScript's Number.MAX_SAFE_INTEGER

_WHITESPACE_RE = re.compile(r"\s+")
_CLICK_NUMBER_RE = re.compile(r"[0-9]{1,16}")


def _strip_required_text(value: str, field_name: str) -> str:
    if not isinstance(value, str):
        raise ValueError(f"{field_name} must be a string")
    cleaned = value.strip()
    if not cleaned:
        raise ValueError(f"{field_name} must not be empty")
    return cleaned


def _validate_strict_segment(value: str, field_name: str) -> str:
    cleaned = _strip_required_text(value, field_name)
    if ":" in cleaned or any(ch.isspace() for ch in cleaned):
        raise ValueError(f"{field_name} must not contain ':' or whitespace")
    return cleaned


def _docname_segments(docname: str) -> str:
    """Write a document name with printable ASCII characters only, so that zetik-edge can read the key.

    A name that is already safe stays as it is. Any other name becomes `encoded:{percent-encoded name}`.
    The extra segment keeps `A B` apart from a document really named `A%20B`.
    """
    cleaned = _strip_required_text(docname, "docname")
    if all("!" <= ch <= "~" and ch != ":" for ch in cleaned):
        return cleaned
    return f"encoded:{quote(cleaned, safe='')}"


def _normalize_doctype_segment(doctype: str) -> str:
    cleaned = _strip_required_text(doctype, "doctype")
    if ":" in cleaned:
        raise ValueError("doctype must not contain ':'")
    return _WHITESPACE_RE.sub("_", cleaned)


def _validate_positive_int(value: int, field_name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value <= 0:
        raise ValueError(f"{field_name} must be a positive integer")
    return value


def parse_click_number(value: int | str) -> int:
    """Read the number the form draws per click. Frappe hands request arguments over as text."""
    number = int(value) if isinstance(value, str) and _CLICK_NUMBER_RE.fullmatch(value) else value
    if isinstance(number, bool) or not isinstance(number, int) or not 0 < number <= MAX_CLICK_NUMBER:
        raise ValueError(f"click_number must be a whole number from 1 to {MAX_CLICK_NUMBER}")
    return number


def seq_from_save_date(modified: datetime | str | None) -> int:
    """Turn the `modified` date of a document into a number that no other save of it has.

    Frappe gives text during a save and a `datetime` after a reload. Both give the same number.
    """
    try:
        saved_at = datetime.fromisoformat(str(modified))
    except ValueError as err:
        raise ValueError(f"the document has no usable `modified` date: {modified!r}") from err
    return int(saved_at.strftime("%Y%m%d%H%M%S%f"))


def build_idempotency_key(
    site_name: str,
    doctype: str,
    docname: str,
    trigger: str,
    seq: int = 1,
) -> str:
    """Build a deterministic print Idempotency-Key: `erpnext:{site}:{doctype}:{docname}:{trigger}:v{seq}`.

    `_docname_segments` says how a name with a space, a colon or a non-ASCII character appears.
    """
    site = _validate_strict_segment(site_name, "site_name")
    dt = _normalize_doctype_segment(doctype)
    name = _docname_segments(docname)
    trig = _validate_strict_segment(trigger, "trigger")
    version = _validate_positive_int(seq, "seq")
    return f"erpnext:{site}:{dt}:{name}:{trig}:v{version}"


def build_reprint_idempotency_key(
    site_name: str,
    doctype: str,
    docname: str,
    seq: int,
) -> str:
    """Build the key of a Print Label click or a reprint: `erpnext:{site}:{doctype}:{docname}:reprint:{seq}`.

    `_docname_segments` says how a name with a space, a colon or a non-ASCII character appears.
    """
    site = _validate_strict_segment(site_name, "site_name")
    dt = _normalize_doctype_segment(doctype)
    name = _docname_segments(docname)
    reprint_seq = _validate_positive_int(seq, "seq")
    return f"erpnext:{site}:{dt}:{name}:reprint:{reprint_seq}"
