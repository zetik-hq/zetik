# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Pure-Python HTTP/Relay client for `zetik-edge` (LAN and Cloud Relay modes)."""

from __future__ import annotations

import re
from typing import Any
from urllib.parse import quote, urlparse

import requests

from .pairing import PairingPayload, decode_pairing_key

_SCALE_ID_RE = re.compile(r"^[A-Za-z0-9._-]{1,64}$")


class ZetikClientError(Exception):
    """Base error raised by `ZetikEdgeClient`."""


class ZetikTransportError(ZetikClientError):
    """Raised when `zetik-edge` or `zetik-relay` cannot be reached or times out."""


class ZetikAuthError(ZetikClientError):
    """Raised on 401/403 authentication or authorization failures."""


class ZetikApiError(ZetikClientError):
    """Raised on non-2xx API responses from `zetik-edge`."""

    def __init__(self, status_code: int, message: str) -> None:
        super().__init__(f"HTTP {status_code}: {message}")
        self.status_code = status_code
        self.message = message


def _normalize_base_url(url: str, label: str) -> str:
    cleaned = (url or "").strip().rstrip("/")
    parsed = urlparse(cleaned)
    if parsed.scheme not in ("http", "https") or not parsed.netloc:
        raise ZetikClientError(f"{label} must be a valid http(s) URL")
    return cleaned


def _error_reason(payload: Any) -> str:
    """Return the sentence of a `zetik-edge` error (`message`), else its code (`error`), else ""."""
    if isinstance(payload, str):
        return payload
    if isinstance(payload, dict):
        for key in ("message", "error"):
            value = payload.get(key)
            if isinstance(value, str) and value.strip():
                return value
    return ""


class ZetikEdgeClient:
    """Stateless-friendly HTTP client talking to `zetik-edge` directly (LAN) or via `zetik-relay`."""

    def __init__(
        self,
        base_url: str,
        api_key: str,
        *,
        connection_mode: str = "lan",
        node_id: str | None = None,
        relay_url: str | None = None,
        timeout: tuple[float, float] = (3.0, 15.0),
        verify_tls: bool = True,
        session: requests.Session | None = None,
    ) -> None:
        if connection_mode not in ("lan", "cloud_relay"):
            raise ZetikClientError(f"Unsupported connection_mode `{connection_mode}`")
        self.connection_mode = connection_mode
        self.node_id = (node_id or "").strip() or None
        self.edge_url = _normalize_base_url(base_url, "base_url")
        self.relay_url = _normalize_base_url(relay_url, "relay_url") if relay_url else None
        if self.connection_mode == "cloud_relay":
            if not self.relay_url:
                raise ZetikClientError("relay_url is required in cloud_relay mode")
            if not self.node_id:
                raise ZetikClientError("node_id is required in cloud_relay mode")
        self._api_key = (api_key or "").strip()
        self.timeout = timeout
        self.verify_tls = verify_tls
        self._session = session or requests.Session()

    def __repr__(self) -> str:
        return (
            f"ZetikEdgeClient(mode={self.connection_mode!r}, "
            f"node_id={self.node_id!r}, "
            f"endpoint={self.endpoint_root!r}, "
            f"api_key='[REDACTED]')"
        )

    @property
    def endpoint_root(self) -> str:
        """Return the base URL prefix before `/api/v1/...` for the active connection mode."""
        if self.connection_mode == "cloud_relay":
            assert self.relay_url is not None and self.node_id is not None
            suffix = f"/nodes/{quote(self.node_id, safe='')}"
            if self.relay_url.endswith(suffix):
                return self.relay_url
            return f"{self.relay_url}{suffix}"
        return self.edge_url

    def _headers(self, extra: dict[str, str] | None = None) -> dict[str, str]:
        headers = {
            "Accept": "application/json",
            "Content-Type": "application/json",
        }
        if self._api_key:
            headers["Authorization"] = f"Bearer {self._api_key}"
        if extra:
            headers.update(extra)
        return headers

    def _request(
        self,
        method: str,
        path: str,
        *,
        json_body: dict[str, Any] | None = None,
        extra_headers: dict[str, str] | None = None,
    ) -> Any:
        url = f"{self.endpoint_root}{path}"
        try:
            response = self._session.request(
                method=method,
                url=url,
                json=json_body,
                headers=self._headers(extra_headers),
                timeout=self.timeout,
                verify=self.verify_tls,
            )
        except requests.RequestException as err:
            raise ZetikTransportError(str(err)) from err

        return self._decode_response(response)

    @staticmethod
    def _decode_response(response: requests.Response) -> Any:
        try:
            payload = response.json() if response.content else {}
        except ValueError:
            payload = {"error": response.text.strip() or response.reason}

        if response.status_code in (401, 403):
            raise ZetikAuthError(_error_reason(payload) or f"HTTP {response.status_code}")

        if not (200 <= response.status_code < 300):
            reason = _error_reason(payload) or response.reason or f"HTTP {response.status_code}"
            raise ZetikApiError(response.status_code, reason)

        return payload

    @classmethod
    def pair(
        cls,
        pairing_key: str,
        *,
        connector_name: str | None = None,
        timeout: tuple[float, float] = (5.0, 15.0),
        verify_tls: bool = True,
        session: requests.Session | None = None,
    ) -> dict[str, Any]:
        """Decode a `ztk_pair_...` key and exchange it via `POST /api/v1/auth/pair`."""
        decoded: PairingPayload = decode_pairing_key(pairing_key)
        temp_client = cls(
            base_url=decoded.edge_url,
            api_key="",
            connection_mode=decoded.connection_mode,
            node_id=decoded.node_id,
            relay_url=decoded.relay_url,
            timeout=timeout,
            verify_tls=verify_tls,
            session=session,
        )
        body: dict[str, Any] = {"pairing_key": pairing_key.strip()}
        if connector_name:
            body["connector_name"] = connector_name
        return temp_client._request("POST", "/api/v1/auth/pair", json_body=body)

    def healthz(self) -> dict[str, Any]:
        """Call `GET /healthz`."""
        return self._request("GET", "/healthz")

    def list_pools(self) -> list[dict[str, Any]]:
        """Call `GET /api/v1/pools`."""
        return self._request("GET", "/api/v1/pools")

    def list_templates(self) -> list[dict[str, Any]]:
        """Call `GET /api/v1/templates`."""
        return self._request("GET", "/api/v1/templates")

    def get_template_schema(self, template_id: str) -> dict[str, Any]:
        """Call `GET /api/v1/templates/{template_id}/schema`."""
        encoded = quote(template_id.strip(), safe="")
        return self._request("GET", f"/api/v1/templates/{encoded}/schema")

    def preview(
        self,
        *,
        template_commit_id: str,
        variables: dict[str, Any],
        dpi: int = 203,
        validation_profile: str | None = None,
    ) -> dict[str, Any]:
        """Call `POST /api/v1/preview`."""
        body: dict[str, Any] = {
            "template_commit_id": template_commit_id,
            "variables": variables,
            "dpi": dpi,
        }
        if validation_profile:
            body["validation_profile"] = validation_profile
        return self._request("POST", "/api/v1/preview", json_body=body)

    def print_single(
        self,
        *,
        pool_id: str,
        idempotency_key: str,
        variables: dict[str, Any],
        template_commit_id: str | None = None,
        format: str = "ZPL2",  # noqa: A002
        quantity: int = 1,
        raw_payload: str | None = None,
        height_um: int | None = None,
        gap_um: int | None = None,
        reprint_reason: str | None = None,
        reprint_operator: str | None = None,
    ) -> dict[str, Any]:
        """Call `POST /api/v1/print` with an explicit `Idempotency-Key` header."""
        body: dict[str, Any] = {
            "pool_id": pool_id,
            "variables": variables,
            "format": format,
            "quantity": quantity,
        }
        if template_commit_id:
            body["template_commit_id"] = template_commit_id
        if raw_payload is not None:
            body["raw_payload"] = raw_payload
        if height_um is not None:
            body["height_um"] = height_um
        if gap_um is not None:
            body["gap_um"] = gap_um
        if reprint_reason and reprint_reason.strip():
            body["reprint_reason"] = reprint_reason.strip()
        if reprint_operator and reprint_operator.strip():
            body["reprint_operator"] = reprint_operator.strip()
        return self._request(
            "POST",
            "/api/v1/print",
            json_body=body,
            extra_headers={"Idempotency-Key": idempotency_key},
        )

    def print_batch(
        self,
        *,
        pool_id: str,
        idempotency_key: str,
        items: list[dict[str, Any]],
        template_commit_id: str | None = None,
        format: str = "ZPL2",  # noqa: A002
        height_um: int | None = None,
        gap_um: int | None = None,
        reprint_reason: str | None = None,
        reprint_operator: str | None = None,
    ) -> dict[str, Any]:
        """Call `POST /api/v1/print/batch` with an explicit `Idempotency-Key` header."""
        body: dict[str, Any] = {
            "pool_id": pool_id,
            "format": format,
            "items": items,
        }
        if template_commit_id:
            body["template_commit_id"] = template_commit_id
        if height_um is not None:
            body["height_um"] = height_um
        if gap_um is not None:
            body["gap_um"] = gap_um
        if reprint_reason and reprint_reason.strip():
            body["reprint_reason"] = reprint_reason.strip()
        if reprint_operator and reprint_operator.strip():
            body["reprint_operator"] = reprint_operator.strip()
        return self._request(
            "POST",
            "/api/v1/print/batch",
            json_body=body,
            extra_headers={"Idempotency-Key": idempotency_key},
        )

    def get_job(self, job_id: str) -> dict[str, Any]:
        """Call `GET /api/v1/jobs/{job_id}`."""
        encoded = quote(job_id.strip(), safe="")
        return self._request("GET", f"/api/v1/jobs/{encoded}")

    def read_scale_weight(self, scale_id: str) -> dict[str, Any]:
        """Call `GET /api/v1/scales/{scale_id}/weight` and validate exact integer milligrams."""
        cleaned = (scale_id or "").strip() if isinstance(scale_id, str) else ""
        if not _SCALE_ID_RE.match(cleaned):
            raise ZetikClientError(
                "scale_id must be 1..64 ASCII characters matching [A-Za-z0-9._-]"
            )
        encoded = quote(cleaned, safe="")
        payload = self._request("GET", f"/api/v1/scales/{encoded}/weight")
        if not isinstance(payload, dict):
            raise ZetikClientError("Scale response must be a JSON object")

        weight_mg = payload.get("weight_mg")
        tare_mg = payload.get("tare_mg", 0)
        if type(weight_mg) is not int or type(tare_mg) is not int:
            raise ZetikClientError(
                "Scale weight_mg and tare_mg must be exact integers (zero float drift)"
            )
        if weight_mg < 0 or tare_mg < 0:
            raise ZetikClientError("Scale weight_mg and tare_mg must be non-negative integers")

        unit = str(payload.get("unit") or "mg")
        if unit != "mg":
            raise ZetikClientError(f"Unsupported scale unit `{unit}` (expected `mg`)")

        return {
            "scale_id": str(payload.get("scale_id") or cleaned),
            "weight_mg": weight_mg,
            "tare_mg": tare_mg,
            "unit": "mg",
            "stable": bool(payload.get("stable")),
            "timestamp_utc": str(payload.get("timestamp_utc") or ""),
        }

    def allocate_sscc(
        self,
        *,
        pool_id: str | None = None,
        extension_digit: int | None = None,
        company_prefix: str | None = None,
        quantity: int = 1,
    ) -> dict[str, Any]:
        """Call `POST /api/v1/sscc/allocate` to allocate one or more gap-free SSCC-18 codes."""
        body: dict[str, Any] = {"quantity": int(quantity)}
        if pool_id:
            body["pool_id"] = pool_id
        if extension_digit is not None:
            body["extension_digit"] = int(extension_digit)
        if company_prefix:
            body["company_prefix"] = company_prefix
        return self._request("POST", "/api/v1/sscc/allocate", json_body=body)

    def validate_sscc(self, sscc: str) -> dict[str, Any]:
        """Call `POST /api/v1/sscc/allocate` in validation mode for an existing SSCC-18."""
        return self._request("POST", "/api/v1/sscc/allocate", json_body={"sscc": sscc.strip()})

    def register_odoo_webhook(
        self,
        *,
        callback_url: str,
        allowed_origins: list[str] | None = None,
        enabled: bool = True,
        webhook_secret: str | None = None,
    ) -> dict[str, Any]:
        """Call `PUT /api/v1/webhooks/odoo` to register the Odoo webhook callback and CORS origins."""
        body: dict[str, Any] = {
            "callback_url": callback_url.strip(),
            "enabled": bool(enabled),
        }
        if allowed_origins is not None:
            body["allowed_origins"] = [origin.strip() for origin in allowed_origins if origin.strip()]
        if webhook_secret:
            body["webhook_secret"] = webhook_secret
        return self._request("PUT", "/api/v1/webhooks/odoo", json_body=body)

    def get_odoo_webhook(self) -> dict[str, Any]:
        """Call `GET /api/v1/webhooks/odoo`."""
        return self._request("GET", "/api/v1/webhooks/odoo")
