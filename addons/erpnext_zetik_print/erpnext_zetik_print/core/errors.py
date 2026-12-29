# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Typed error hierarchy and explicit operator error surface formatting for Zetik Edge."""

from __future__ import annotations

from typing import Any


class ZetikError(Exception):
    """Base error raised by the ERPNext Zetik Print core package."""


class ZetikTransportError(ZetikError):
    """Raised when `zetik-edge` or `zetik-relay` cannot be reached or times out."""


class ZetikLostAnswerError(ZetikTransportError):
    """Raised when the request left but no readable answer came back."""


class ZetikAuthError(ZetikError):
    """Raised on HTTP 401/403 authentication or authorization failures."""


class ZetikApiError(ZetikError):
    """Raised on non-2xx API responses from `zetik-edge`."""

    def __init__(
        self,
        status_code: int,
        message: str,
        *,
        error_code: str = "api_error",
        details: dict[str, Any] | None = None,
    ) -> None:
        super().__init__(f"HTTP {status_code} ({error_code}): {message}")
        self.status_code = status_code
        self.error_code = error_code
        self.message = message
        self.details = details or {}


class ZetikVariableContractError(ZetikApiError):
    """Raised when `zetik-edge` rejects a print request due to missing or invalid template variables."""


class ZetikTemplateLifecycleError(ZetikApiError):
    """Raised when `zetik-edge` rejects a template commit that is not in `APPROVED_PROD` state."""


class ZetikUnconfirmedPrintError(ZetikError):
    """Raised when `zetik-edge` did not confirm a print: a label may have come out."""


_VARIABLE_MARKERS = (
    "required template variable",
    "missing_variable",
    "missing required variable",
    "variable contract",
    "missing_mapped_field",
    "unknown variable",
    "invalid variable",
)

_LIFECYCLE_MARKERS = (
    "approved_prod",
    "lifecycle_state",
    "not approved",
    "qa_review",
    "retired",
    "draft commit",
)


def classify_api_error(status_code: int, payload: Any, fallback_reason: str = "") -> ZetikError:
    """Classify a non-2xx `zetik-edge` HTTP response into a specific typed error."""
    if isinstance(payload, dict):
        error_code = str(payload.get("error") or f"http_{status_code}")
        message = str(
            payload.get("message") or payload.get("error") or fallback_reason or f"HTTP {status_code}"
        )
        details = payload
    else:
        error_code = f"http_{status_code}"
        message = str(payload or fallback_reason or f"HTTP {status_code}")
        details = {}

    combined = f"{error_code} {message}".lower()

    if any(marker in combined for marker in _LIFECYCLE_MARKERS):
        return ZetikTemplateLifecycleError(
            status_code,
            message,
            error_code=error_code,
            details=details,
        )

    if any(marker in combined for marker in _VARIABLE_MARKERS):
        return ZetikVariableContractError(
            status_code,
            message,
            error_code=error_code,
            details=details,
        )

    if status_code in (401, 403):
        return ZetikAuthError(message)

    return ZetikApiError(status_code, message, error_code=error_code, details=details)


def format_error_surface(error: Exception) -> dict[str, str]:
    """Format any Zetik error into a structured operator-facing diagnostic dictionary."""
    if isinstance(error, ZetikTemplateLifecycleError):
        return {
            "category": "template_lifecycle",
            "code": error.error_code,
            "title": "Template Not Approved for Production",
            "message": error.message,
            "hint": "Promote the label template commit to APPROVED_PROD in Zetik Studio/Edge before printing.",
        }
    if isinstance(error, ZetikVariableContractError):
        return {
            "category": "variable_contract",
            "code": error.error_code,
            "title": "Label Variable Contract Mismatch",
            "message": error.message,
            "hint": "Verify the DocType field mapping in Zetik Print Settings so all required template variables are populated.",
        }
    if isinstance(error, ZetikAuthError):
        return {
            "category": "authentication",
            "code": "unauthorized",
            "title": "Zetik Edge Authentication Failed",
            "message": str(error),
            "hint": "Re-pair ERPNext in Zetik Print Settings using a fresh ztk_pair_... pairing key.",
        }
    if isinstance(error, ZetikUnconfirmedPrintError):
        return {
            "category": "unconfirmed_print",
            "code": "unconfirmed_print",
            "title": "Print Not Confirmed",
            "message": str(error),
            "hint": "A label may have come out. Check the printer before you print again.",
        }
    if isinstance(error, ZetikTransportError):
        return {
            "category": "transport",
            "code": "transport_error",
            "title": "Zetik Edge Unreachable",
            "message": str(error),
            "hint": "Check Edge Base URL / Cloud Relay URL and verify the Zetik Edge node is online.",
        }
    if isinstance(error, ZetikApiError):
        return {
            "category": "api_error",
            "code": error.error_code,
            "title": f"Zetik Edge Error (HTTP {error.status_code})",
            "message": error.message,
            "hint": "Inspect Zetik Edge logs and print job diagnostics for details.",
        }
    return {
        "category": "connector_error",
        "code": type(error).__name__,
        "title": "Zetik Print Connector Error",
        "message": str(error),
        "hint": "Check Zetik Print Settings and document fields.",
    }
