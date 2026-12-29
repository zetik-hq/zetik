# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""What an answer of Zetik Edge to a print request means for the print job in Odoo.

Zetik Edge answers a known `Idempotency-Key` with the job that it already has, whatever became of it:
the HTTP status is 200 even if that job failed. Only its `status` tells whether labels came out.
"""

from __future__ import annotations

import json
from typing import Any, Mapping

_NEXT_STEPS = {
    "FAILED": (
        "This job failed in Zetik Edge, and Retry can't print it. "
        "Check whether a label came out, then print again from the document."
    ),
    "PAUSED": "This job is paused. Resume or cancel it in Zetik Edge.",
    "DISPATCHING": "Zetik Edge is still working on this job. Wait, then click Retry.",
}


def _edge_status(response: Mapping[str, Any]) -> str:
    return str(response.get("status") or "").upper()


def is_printed(response: Mapping[str, Any]) -> bool:
    """Whether Zetik Edge says that the labels of this job came out, now or in an earlier request."""
    return _edge_status(response) == "COMPLETED"


def print_job_values(response: Mapping[str, Any], item_count: int) -> dict[str, Any]:
    """The values of the Odoo print job of `item_count` labels that got this answer."""
    printed = is_printed(response)
    status = _edge_status(response)
    failovers = response.get("failovers") or []
    total_labels = response.get("total_labels")
    if total_labels is None:
        total_labels = item_count if printed else 0

    values = {
        "remote_job_id": str(response.get("job_id") or ""),
        "status": "failed",
        "total_labels": int(total_labels),
        "printed_by_printer_json": json.dumps(response.get("printed_by_printer") or {}, sort_keys=True),
        "has_failover": bool(failovers),
        "failover_summary": json.dumps(failovers, sort_keys=True) if failovers else False,
        "ledger_ref": str(response.get("ledger_ref") or response.get("ledger_hash") or "") or False,
        "error_message": "Zetik Edge did not report this job as printed.",
        "next_step": _NEXT_STEPS.get(status, f"Its status in Zetik Edge is {status or 'unknown'}. Check it there."),
        "lan_fallback_eligible": False,
    }
    if printed:
        values.update(
            status="deduplicated" if response.get("deduplicated") else "completed",
            error_message=False,
            next_step=False,
        )
    return values


def failure_text(error_message: str | None, next_step: str | None) -> str:
    """The error of a failed job, and what the operator has to do when Retry is not the answer."""
    error = (error_message or "").strip()
    if not next_step:
        return error
    if error and error[-1] not in ".!?":
        error += "."
    return f"{error} {next_step}".strip()
