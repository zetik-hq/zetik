#!/usr/bin/env python3
# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).
"""TCP 9100 virtual thermal printer simulator with Zebra ~HS support and HTTP inspection API."""

from __future__ import annotations

import json
import os
import socket
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ZPL_HS_HEALTHY_RESPONSE = (
    b"\x02030,0,0,0800,000,0,0,0,000,0,0,0\x03\r\n"
    b"\x02000,0,0,0,1,2,6,0,00000000,1,000\x03\r\n"
    b"\x020000,0\x03\r\n"
)

# A label that is not ZPL has no end mark here: it stays in the buffer until the `~HS` that follows it.
MAX_PENDING_BYTES = 8 * 1024 * 1024

_LABELS_LOCK = threading.Lock()
_CAPTURED_LABELS: list[dict] = []
# Cleared by `POST /mute`: the simulator then prints without answering `~HS`, as a printer that is not a Zebra can do.
_ANSWERS_STATUS = threading.Event()
_ANSWERS_STATUS.set()


def _answer_status(conn: socket.socket) -> None:
    if _ANSWERS_STATUS.is_set():
        conn.sendall(ZPL_HS_HEALTHY_RESPONSE)


def _extract_frames(pending: bytearray, conn: socket.socket) -> None:
    """Process ~HS queries and ^XA...^XZ ZPL frames from the receive buffer."""
    while pending:
        if pending.startswith(b"~HS"):
            del pending[:3]
            _answer_status(conn)
            continue

        start = pending.find(b"^XA")
        hs_pos = pending.find(b"~HS")

        if hs_pos != -1 and (start == -1 or hs_pos < start):
            # Flush any leading non-ZPL bytes before ~HS, then answer ~HS.
            if hs_pos > 0:
                raw_chunk = bytes(pending[:hs_pos]).strip()
                if raw_chunk:
                    with _LABELS_LOCK:
                        _CAPTURED_LABELS.append(
                            {
                                "index": len(_CAPTURED_LABELS) + 1,
                                "timestamp": time.time(),
                                "bytes": len(raw_chunk),
                                "payload": raw_chunk.decode("utf-8", errors="replace"),
                            }
                        )
            del pending[: hs_pos + 3]
            _answer_status(conn)
            continue

        if start == -1:
            if len(pending) > MAX_PENDING_BYTES:
                del pending[:-64]
            return

        if start > 0:
            del pending[:start]

        end = pending.find(b"^XZ")
        if end == -1:
            return

        frame = bytes(pending[: end + 3])
        del pending[: end + 3]
        with _LABELS_LOCK:
            _CAPTURED_LABELS.append(
                {
                    "index": len(_CAPTURED_LABELS) + 1,
                    "timestamp": time.time(),
                    "bytes": len(frame),
                    "payload": frame.decode("utf-8", errors="replace"),
                }
            )


def _handle_printer_client(conn: socket.socket) -> None:
    pending = bytearray()
    with conn:
        while True:
            try:
                chunk = conn.recv(8192)
            except OSError:
                break
            if not chunk:
                break
            pending.extend(chunk)
            try:
                _extract_frames(pending, conn)
            except OSError:
                break


def _run_tcp_9100_server(host: str, port: int) -> None:
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((host, port))
    srv.listen(32)
    while True:
        conn, _addr = srv.accept()
        threading.Thread(target=_handle_printer_client, args=(conn,), daemon=True).start()


class InspectionHandler(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args) -> None:  # noqa: A002
        return

    def _send_json(self, code: int, payload: dict) -> None:
        raw = json.dumps(payload).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self) -> None:  # noqa: N802
        if self.path == "/healthz":
            self._send_json(200, {"status": "ok"})
            return
        if self.path == "/labels":
            with _LABELS_LOCK:
                labels = list(_CAPTURED_LABELS)
            self._send_json(200, {"count": len(labels), "labels": labels})
            return
        self._send_json(404, {"error": "not_found"})

    def do_POST(self) -> None:  # noqa: N802
        if self.path == "/reset":
            with _LABELS_LOCK:
                _CAPTURED_LABELS.clear()
            self._send_json(200, {"reset": True})
            return
        if self.path in ("/mute", "/unmute"):
            if self.path == "/mute":
                _ANSWERS_STATUS.clear()
            else:
                _ANSWERS_STATUS.set()
            self._send_json(200, {"answers_status": _ANSWERS_STATUS.is_set()})
            return
        self._send_json(404, {"error": "not_found"})


def main() -> None:
    tcp_port = int(os.environ.get("PRINTER_TCP_PORT", "9100"))
    http_port = int(os.environ.get("PRINTER_HTTP_PORT", "9101"))

    threading.Thread(
        target=_run_tcp_9100_server,
        args=("0.0.0.0", tcp_port),
        daemon=True,
    ).start()

    httpd = ThreadingHTTPServer(("0.0.0.0", http_port), InspectionHandler)
    print(f"Zetik virtual thermal printer simulator listening on TCP :{tcp_port} and HTTP :{http_port}", flush=True)
    httpd.serve_forever()


if __name__ == "__main__":
    main()
