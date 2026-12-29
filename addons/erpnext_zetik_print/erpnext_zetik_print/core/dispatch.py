# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Pure-Python print dispatch orchestrator connecting DocType mapping, idempotency, and HTTP client."""

from __future__ import annotations

from typing import Any

from .client import ZetikEdgeClient
from .errors import ZetikApiError, ZetikError, ZetikLostAnswerError, ZetikUnconfirmedPrintError
from .idempotency import build_idempotency_key, build_reprint_idempotency_key
from .mapping import DocTypePrintRule, extract_document_payloads


def _extract_docname(doc: Any) -> str:
    if isinstance(doc, dict):
        name = doc.get("name")
    else:
        get_fn = getattr(doc, "get", None)
        name = get_fn("name") if callable(get_fn) else getattr(doc, "name", None)
    if not isinstance(name, str) or not name.strip():
        raise ZetikError("ERPNext document is missing a non-empty `name` identifier")
    return name.strip()


def _job_outcome(status: str, deduplicated: bool, job_id: Any) -> str:
    """Say what a print job means for the user, or raise if it will never print.

    `zetik-edge` replays a known job whatever its status, so `deduplicated` alone does not mean printed.
    """
    if status in ("FAILED", "CANCELLED"):
        raise ZetikUnconfirmedPrintError(f"Zetik Edge reports print job {job_id} as {status}.")
    if status != "COMPLETED":
        return "not_printed_yet"
    return "already_printed" if deduplicated else "printed"


def dispatch_document_print(
    client: ZetikEdgeClient,
    *,
    site_name: str,
    doctype: str,
    doc: Any,
    rule: DocTypePrintRule,
    trigger: str = "manual",
    seq: int = 1,
    is_reprint: bool = False,
    reprint_reason: str | None = None,
    reprint_operator: str | None = None,
) -> dict[str, Any]:
    """Extract variables, derive a deterministic `Idempotency-Key`, and dispatch to `zetik-edge`."""
    if not rule.pool_id or not rule.pool_id.strip():
        raise ZetikError(f"No Zetik printer pool_id configured for DocType `{doctype}`")

    docname = _extract_docname(doc)
    payloads = extract_document_payloads(doctype, doc, rule=rule)
    if not payloads:
        return {
            "status": "SKIPPED",
            "outcome": "skipped",
            "job_id": None,
            "idempotency_key": None,
            "deduplicated": False,
            "total_labels": 0,
            "doctype": doctype,
            "docname": docname,
        }

    if is_reprint:
        idempotency_key = build_reprint_idempotency_key(site_name, doctype, docname, seq=seq)
    else:
        idempotency_key = build_idempotency_key(site_name, doctype, docname, trigger, seq=seq)

    try:
        if len(payloads) == 1:
            response = client.print_single(
                pool_id=rule.pool_id.strip(),
                idempotency_key=idempotency_key,
                variables=payloads[0],
                template_commit_id=rule.template_commit_id,
                format=rule.format,
                quantity=1,
                reprint_reason=reprint_reason,
                reprint_operator=reprint_operator,
            )
        else:
            response = client.print_batch(
                pool_id=rule.pool_id.strip(),
                idempotency_key=idempotency_key,
                items=[{"variables": item} for item in payloads],
                template_commit_id=rule.template_commit_id,
                format=rule.format,
                reprint_reason=reprint_reason,
                reprint_operator=reprint_operator,
            )
    except ZetikLostAnswerError as err:
        raise ZetikUnconfirmedPrintError(str(err)) from err
    except ZetikApiError as err:
        if err.status_code >= 500:
            raise ZetikUnconfirmedPrintError(err.message) from err
        raise

    if not isinstance(response, dict) or not response.get("status"):
        raise ZetikUnconfirmedPrintError("Zetik Edge answered without a print job status.")

    status = str(response["status"])
    deduplicated = bool(response.get("deduplicated", False))
    return {
        "status": status,
        "outcome": _job_outcome(status, deduplicated, response.get("job_id")),
        "job_id": response.get("job_id"),
        "idempotency_key": idempotency_key,
        "deduplicated": deduplicated,
        "total_labels": int(response.get("total_labels", len(payloads))),
        "doctype": doctype,
        "docname": docname,
    }
