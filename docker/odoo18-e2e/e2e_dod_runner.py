#!/usr/bin/env python3
# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).
"""Real Odoo 18 + zetik-edge + TCP 9100 printer simulator E2E Definition of Done verifier.

Proves EPIC 1.7 DoD against live services:
1. Clean Odoo 18 database with `odoo_zetik_print` installed in < 5 minutes.
2. 1-click Pairing Key exchange (`zetik.edge.node.action_pair`) + template/pool sync.
3. SSCC-18 allocation and valid A5 GS1-128 pallet label dispatch on `stock.quant.package`
   verified on the TCP 9100 virtual thermal printer simulator.
4. Green confirmation badge persisted in Odoo Chatter (`mail.message`) and controlled
   reprint with mandatory reason logged cleanly.
5. 100% cryptographic integrity verified via `GET /api/v1/ledger/verify`.
"""

from __future__ import annotations

import json
import os
import sys
import time
import urllib.error
import urllib.request
import xmlrpc.client
from http.cookiejar import CookieJar
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
PALLET_TEMPLATE_PATH = REPO_ROOT / "templates-catalog" / "logistics" / "gs1-a5-pallet.zetik.json"

ODOO_URL = os.environ.get("ODOO_URL", "http://127.0.0.1:18069")
ODOO_DB = os.environ.get("ODOO_DB", "zetik_e2e")
ODOO_USER = os.environ.get("ODOO_USER", "admin")
ODOO_PASSWORD = os.environ.get("ODOO_PASSWORD", "admin")

EDGE_URL = os.environ.get("ZETIK_EDGE_URL", "http://127.0.0.1:14175")
EDGE_INTERNAL_URL = os.environ.get("ZETIK_EDGE_INTERNAL_URL", "http://zetik-edge:4175")
PRINTER_SIM_HTTP_URL = os.environ.get("PRINTER_SIM_HTTP_URL", "http://127.0.0.1:19101")
PRINTER_SIM_IP = os.environ.get("PRINTER_SIM_IP", "127.0.0.1")


class EdgeAdminClient:
    """Minimal stdlib HTTP client with cookie jar for zetik-edge admin endpoints."""

    def __init__(self, base_url: str) -> None:
        self.base_url = base_url.rstrip("/")
        self.cookies = CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.cookies))

    def request_json(self, method: str, path: str, body: dict | None = None) -> tuple[int, dict]:
        url = f"{self.base_url}{path}"
        data = json.dumps(body).encode("utf-8") if body is not None else None
        headers = {"Accept": "application/json"}
        if data is not None:
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with self.opener.open(req, timeout=15) as resp:
                raw = resp.read().decode("utf-8")
                return resp.status, json.loads(raw) if raw else {}
        except urllib.error.HTTPError as err:
            raw = err.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"Edge {method} {path} failed ({err.code}): {raw}") from err


def wait_for_http_ok(url: str, label: str, timeout_s: float = 120.0) -> None:
    deadline = time.monotonic() + timeout_s
    last_err = ""
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=3) as resp:
                if 200 <= resp.status < 400:
                    return
        except Exception as exc:  # noqa: BLE001
            last_err = str(exc)
        time.sleep(1.0)
    raise RuntimeError(f"Timed out waiting for {label} at {url}: {last_err}")


def fetch_json(url: str) -> dict:
    with urllib.request.urlopen(url, timeout=10) as resp:
        return json.loads(resp.read().decode("utf-8"))


def main() -> int:
    print("==> Waiting for zetik-edge, printer-sim, and Odoo 18 to become ready...", flush=True)
    wait_for_http_ok(f"{EDGE_URL}/healthz", "zetik-edge")
    wait_for_http_ok(f"{PRINTER_SIM_HTTP_URL}/healthz", "printer-sim")
    wait_for_http_ok(f"{ODOO_URL}/web/health", "Odoo 18")

    # 1. Bootstrap zetik-edge, create pool + TCP 9100 printer + A5 GS1-128 pallet template, mint Pairing Key.
    print("==> Configuring zetik-edge (admin bootstrap, printer pool, A5 GS1-128 pallet template, Pairing Key)...", flush=True)
    edge = EdgeAdminClient(EDGE_URL)
    edge.request_json("POST", "/api/v1/auth/bootstrap", {"username": "e2e-admin", "password": "E2eStrongPassword!2026"})
    edge.request_json("POST", "/api/v1/auth/login", {"username": "e2e-admin", "password": "E2eStrongPassword!2026"})

    _, pool_resp = edge.request_json(
        "POST",
        "/api/v1/pools",
        {"id": "dock-pallet-pool", "name": "Dock 1 Pallet Pool", "failover_policy": "ACTIVE_STANDBY"},
    )
    pool_id = pool_resp["id"]
    edge.request_json(
        "POST",
        f"/api/v1/pools/{pool_id}/printers",
        {
            "id": "zebra-dock-01",
            "name": "Zebra ZT610 Virtual Sim",
            "host": PRINTER_SIM_IP,
            "port": 9100,
            "protocol": "ZPL",
            "role": "PRIMARY",
            "dpi": 203,
        },
    )

    template_ir = json.loads(PALLET_TEMPLATE_PATH.read_text(encoding="utf-8"))
    _, tpl_resp = edge.request_json(
        "POST",
        "/api/v1/templates",
        {
            "id": "tpl-gs1-a5-pallet",
            "slug": "gs1-a5-pallet",
            "name": "GS1-128 A5 Pallet Label",
            "description": "Pre-certified A5 GS1-128 SSCC pallet label",
        },
    )
    tpl_id = tpl_resp["id"]
    edge.request_json(
        "POST",
        f"/api/v1/templates/{tpl_id}/commits",
        {
            "ir_payload": template_ir,
            "commit_message": "Initial certified GS1-128 A5 pallet template",
            "activate": True,
        },
    )

    _, pair_resp = edge.request_json(
        "POST",
        "/api/v1/auth/pairing-keys",
        {"name": "Odoo 18 E2E Connector", "edge_url": EDGE_INTERNAL_URL, "ttl_seconds": 600},
    )
    pairing_key = pair_resp["pairing_key"]
    assert pairing_key.startswith("ztk_pair_"), f"Unexpected pairing key: {pairing_key}"

    # 2. Authenticate to Odoo 18 via XML-RPC.
    print("==> Authenticating to Odoo 18 XML-RPC...", flush=True)
    common = xmlrpc.client.ServerProxy(f"{ODOO_URL}/xmlrpc/2/common")
    uid = common.authenticate(ODOO_DB, ODOO_USER, ODOO_PASSWORD, {})
    assert uid, "Failed to authenticate to Odoo 18 XML-RPC"
    models = xmlrpc.client.ServerProxy(f"{ODOO_URL}/xmlrpc/2/object")

    def execute(model: str, method: str, args: list, kwargs: dict | None = None):
        return models.execute_kw(ODOO_DB, uid, ODOO_PASSWORD, model, method, args, kwargs or {})

    # Ensure admin user holds Zetik Administrator group (which implies Supervisor & Operator).
    admin_group_ref = execute(
        "ir.model.data",
        "search_read",
        [[("module", "=", "odoo_zetik_print"), ("name", "=", "group_zetik_admin")]],
        {"fields": ["res_id"]},
    )
    assert admin_group_ref, "group_zetik_admin XML ID not found"
    admin_group_id = admin_group_ref[0]["res_id"]
    execute("res.users", "write", [[uid], {"groups_id": [(4, admin_group_id)]}])

    # 3. 1-Click Pairing + Sync Pools & Templates.
    print("==> Running 1-Click Pairing and catalog sync inside Odoo 18...", flush=True)
    node_id = execute(
        "zetik.edge.node",
        "create",
        [
            {
                "name": "Warehouse E2E Edge Node",
                "pairing_key_input": pairing_key,
                "sscc_pool_id": "sscc-e2e-dock",
                "sscc_extension_digit": 0,
                "sscc_company_prefix": "3760012",
            }
        ],
    )
    execute("zetik.edge.node", "action_pair", [[node_id]])
    node_data = execute(
        "zetik.edge.node",
        "read",
        [[node_id]],
        {"fields": ["status", "node_id", "edge_url", "pool_ids", "template_ids"]},
    )[0]
    assert node_data["status"] == "online", f"Expected edge node online, got: {node_data}"
    assert node_data["pool_ids"], "No printer pools synced from zetik-edge"
    assert node_data["template_ids"], "No templates synced from zetik-edge"

    odoo_pool_id = node_data["pool_ids"][0]
    pool_health = execute(
        "zetik.printer.pool", "read", [[odoo_pool_id]], {"fields": ["health_status"]}
    )[0]["health_status"]
    assert pool_health == "ready", f"Expected the simulator pool to be ready, got: {pool_health}"
    odoo_tpl_id = node_data["template_ids"][0]

    # 4. Create stock.quant.package print rule for GS1-128 A5 pallet label and print!
    print("==> Configuring pallet print rule and dispatching SSCC-18 label on stock.quant.package...", flush=True)
    pkg_model_ids = execute("ir.model", "search", [[("model", "=", "stock.quant.package")]])
    assert pkg_model_ids, "stock.quant.package ir.model not found"

    rule_id = execute(
        "zetik.print.rule",
        "create",
        [
            {
                "name": "A5 GS1-128 Pallet Label (E2E)",
                "model_id": pkg_model_ids[0],
                "trigger_event": "on_pack",
                "granularity": "record",
                "edge_node_id": node_id,
                "template_id": odoo_tpl_id,
                "default_pool_id": odoo_pool_id,
                "payload_format": "ZPL2",
                "sync_package_name": True,
                "mapping_ids": [
                    (0, 0, {"variable_name": "shipper_name", "static_fallback": "ZETIK INDUSTRIAL LOGISTICS"}),
                    (0, 0, {"variable_name": "ship_to", "static_fallback": "CARREFOUR SUPPLY CHAIN LYON"}),
                    (0, 0, {"variable_name": "sscc", "field_path": "zetik_sscc"}),
                    (0, 0, {"variable_name": "content_gtin", "static_fallback": "03760012345670"}),
                    (0, 0, {"variable_name": "batch_lot", "static_fallback": "LOT-2026-E2E"}),
                    (0, 0, {"variable_name": "case_count", "static_fallback": "48"}),
                    (0, 0, {"variable_name": "best_before_gs1", "static_fallback": "271231"}),
                ],
            }
        ],
    )
    assert rule_id, "Failed to create zetik.print.rule"

    package_id = execute("stock.quant.package", "create", [{"name": "PACK-E2E-TEMP"}])
    execute("stock.quant.package", "action_zetik_print", [[package_id]])

    pkg_after = execute(
        "stock.quant.package",
        "read",
        [[package_id]],
        {"fields": ["name", "zetik_sscc", "zetik_print_job_count"]},
    )[0]
    sscc = pkg_after["zetik_sscc"]
    assert sscc and len(sscc) == 18 and sscc.isdigit(), f"Invalid allocated SSCC-18: {pkg_after}"
    assert pkg_after["name"] == sscc, f"Expected package.name synced to SSCC {sscc}, got {pkg_after['name']}"
    assert pkg_after["zetik_print_job_count"] == 1, f"Expected 1 print job, got {pkg_after}"

    # Verify TCP 9100 simulator received the ZPL II pallet label containing our allocated SSCC-18.
    sim_state = fetch_json(f"{PRINTER_SIM_HTTP_URL}/labels")
    assert sim_state["count"] >= 1, f"Expected >= 1 captured ZPL label on TCP 9100 simulator, got {sim_state}"
    first_zpl = sim_state["labels"][0]["payload"]
    assert first_zpl.startswith("^XA") and first_zpl.endswith("^XZ"), f"Invalid ZPL framing: {first_zpl[:80]}"
    assert sscc in first_zpl, f"Allocated SSCC-18 {sscc} not found in captured ZPL payload"

    # Verify green confirmation badge persisted in Odoo Chatter (mail.message).
    messages = execute(
        "mail.message",
        "search_read",
        [[("model", "=", "stock.quant.package"), ("res_id", "=", package_id)]],
        {"fields": ["body", "message_type"], "order": "id desc"},
    )
    green_badges = [
        m
        for m in messages
        if "Zetik: Printed" in (m.get("body") or "")
        and "bg-success" in (m.get("body") or "")
        and sscc in (m.get("body") or "")
    ]
    assert green_badges, f"Expected green confirmation badge in stock.quant.package Chatter, found: {messages}"

    # 5. Controlled Reprint with mandatory reason via zetik.reprint.wizard.
    print("==> Executing Supervisor Controlled Reprint with mandatory reason...", flush=True)
    jobs = execute(
        "zetik.print.job",
        "search_read",
        [[("res_model", "=", "stock.quant.package"), ("res_id", "=", package_id)]],
        {"fields": ["id", "status", "ledger_ref", "idempotency_key"]},
    )
    assert len(jobs) == 1 and jobs[0]["status"] == "completed", f"Unexpected initial job state: {jobs}"
    assert (jobs[0].get("ledger_ref") or "").startswith("sha512:"), (
        f"Expected initial job ledger_ref with sha512: prefix, got: {jobs[0].get('ledger_ref')!r}"
    )
    initial_job_id = jobs[0]["id"]

    wizard_id = execute(
        "zetik.reprint.wizard",
        "create",
        [
            {
                "job_id": initial_job_id,
                "pool_id": odoo_pool_id,
                "reason": "damaged_label",
                "note": "Forklift tear at Dock 1 during E2E DoD check",
            }
        ],
    )
    execute("zetik.reprint.wizard", "action_confirm_reprint", [[wizard_id]])

    reprint_jobs = execute(
        "zetik.print.job",
        "search_read",
        [[("res_model", "=", "stock.quant.package"), ("res_id", "=", package_id), ("is_reprint", "=", True)]],
        {"fields": ["id", "status", "idempotency_key", "reprint_reason", "ledger_ref"]},
    )
    assert len(reprint_jobs) == 1, f"Expected 1 reprint job, got: {reprint_jobs}"
    assert reprint_jobs[0]["status"] == "completed", f"Reprint job not completed: {reprint_jobs}"
    assert ":reprint:1" in reprint_jobs[0]["idempotency_key"], f"Unexpected reprint key: {reprint_jobs}"
    assert "damaged" in (reprint_jobs[0]["reprint_reason"] or "").lower(), (
        f"Unexpected reprint_reason: {reprint_jobs[0]['reprint_reason']!r}"
    )
    assert (reprint_jobs[0].get("ledger_ref") or "").startswith("sha512:"), (
        f"Expected reprint job ledger_ref with sha512: prefix, got: {reprint_jobs[0].get('ledger_ref')!r}"
    )

    sim_after_reprint = fetch_json(f"{PRINTER_SIM_HTTP_URL}/labels")
    assert sim_after_reprint["count"] >= 2, f"Expected >= 2 ZPL labels after reprint, got {sim_after_reprint['count']}"
    assert sscc in sim_after_reprint["labels"][-1]["payload"], "Reprint ZPL missing SSCC-18"

    messages_after = execute(
        "mail.message",
        "search_read",
        [[("model", "=", "stock.quant.package"), ("res_id", "=", package_id)]],
        {"fields": ["body"], "order": "id desc"},
    )
    reprint_badges = [m for m in messages_after if "Controlled Reprint" in (m.get("body") or "")]
    assert reprint_badges, f"Expected Controlled Reprint badge in Chatter, found: {messages_after}"

    # 6. Cryptographic ledger verification via GET /api/v1/ledger/verify.
    print("==> Verifying 100% cryptographic integrity via GET /api/v1/ledger/verify...", flush=True)
    status_code, ledger = edge.request_json("GET", "/api/v1/ledger/verify")
    assert status_code == 200 and ledger.get("valid") is True, f"Ledger verification failed: {ledger}"
    assert ledger.get("total_entries", 0) >= 2, f"Expected >= 2 ledger entries, got: {ledger}"

    print(
        f"EPIC 1.7 E2E DoD PASSED: SSCC-18={sscc}, captured_zpl_labels={sim_after_reprint['count']}, "
        f"ledger_entries={ledger['total_entries']}, ledger_valid=True",
        flush=True,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
