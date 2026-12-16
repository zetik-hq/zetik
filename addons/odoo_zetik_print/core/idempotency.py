# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Deterministic Idempotency-Key builders for Odoo-to-Zetik print dispatch."""

from __future__ import annotations


def _validate_segment(value: str, field_name: str) -> str:
    if not isinstance(value, str):
        raise ValueError(f"{field_name} must be a string")
    cleaned = value.strip()
    if not cleaned:
        raise ValueError(f"{field_name} must not be empty")
    if ":" in cleaned or any(ch.isspace() for ch in cleaned):
        raise ValueError(f"{field_name} must not contain ':' or whitespace")
    return cleaned


def _validate_positive_int(value: int, field_name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value <= 0:
        raise ValueError(f"{field_name} must be a positive integer")
    return value


def build_initial_idempotency_key(
    db_name: str,
    model: str,
    record_id: int,
    rule_id: int,
    seq: int = 1,
) -> str:
    """Build an initial print Idempotency-Key: `odoo:{db}:{model}:{id}:rule:{rule_id}:v{seq}`."""
    db = _validate_segment(db_name, "db_name")
    mdl = _validate_segment(model, "model")
    rec_id = _validate_positive_int(record_id, "record_id")
    r_id = _validate_positive_int(rule_id, "rule_id")
    version = _validate_positive_int(seq, "seq")
    return f"odoo:{db}:{mdl}:{rec_id}:rule:{r_id}:v{version}"


def build_reprint_idempotency_key(
    db_name: str,
    model: str,
    record_id: int,
    seq: int,
) -> str:
    """Build a controlled reprint Idempotency-Key: `odoo:{db}:{model}:{id}:reprint:{seq}`."""
    db = _validate_segment(db_name, "db_name")
    mdl = _validate_segment(model, "model")
    rec_id = _validate_positive_int(record_id, "record_id")
    reprint_seq = _validate_positive_int(seq, "seq")
    return f"odoo:{db}:{mdl}:{rec_id}:reprint:{reprint_seq}"
