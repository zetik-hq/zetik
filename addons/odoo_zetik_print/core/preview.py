# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Pure-Python helpers for visual field mapping, thermal preview payloads, and LAN browser fallback."""

from __future__ import annotations

import re
from typing import Any, Mapping, Sequence
from urllib.parse import urlparse

SUPPORTED_PREVIEW_DPI = (203, 300, 600)
RELAY_FALLBACK_STATUS_CODES = frozenset({502, 503, 504})

_SAFE_SEGMENT_RE = re.compile(r"^[a-z][a-z0-9_]*$")
_SCALAR_FIELD_TYPES = frozenset(
    {
        "char",
        "text",
        "integer",
        "float",
        "monetary",
        "boolean",
        "date",
        "datetime",
        "selection",
    }
)
_EXCLUDED_INTERNAL_FIELDS = frozenset(
    {
        "create_uid",
        "write_uid",
        "message_ids",
        "message_follower_ids",
        "activity_ids",
        "website_message_ids",
    }
)


class PreviewPayloadError(ValueError):
    """Raised when thermal preview or LAN fallback request inputs are invalid."""


def infer_gs1_ai_hint(var_def: Mapping[str, Any]) -> dict[str, str] | None:
    """Infer a GS1 Application Identifier hint from a template variable descriptor."""
    vtype = str(var_def.get("type") or "").strip().lower()
    name = str(var_def.get("name") or "").strip().lower()

    if vtype == "gs1_gtin14":
        return {"ai": "01", "label": "AI (01) GTIN-14"}
    if not name:
        return None
    if "sscc" in name:
        return {"ai": "00", "label": "AI (00) SSCC-18"}
    if "gtin" in name or "ean" in name:
        return {"ai": "01", "label": "AI (01) GTIN-14"}
    if "lot" in name or "batch" in name:
        return {"ai": "10", "label": "AI (10) Batch / Lot"}
    if "best_before" in name or "bbd" in name or "dluo" in name:
        return {"ai": "15", "label": "AI (15) Best Before (YYMMDD)"}
    if "exp" in name or "use_by" in name or "dlc" in name:
        return {"ai": "17", "label": "AI (17) Expiration Date (YYMMDD)"}
    if "serial" in name:
        return {"ai": "21", "label": "AI (21) Serial Number"}
    if "net_weight" in name or name == "weight":
        return {"ai": "310n", "label": "AI (310n) Net Weight (kg)"}
    if name in ("qty", "quantity", "count", "item_count"):
        return {"ai": "37", "label": "AI (37) Count of Trade Items"}
    return None


def filter_introspected_fields(
    fields_meta: Mapping[str, Mapping[str, Any]],
    *,
    allow_one2many: bool = False,
) -> list[dict[str, Any]]:
    """Filter Odoo `fields_get` metadata into safe, sorted descriptors for the visual field picker."""
    results: list[dict[str, Any]] = []
    for field_name, meta in fields_meta.items():
        if not isinstance(field_name, str) or not _SAFE_SEGMENT_RE.match(field_name):
            continue
        if field_name in _EXCLUDED_INTERNAL_FIELDS:
            continue
        if not isinstance(meta, Mapping):
            continue

        ftype = str(meta.get("type") or "").strip().lower()
        is_many2one = ftype == "many2one" and bool(meta.get("relation"))
        is_one2many = ftype == "one2many" and bool(meta.get("relation"))

        if ftype in _SCALAR_FIELD_TYPES or is_many2one or (allow_one2many and is_one2many):
            results.append(
                {
                    "name": field_name,
                    "string": str(meta.get("string") or field_name),
                    "type": ftype,
                    "relation": str(meta.get("relation") or "") if (is_many2one or is_one2many) else "",
                    "traversable": is_many2one,
                    "is_one2many": is_one2many,
                }
            )

    # Sort traversable Many2one relations first (alphabetically by label), then scalars/o2m by label.
    results.sort(key=lambda item: (0 if item["traversable"] else 1, item["string"].lower(), item["name"]))
    return results


def build_preview_request_payload(
    template_commit_id: str,
    label_payloads: Sequence[Mapping[str, Any]],
    *,
    line_index: int = 0,
    dpi: int = 203,
    validation_profile: str | None = None,
) -> dict[str, Any]:
    """Construct a normalized `POST /api/v1/preview` request body for the selected label index."""
    commit = (template_commit_id or "").strip()
    if not commit:
        raise PreviewPayloadError("template_commit_id is required to render a thermal preview")
    if dpi not in SUPPORTED_PREVIEW_DPI:
        raise PreviewPayloadError(
            f"Unsupported preview DPI `{dpi}`; expected one of {SUPPORTED_PREVIEW_DPI}"
        )

    total_labels = len(label_payloads)
    if total_labels == 0:
        selected_vars: dict[str, Any] = {}
        clamped_index = 0
    else:
        clamped_index = max(0, min(int(line_index), total_labels - 1))
        selected_vars = dict(label_payloads[clamped_index])

    request_body: dict[str, Any] = {
        "template_commit_id": commit,
        "variables": selected_vars,
        "dpi": dpi,
    }
    if validation_profile:
        request_body["validation_profile"] = validation_profile

    return {
        "request": request_body,
        "line_index": clamped_index,
        "total_labels": total_labels,
        "variables": selected_vars,
    }


def _is_valid_http_url(url: str | None) -> bool:
    cleaned = (url or "").strip()
    if not cleaned:
        return False
    parsed = urlparse(cleaned)
    return parsed.scheme in ("http", "https") and bool(parsed.netloc)


def is_relay_fallback_eligible(
    connection_mode: str,
    edge_url: str | None,
    *,
    status_code: int | None = None,
    is_timeout: bool = False,
    is_transport_error: bool = False,
) -> bool:
    """Return True when a failed Cloud Relay dispatch should trigger client-side LAN browser fallback."""
    if connection_mode != "cloud_relay":
        return False
    if not _is_valid_http_url(edge_url):
        return False
    if is_timeout or is_transport_error:
        return True
    if status_code is not None and int(status_code) in RELAY_FALLBACK_STATUS_CODES:
        return True
    return False


def build_lan_fallback_descriptor(
    job_id: int,
    edge_url: str,
    pool_id: str,
    idempotency_key: str,
    items: Sequence[Mapping[str, Any]],
    *,
    api_key: str,
    template_commit_id: str | None = None,
    payload_format: str = "ZPL2",
    height_um: int | None = None,
    gap_um: int | None = None,
    reprint_reason: str | None = None,
    reprint_operator: str | None = None,
) -> dict[str, Any]:
    """Build the direct LAN HTTP dispatch descriptor consumed by the OWL browser fallback service."""
    if not _is_valid_http_url(edge_url):
        raise PreviewPayloadError("edge_url must be a valid http(s) URL for LAN fallback")
    if not items:
        raise PreviewPayloadError("LAN fallback requires at least one label item")
    if not (idempotency_key or "").strip():
        raise PreviewPayloadError("idempotency_key is required for LAN fallback")

    base = edge_url.strip().rstrip("/")
    headers = {
        "Accept": "application/json",
        "Content-Type": "application/json",
        "Idempotency-Key": idempotency_key.strip(),
    }
    if (api_key or "").strip():
        headers["Authorization"] = f"Bearer {api_key.strip()}"

    if len(items) == 1:
        endpoint = "/api/v1/print"
        body: dict[str, Any] = {
            "pool_id": pool_id,
            "variables": dict(items[0].get("variables") or {}),
            "format": payload_format or "ZPL2",
            "quantity": 1,
        }
    else:
        endpoint = "/api/v1/print/batch"
        body = {
            "pool_id": pool_id,
            "format": payload_format or "ZPL2",
            "items": [{"variables": dict(item.get("variables") or {})} for item in items],
        }

    if template_commit_id:
        body["template_commit_id"] = template_commit_id
    if height_um is not None:
        body["height_um"] = int(height_um)
    if gap_um is not None:
        body["gap_um"] = int(gap_um)
    if reprint_reason:
        body["reprint_reason"] = reprint_reason
    if reprint_operator:
        body["reprint_operator"] = reprint_operator

    return {
        "job_id": int(job_id),
        "url": f"{base}{endpoint}",
        "endpoint": endpoint,
        "idempotency_key": idempotency_key.strip(),
        "headers": headers,
        "body": body,
    }
