# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Zero-dependency stdlib HTTP/Relay client for `zetik-edge` (LAN and Cloud Relay modes)."""

from __future__ import annotations

import json
import ssl
from http import client as http_client
from typing import Any
from urllib import error as urllib_error
from urllib import request as urllib_request
from urllib.parse import quote, urlparse

from .errors import ZetikError, ZetikLostAnswerError, ZetikTransportError, classify_api_error
from .pairing import PairExchangeResult, PairingPayload, decode_pairing_key, parse_pair_exchange_response

MAX_RESPONSE_BYTES = 4 * 1024 * 1024  # 4 MiB cap on HTTP response bodies


def _normalize_base_url(url: str, label: str) -> str:
    cleaned = (url or "").strip().rstrip("/")
    parsed = urlparse(cleaned)
    if parsed.scheme not in ("http", "https") or not parsed.netloc:
        raise ZetikError(f"{label} must be a valid http(s) URL")
    return cleaned


def _read_bounded(stream: Any, limit: int = MAX_RESPONSE_BYTES) -> bytes:
    data = stream.read(limit + 1)
    if len(data) > limit:
        raise ZetikLostAnswerError(f"Zetik Edge response exceeded maximum allowed size of {limit} bytes")
    return data


class ZetikEdgeClient:
    """Pure-Python HTTP client talking to `zetik-edge` over LAN or `zetik-relay`."""

    def __init__(
        self,
        base_url: str,
        api_key: str,
        *,
        connection_mode: str = "lan",
        node_id: str | None = None,
        relay_url: str | None = None,
        timeout: float = 15.0,
        verify_tls: bool = True,
    ) -> None:
        if connection_mode not in ("lan", "cloud_relay"):
            raise ZetikError(f"Unsupported connection_mode `{connection_mode}`")
        self.connection_mode = connection_mode
        self.node_id = (node_id or "").strip() or None
        self.edge_url = _normalize_base_url(base_url, "base_url")
        self.relay_url = _normalize_base_url(relay_url, "relay_url") if relay_url else None
        if self.connection_mode == "cloud_relay":
            if not self.relay_url:
                raise ZetikError("relay_url is required in cloud_relay mode")
            if not self.node_id:
                raise ZetikError("node_id is required in cloud_relay mode")
        self._api_key = (api_key or "").strip()
        self.timeout = float(timeout)
        self.verify_tls = bool(verify_tls)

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

    def _ssl_context(self) -> ssl.SSLContext | None:
        if not self.endpoint_root.startswith("https://"):
            return None
        if self.verify_tls:
            return ssl.create_default_context()
        ctx = ssl.create_default_context()
        ctx.check_hostname = False
        ctx.verify_mode = ssl.CERT_NONE
        return ctx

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
        encoded_body = (
            json.dumps(json_body, separators=(",", ":")).encode("utf-8") if json_body is not None else None
        )
        req = urllib_request.Request(
            url=url,
            data=encoded_body,
            headers=self._headers(extra_headers),
            method=method,
        )
        try:
            with urllib_request.urlopen(
                req,
                timeout=self.timeout,
                context=self._ssl_context(),
            ) as resp:
                raw = _read_bounded(resp)
                if not raw:
                    return {}
                try:
                    return json.loads(raw.decode("utf-8"))
                except (UnicodeDecodeError, json.JSONDecodeError) as err:
                    raise ZetikLostAnswerError(f"Invalid JSON response from Zetik Edge: {err}") from err
        except urllib_error.HTTPError as err:
            try:
                raw_err = _read_bounded(err) if err.fp is not None else b""
            except (OSError, http_client.HTTPException):
                raw_err = b""
            try:
                payload: Any = json.loads(raw_err.decode("utf-8")) if raw_err else {}
            except (UnicodeDecodeError, json.JSONDecodeError):
                payload = {"error": raw_err.decode("utf-8", errors="replace").strip()}
            raise classify_api_error(err.code, payload, fallback_reason=str(err.reason)) from err
        except (urllib_error.URLError, http_client.InvalidURL) as err:
            # Raised before the request is fully sent: zetik-edge has nothing to print.
            raise ZetikTransportError(str(err)) from err
        except (OSError, http_client.HTTPException) as err:
            raise ZetikLostAnswerError(str(err) or type(err).__name__) from err

    @classmethod
    def pair(
        cls,
        pairing_key: str,
        *,
        connector_name: str | None = None,
        timeout: float = 15.0,
        verify_tls: bool = True,
    ) -> PairExchangeResult:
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
        )
        body: dict[str, Any] = {"pairing_key": pairing_key.strip()}
        if connector_name:
            body["connector_name"] = connector_name
        raw_response = temp_client._request("POST", "/api/v1/auth/pair", json_body=body)
        return parse_pair_exchange_response(raw_response)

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

    def print_single(
        self,
        *,
        pool_id: str,
        idempotency_key: str,
        variables: dict[str, Any],
        template_commit_id: str | None = None,
        format: str = "ZPL2",  # noqa: A002
        quantity: int = 1,
        reprint_reason: str | None = None,
        reprint_operator: str | None = None,
    ) -> dict[str, Any]:
        """Call `POST /api/v1/print` with an explicit `Idempotency-Key` header."""
        body: dict[str, Any] = {
            "pool_id": pool_id,
            "variables": variables,
            "format": format,
            "quantity": int(quantity),
        }
        if template_commit_id:
            body["template_commit_id"] = template_commit_id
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
