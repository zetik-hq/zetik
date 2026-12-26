#!/usr/bin/env python3
# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).
"""Print from a real Odoo through zetik-edge to a TCP 9100 printer simulator.

`scripts/test-odoo-e2e.sh` installs the modules, starts the stack and runs this file. `Harness`
holds the connections and what every scenario needs; `SCENARIOS` runs in order after pairing.
To cover something new, write a function that takes the harness and add it to `SCENARIOS`.
A scenario leaves the record ids that a later scenario or `browser-checks.ts` opens in
`harness.records`.
"""

from __future__ import annotations

import copy
import hashlib
import hmac
import json
import os
import secrets
import subprocess
import time
import urllib.error
import urllib.request
import xmlrpc.client
from decimal import Decimal
from http.cookiejar import CookieJar
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]

ODOO_VERSION = os.environ.get("ZETIK_ODOO_VERSION", "18.0")
ODOO_URL = os.environ.get("ODOO_URL", "http://127.0.0.1:18069")
ODOO_DB = os.environ.get("ODOO_DB", "zetik_e2e")
ODOO_USER = os.environ.get("ODOO_USER", "admin")
ODOO_PASSWORD = os.environ.get("ODOO_PASSWORD", "admin")

EDGE_URL = os.environ.get("ZETIK_EDGE_URL", "http://127.0.0.1:14175")
EDGE_INTERNAL_URL = os.environ.get("ZETIK_EDGE_INTERNAL_URL", "http://zetik-edge:4175")
PRINTER_SIM_HTTP_URL = os.environ.get("PRINTER_SIM_HTTP_URL", "http://127.0.0.1:19101")
PRINTER_SIM_IP = os.environ.get("PRINTER_SIM_IP", "127.0.0.1")

MODULES = {"odoo_zetik_print", "odoo_zetik_print_delivery", "odoo_zetik_print_mrp"}
CATALOG = REPO_ROOT / "templates-catalog" / "logistics"
# No template of the catalog prints a weight from the scale. This one has the weight, quantity, and lot in barcodes.
TEMPLATES = {
    "gs1-a5-pallet": CATALOG,
    "parcel-shipping": CATALOG,
    "weigh-and-label": Path(__file__).resolve().parent,
}
# Printed by the rule for the carrier of the delivery, the rule for any carrier, and the rule for another carrier.
PARCEL_SSCCS = ("095212340000000013", "095212340000000037", "095212340000000044")
# Odoo 19 renamed the model behind a package and the groups field of a user.
PACKAGE_MODEL = "stock.package" if ODOO_VERSION == "19.0" else "stock.quant.package"
USER_GROUPS_FIELD = "group_ids" if ODOO_VERSION == "19.0" else "groups_id"
# Odoo 18 replaced a type of product with a checkbox on goods.
STORABLE = {"type": "product"} if ODOO_VERSION in ("16.0", "17.0") else {"type": "consu", "is_storable": True}


def skip(reason: str) -> None:
    """Say in the log why a scenario does not run on this version of Odoo."""
    print(f"    Skipped on Odoo {ODOO_VERSION}: {reason}", flush=True)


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


def fetch_json(url: str | urllib.request.Request) -> dict:
    with urllib.request.urlopen(url, timeout=10) as resp:
        return json.loads(resp.read().decode("utf-8"))


def compose(*args: str) -> str:
    """Run Docker Compose on the stack that `scripts/test-odoo-e2e.sh` started, and return its output."""
    return subprocess.run(["docker", "compose", *args], check=True, stdout=subprocess.PIPE, text=True).stdout


def sql(statement: str) -> list[str]:
    """Run SQL in the Odoo database, for what Odoo itself would refuse or hide. Returns one text per row."""
    psql = ("psql", "-U", "odoo", "-d", ODOO_DB, "-v", "ON_ERROR_STOP=1", "-qAt", "-c", statement)
    return compose("exec", "-T", "postgres", *psql).splitlines()


class Harness:
    """One paired Odoo and zetik-edge, with the calls that the scenarios share."""

    def __init__(self) -> None:
        self.edge = EdgeAdminClient(EDGE_URL)
        self.records: dict[str, int] = {}
        self._models = xmlrpc.client.ServerProxy(f"{ODOO_URL}/xmlrpc/2/object", allow_none=True)
        self._log_in(ODOO_USER, ODOO_PASSWORD)

    def _log_in(self, login: str, password: str) -> None:
        self.uid = xmlrpc.client.ServerProxy(f"{ODOO_URL}/xmlrpc/2/common").authenticate(
            ODOO_DB, login, password, {}
        )
        assert self.uid, f"Failed to authenticate {login} to Odoo over XML-RPC"
        self._password = password

    def execute(self, model: str, method: str, args: list, kwargs: dict | None = None):
        try:
            return self._models.execute_kw(ODOO_DB, self.uid, self._password, model, method, args, kwargs or {})
        except xmlrpc.client.Fault as fault:
            # Odoo cannot send None over XML-RPC; the action itself has succeeded.
            if "cannot marshal None" in fault.faultString:
                return None
            raise

    def click(self, model: str, method: str, record_ids: int | list[int], context: dict | None = None):
        """Call a button over JSON-RPC, which can carry the None values of the action it returns."""
        ids = [record_ids] if isinstance(record_ids, int) else record_ids
        call = [ODOO_DB, self.uid, self._password, model, method, [ids], {"context": context or {}}]
        body = {"jsonrpc": "2.0", "params": {"service": "object", "method": "execute_kw", "args": call}}
        reply = fetch_json(
            urllib.request.Request(
                f"{ODOO_URL}/jsonrpc",
                data=json.dumps(body).encode("utf-8"),
                headers={"Content-Type": "application/json"},
            )
        )
        assert "error" not in reply, f"{model}.{method} failed: {reply['error']['data']['message']}"
        # Odoo leaves the result out when the method returns None.
        return reply.get("result")

    def as_user(self, login: str, password: str) -> Harness:
        """The same stack through the login of another Odoo user."""
        other = copy.copy(self)
        other._log_in(login, password)
        return other

    def refused(self, model: str, method: str, args: list) -> str:
        """Make a call that Odoo must refuse, and return the reason."""
        try:
            result = self.execute(model, method, args)
        except xmlrpc.client.Fault as fault:
            return fault.faultString
        raise AssertionError(f"Odoo accepted {model}.{method} {args}: {result}")

    def ref(self, xml_id: str) -> int:
        module, name = xml_id.split(".")
        rows = self.execute(
            "ir.model.data",
            "search_read",
            [[("module", "=", module), ("name", "=", name)]],
            {"fields": ["res_id"]},
        )
        assert rows, f"XML ID {xml_id} not found"
        return rows[0]["res_id"]

    def labels(self) -> list[str]:
        """Every label that the printer simulator has received, oldest first."""
        return [label["payload"] for label in fetch_json(f"{PRINTER_SIM_HTTP_URL}/labels")["labels"]]

    def create_rule(self, name: str, model: str, trigger: str, template: str, mapping: dict, **extra) -> int:
        """`mapping` values are a static text, or a `(field_path, fallback)` pair."""
        rows = []
        for variable, value in mapping.items():
            path, fallback = value if isinstance(value, tuple) else (False, value)
            rows.append((0, 0, {"variable_name": variable, "field_path": path, "static_fallback": fallback}))
        model_ids = self.execute("ir.model", "search", [[("model", "=", model)]])
        assert model_ids, f"{model} ir.model not found"
        template_ids = self.execute("zetik.template", "search", [[("template_id", "=", f"tpl-{template}")]])
        assert template_ids, f"Template {template} was not synced from zetik-edge"
        return self.execute(
            "zetik.print.rule",
            "create",
            [
                {
                    "name": name,
                    "model_id": model_ids[0],
                    "trigger_event": trigger,
                    "granularity": "record",
                    "edge_node_id": self.records["node"],
                    "template_id": template_ids[0],
                    "default_pool_id": self.records["pool"],
                    "payload_format": "ZPL2",
                    "mapping_ids": rows,
                    **extra,
                }
            ],
        )

    def jobs(self, model: str, record_id: int) -> list[dict]:
        return self.execute(
            "zetik.print.job",
            "search_read",
            [[("res_model", "=", model), ("res_id", "=", record_id)]],
            {
                "fields": [
                    "status",
                    "error_message",
                    "ledger_ref",
                    "idempotency_key",
                    "is_reprint",
                    "reprint_reason",
                    "payload_json",
                ],
                "order": "id",
            },
        )

    def create_transfer(self, items: list[str], quantity: int = 1, **values) -> int:
        """An outgoing transfer of new products, with its quantities reserved."""
        out_type = self.execute(
            "stock.picking.type",
            "search_read",
            [[("code", "=", "outgoing")]],
            {"fields": ["default_location_src_id"], "limit": 1},
        )[0]
        route = {
            "location_id": out_type["default_location_src_id"][0],
            "location_dest_id": self.ref("stock.stock_location_customers"),
        }
        moves = []
        for item in items:
            product = self.execute("product.product", "create", [{"name": item, "type": "consu"}])
            move = {"product_id": product, "product_uom_qty": quantity, **route}
            if ODOO_VERSION != "19.0":
                # Required until Odoo 19 removed it.
                move["name"] = item
            moves.append((0, 0, move))
        picking = self.execute(
            "stock.picking", "create", [{"picking_type_id": out_type["id"], "move_ids": moves, **route, **values}]
        )
        self.execute("stock.picking", "action_confirm", [[picking]])
        self.execute("stock.picking", "action_assign", [[picking]])
        return picking

    def packed_lines(self, picking: int) -> dict[int, int | None]:
        """The package that each line of a transfer goes into, by line id."""
        lines = self.execute(
            "stock.move.line",
            "search_read",
            [[("picking_id", "=", picking)]],
            {"fields": ["result_package_id"], "order": "id"},
        )
        return {line["id"]: line["result_package_id"][0] if line["result_package_id"] else None for line in lines}

    def chatter(self, model: str, record_id: int) -> list[str]:
        messages = self.execute(
            "mail.message",
            "search_read",
            [[("model", "=", model), ("res_id", "=", record_id)]],
            {"fields": ["body"], "order": "id"},
        )
        return [message["body"] or "" for message in messages]


def check_installed_modules(h: Harness) -> None:
    modules = h.execute(
        "ir.module.module",
        "search_read",
        [[("name", "=like", "odoo_zetik_print%")]],
        {"fields": ["name", "state", "latest_version"]},
    )
    installed = {m["name"]: m["latest_version"] for m in modules if m["state"] == "installed"}
    assert set(installed) == MODULES, f"Expected {sorted(MODULES)} to be installed, got: {modules}"
    for name, version in installed.items():
        assert version.startswith(f"{ODOO_VERSION}."), f"{name} {version} was not packaged for Odoo {ODOO_VERSION}"


def configure_edge(h: Harness) -> str:
    """Create a printer pool and the templates, and return a one-time pairing key."""
    credentials = {"username": "e2e-admin", "password": "E2eStrongPassword!2026"}
    h.edge.request_json("POST", "/api/v1/auth/bootstrap", credentials)
    h.edge.request_json("POST", "/api/v1/auth/login", credentials)
    h.edge.request_json(
        "POST",
        "/api/v1/pools",
        {"id": "dock-pallet-pool", "name": "Dock 1 Pallet Pool", "failover_policy": "ACTIVE_STANDBY"},
    )
    h.edge.request_json(
        "POST",
        "/api/v1/pools/dock-pallet-pool/printers",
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
    for slug, folder in TEMPLATES.items():
        source = folder / f"{slug}.zetik.json"
        h.edge.request_json(
            "POST",
            "/api/v1/templates",
            {"id": f"tpl-{slug}", "slug": slug, "name": slug, "description": slug},
        )
        h.edge.request_json(
            "POST",
            f"/api/v1/templates/tpl-{slug}/commits",
            {
                "ir_payload": json.loads(source.read_text(encoding="utf-8")),
                "commit_message": "Import for the E2E run",
                "activate": True,
            },
        )
    _, response = h.edge.request_json(
        "POST",
        "/api/v1/auth/pairing-keys",
        {"name": "Odoo E2E Connector", "edge_url": EDGE_INTERNAL_URL, "ttl_seconds": 600},
    )
    assert response["pairing_key"].startswith("ztk_pair_"), "Unexpected pairing key format"
    return response["pairing_key"]


def pair(h: Harness) -> None:
    pairing_key = configure_edge(h)
    # The Zetik Administrator group implies Supervisor and Operator.
    admin_group = h.ref("odoo_zetik_print.group_zetik_admin")
    h.execute("res.users", "write", [[h.uid], {USER_GROUPS_FIELD: [(4, admin_group)]}])
    node_id = h.execute(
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
    h.execute("zetik.edge.node", "action_pair", [[node_id]])
    node = h.execute(
        "zetik.edge.node", "read", [[node_id]], {"fields": ["status", "pool_ids", "template_ids"]}
    )[0]
    assert node["status"] == "online", f"Expected edge node online, got: {node}"
    assert len(node["pool_ids"]) == 1, f"Expected the pool of zetik-edge, got: {node}"
    assert len(node["template_ids"]) == len(TEMPLATES), f"Expected the templates of zetik-edge, got: {node}"
    pool = h.execute("zetik.printer.pool", "read", [node["pool_ids"]], {"fields": ["health_status"]})[0]
    assert pool["health_status"] == "ready", f"Expected the simulator pool to be ready, got: {pool}"
    h.records.update(node=node_id, pool=pool["id"])


def sscc_pallet_label(h: Harness) -> None:
    """Put in Pack on a transfer prints the label of the new package."""
    h.records["pallet_rule"] = h.create_rule(
        "A5 GS1-128 Pallet Label (E2E)",
        PACKAGE_MODEL,
        "on_pack",
        "gs1-a5-pallet",
        {
            "shipper_name": "ZETIK INDUSTRIAL LOGISTICS",
            "ship_to": "CARREFOUR SUPPLY CHAIN LYON",
            "sscc": ("zetik_sscc", False),
            "content_gtin": "03760012345670",
            "batch_lot": "LOT-2026-E2E",
            "case_count": "48",
            "best_before_gs1": "271231",
        },
        sync_package_name=True,
    )
    picking = h.create_transfer(["E2E Pallet Item"])
    printed_before = len(h.labels())
    h.click("stock.picking", "action_put_in_pack", picking)
    (package_id,) = h.packed_lines(picking).values()
    assert package_id, "Expected Put in Pack to create a package"
    h.records["package"] = package_id

    package = h.execute(
        PACKAGE_MODEL, "read", [[package_id]], {"fields": ["name", "zetik_sscc", "zetik_print_job_count"]}
    )[0]
    sscc = package["zetik_sscc"]
    assert sscc and len(sscc) == 18 and sscc.isdigit(), f"Invalid allocated SSCC-18: {package}"
    assert package["name"] == sscc, f"Expected the package to be named after its SSCC, got: {package}"
    assert package["zetik_print_job_count"] == 1, f"Expected 1 print job, got: {package}"

    printed = h.labels()[printed_before:]
    assert len(printed) == 1, f"Expected 1 label on the simulator, got: {len(printed)}"
    assert printed[0].startswith("^XA") and printed[0].endswith("^XZ"), f"Invalid ZPL framing: {printed[0][:80]}"
    assert sscc in printed[0], f"SSCC-18 {sscc} is missing from the printed label"

    chatter = h.chatter(PACKAGE_MODEL, package_id)
    assert any("Zetik: Printed" in body and "bg-success" in body and sscc in body for body in chatter), (
        f"Expected a green confirmation badge in the package Chatter, found: {chatter}"
    )
    chatter = h.chatter("stock.picking", picking)
    assert any("Zetik: Printed" in body and sscc in body for body in chatter), (
        f"Expected a confirmation badge in the transfer Chatter, found: {chatter}"
    )


def package_labels(h: Harness, printed_before: int) -> list[int]:
    """The package of each label printed after the first `printed_before`, found by the SSCC in its barcode."""
    packages = h.execute(
        PACKAGE_MODEL, "search_read", [[("zetik_sscc", "!=", False)]], {"fields": ["zetik_sscc"]}
    )
    printed = [[p["id"] for p in packages if p["zetik_sscc"] in label] for label in h.labels()[printed_before:]]
    assert all(len(ids) == 1 for ids in printed), f"Expected the SSCC of 1 package on each label, got: {printed}"
    return [ids[0] for ids in printed]


def pack_from_the_moves_view(h: Harness) -> None:
    """Packing the selected lines of the Moves view prints one label for their package."""
    if ODOO_VERSION == "16.0":
        return skip("its Moves view has no Put in Pack button")
    picking = h.create_transfer(["E2E Moves Item 1", "E2E Moves Item 2"])
    first, second = h.packed_lines(picking)
    printed_before = len(h.labels())
    # Odoo 19 sets this context on the button of the view.
    h.click("stock.move.line", "action_put_in_pack", [first], {"force_move_lines": 1})
    lines = h.packed_lines(picking)
    assert lines[first] and not lines[second], f"Expected only the selected line in a package, got: {lines}"
    printed = package_labels(h, printed_before)
    assert printed == [lines[first]], f"Expected 1 label for package {lines[first]}, got: {printed}"


def pack_after_choosing_a_destination(h: Harness) -> None:
    """Lines with different destinations open a wizard of Odoo first: the label comes after its answer."""
    picking = h.create_transfer(["E2E Destination Item 1", "E2E Destination Item 2"])
    customers = h.ref("stock.stock_location_customers")
    dock = h.execute("stock.location", "create", [{"name": "E2E Customer Dock", "location_id": customers}])
    first, second = h.packed_lines(picking)
    h.execute("stock.move.line", "write", [[second], {"location_dest_id": dock}])
    if ODOO_VERSION == "16.0":
        # The wizard of Odoo 16 moves only the lines with a done quantity, and opens again without one.
        h.execute("stock.move.line", "write", [[first, second], {"qty_done": 1}])

    printed_before = len(h.labels())
    action = h.click("stock.picking", "action_put_in_pack", picking)
    assert action["res_model"] == "stock.package.destination", f"Expected the destination wizard, got: {action}"
    assert len(h.labels()) == printed_before, "Expected no label before the destination is chosen"
    # Before Odoo 19, the action also carries the lines and the transfer in its context.
    h.click("stock.package.destination", "action_done", action["res_id"], action.get("context"))
    lines = h.packed_lines(picking)
    assert lines[first] and lines[first] == lines[second], f"Expected 1 package for both lines, got: {lines}"
    printed = package_labels(h, printed_before)
    assert printed == [lines[first]], f"Expected 1 label for package {lines[first]}, got: {printed}"


def pack_with_the_odoo19_options(h: Harness) -> None:
    """Odoo 19 packs through its own wizard, into an existing package, and packs packages: one label per package."""
    if ODOO_VERSION != "19.0":
        return skip("Odoo 19 added these ways of packing")
    service = h.execute("product.product", "create", [{"name": "E2E Packing Carrier", "type": "service"}])
    values = {"name": "E2E Packing Carrier", "product_id": service, "delivery_type": "fixed"}
    carrier = h.execute("delivery.carrier", "create", [values])
    picking = h.create_transfer(["E2E Wizard Item 1", "E2E Wizard Item 2"], carrier_id=carrier)
    first, second = h.packed_lines(picking)

    def pack_with_wizard(line: int, **choice) -> None:
        # The carrier makes Odoo ask for the package first.
        action = h.click("stock.move.line", "action_put_in_pack", [line])
        assert action["res_model"] == "stock.put.in.pack", f"Expected the packing wizard, got: {action}"
        context = {"context": action["context"]}
        wizard = h.execute("stock.put.in.pack", "create", [choice], context)
        h.click("stock.put.in.pack", "action_put_in_pack", wizard, action["context"])

    printed_before = len(h.labels())
    pack_with_wizard(first)
    package = h.packed_lines(picking)[first]
    printed = package_labels(h, printed_before)
    assert package and printed == [package], f"Expected 1 label for package {package}, got: {printed}"

    # The package already has its label. A second one with the same SSCC is a controlled reprint.
    pack_with_wizard(second, result_package_id=package)
    assert h.packed_lines(picking)[second] == package, "Expected the second line in the existing package"
    printed = package_labels(h, printed_before)
    assert printed == [package], f"Expected no second label for package {package}, got: {printed}"

    # Everything is in packages: Put in Pack then packs the packages into a new one.
    picking = h.create_transfer(["E2E Nested Item"])
    h.click("stock.picking", "action_put_in_pack", picking)
    (inner,) = h.packed_lines(picking).values()
    printed_before = len(h.labels())
    h.click("stock.picking", "action_put_in_pack", picking)
    outer = h.execute(PACKAGE_MODEL, "read", [[inner]], {"fields": ["package_dest_id"]})[0]["package_dest_id"]
    printed = package_labels(h, printed_before)
    assert outer and printed == [outer[0]], f"Expected 1 label for the outer package {outer}, got: {printed}"

    # The Moves view can pack loose lines and packages together: Odoo then packs in two steps.
    picking = h.create_transfer(["E2E Mixed Item 1", "E2E Mixed Item 2"])
    first, second = h.packed_lines(picking)
    h.click("stock.move.line", "action_put_in_pack", [first], {"force_move_lines": 1})
    printed_before = len(h.labels())
    h.click("stock.move.line", "action_put_in_pack", [first, second], {"force_move_lines": 1})
    lines = h.packed_lines(picking)
    inner = h.execute(PACKAGE_MODEL, "read", [[lines[first]]], {"fields": ["package_dest_id"]})[0]
    assert inner["package_dest_id"][0] == lines[second], f"Expected package {inner} inside {lines[second]}"
    printed = package_labels(h, printed_before)
    assert printed == [lines[second]], f"Expected 1 label for package {lines[second]}, got: {printed}"


def reprint(h: Harness, job: int, note: str) -> None:
    values = {"job_id": job, "pool_id": h.records["pool"], "reason": "damaged_label", "note": note}
    wizard = h.execute("zetik.reprint.wizard", "create", [values])
    h.execute("zetik.reprint.wizard", "action_confirm_reprint", [[wizard]])


def controlled_reprint(h: Harness) -> None:
    package_id = h.records["package"]
    jobs = h.jobs(PACKAGE_MODEL, package_id)
    assert len(jobs) == 1 and jobs[0]["status"] == "completed", f"Unexpected initial job state: {jobs}"
    assert (jobs[0]["ledger_ref"] or "").startswith("sha512:"), f"Expected a sha512 ledger_ref, got: {jobs}"
    printed_before = len(h.labels())

    reprint(h, jobs[0]["id"], "Forklift tear at Dock 1 during the E2E run")

    reprints = [job for job in h.jobs(PACKAGE_MODEL, package_id) if job["is_reprint"]]
    assert len(reprints) == 1 and reprints[0]["status"] == "completed", f"Unexpected reprint jobs: {reprints}"
    assert ":reprint:1" in reprints[0]["idempotency_key"], f"Unexpected reprint key: {reprints}"
    assert "damaged" in (reprints[0]["reprint_reason"] or "").lower(), f"Unexpected reprint reason: {reprints}"
    assert (reprints[0]["ledger_ref"] or "").startswith("sha512:"), f"Expected a sha512 ledger_ref, got: {reprints}"

    sscc = h.execute(PACKAGE_MODEL, "read", [[package_id]], {"fields": ["zetik_sscc"]})[0]["zetik_sscc"]
    printed = h.labels()[printed_before:]
    assert len(printed) == 1 and sscc in printed[0], f"Expected 1 reprinted label with SSCC {sscc}, got: {printed}"
    chatter = h.chatter(PACKAGE_MODEL, package_id)
    assert any("Controlled Reprint" in body for body in chatter), (
        f"Expected a Controlled Reprint badge in the package Chatter, found: {chatter}"
    )


def validated_delivery(h: Harness) -> None:
    """Validating a delivery with a carrier prints one label for each rule that matches it."""
    carriers = []
    for name in ("E2E Carrier", "E2E Other Carrier"):
        service = h.execute("product.product", "create", [{"name": name, "type": "service"}])
        # Odoo ships through a carrier with a fixed price on validation, as it does through a carrier API.
        values = {"name": name, "product_id": service, "delivery_type": "fixed"}
        carriers.append(h.execute("delivery.carrier", "create", [values]))
    carrier, other_carrier = carriers

    parcel = {
        "carrier": ("carrier_id.name", False),
        "recipient": ("partner_id.name", False),
        "address": ("partner_id.street", False),
        "postal_code": ("partner_id.zip", False),
        "gtin": "09521234543213",
        "parcel_seq": "1/1",
    }
    # Text is printed as graphics: the SSCC in the barcode tells which rule printed a label.
    carrier_sscc, any_carrier_sscc, other_carrier_sscc = PARCEL_SSCCS
    for name, sscc, extra in (
        ("Carrier", carrier_sscc, {"carrier_ids": [(6, 0, [carrier])], "auto_print_a4_delivery_slip": True}),
        ("Any carrier", any_carrier_sscc, {}),
        ("Other carrier", other_carrier_sscc, {"carrier_ids": [(6, 0, [other_carrier])]}),
    ):
        h.records[f"parcel_rule_{sscc}"] = h.create_rule(
            f"{name} parcel label on delivery validation (E2E)",
            "stock.picking",
            "on_validate",
            "parcel-shipping",
            {**parcel, "sscc": sscc},
            **extra,
        )

    customer = h.execute(
        "res.partner",
        "create",
        [{"name": "E2E Delivery Customer", "street": "1 Example Street", "zip": "00000", "city": "Exampletown"}],
    )
    picking = h.create_transfer(["E2E Parcel Item"], quantity=2, partner_id=customer, carrier_id=carrier)
    h.records["delivery"] = picking
    printed_before = len(h.labels())
    result = h.click("stock.picking", "button_validate", picking)
    if ODOO_VERSION == "16.0":
        # Without done quantities, Odoo 16 first asks whether to ship everything that is reserved.
        assert result["res_model"] == "stock.immediate.transfer", f"Expected the wizard of Odoo 16, got: {result}"
        assert len(h.labels()) == printed_before, "Expected no label before the delivery is done"
        context = result["context"]
        wizard = h.execute("stock.immediate.transfer", "create", [{}], {"context": context})
        result = h.click("stock.immediate.transfer", "process", wizard, context)

    state = h.execute("stock.picking", "read", [[picking]], {"fields": ["state"]})[0]["state"]
    assert state == "done", f"Expected the delivery to be done, got: {state} ({result})"
    assert any("Shipment sent to carrier" in body for body in h.chatter("stock.picking", picking)), (
        "Expected Odoo to send the shipment to the carrier"
    )
    printed = parcel_labels(h, printed_before)
    assert printed == [carrier_sscc, any_carrier_sscc], f"Expected 1 label for each matching rule, got: {printed}"
    assert result is True, f"Expected no A4 slip or other action on validation, got: {result}"

    jobs = h.jobs("stock.picking", picking)
    assert [job["status"] for job in jobs] == ["completed"] * 2, f"Unexpected delivery print jobs: {jobs}"
    sent = [item["variables"] for job in jobs for item in json.loads(job["payload_json"])]
    expected = {
        "carrier": "E2E Carrier",
        "recipient": "E2E Delivery Customer",
        "address": "1 Example Street",
        "postal_code": "00000",
        "gtin": "09521234543213",
        "parcel_seq": "1/1",
    }
    assert sent == [{**expected, "sscc": sscc} for sscc in (carrier_sscc, any_carrier_sscc)], (
        f"Expected {expected} on each label, got: {sent}"
    )


def parcel_labels(h: Harness, printed_before: int) -> list[str]:
    """The parcel SSCC of each label printed after the first `printed_before`, in rule order."""
    printed = [[sscc for sscc in PARCEL_SSCCS if sscc in label] for label in h.labels()[printed_before:]]
    assert all(len(codes) == 1 for codes in printed), f"Expected 1 parcel SSCC on each label, got: {printed}"
    return sorted((codes[0] for codes in printed), key=PARCEL_SSCCS.index)


def manual_delivery_print(h: Harness) -> None:
    """The print button prints the same labels, and returns the A4 slip only when a rule asks for it."""
    # Without a layout, Odoo first shows an administrator the wizard that chooses one.
    layout = {"external_report_layout_id": h.ref("web.external_layout_standard")}
    company = h.execute("res.users", "read", [[h.uid]], {"fields": ["company_id"]})[0]["company_id"][0]
    h.execute("res.company", "write", [[company], layout])

    picking = h.records["delivery"]
    carrier_sscc, any_carrier_sscc, _ = PARCEL_SSCCS
    printed_before = len(h.labels())
    action = h.click("stock.picking", "action_zetik_print", picking)
    assert isinstance(action, dict) and action.get("report_name") == "stock.report_deliveryslip", (
        f"Expected the A4 delivery slip of Odoo, got: {action}"
    )
    printed = parcel_labels(h, printed_before)
    assert printed == [carrier_sscc, any_carrier_sscc], f"Expected 1 label for each matching rule, got: {printed}"

    rule = h.records[f"parcel_rule_{carrier_sscc}"]
    h.execute("zetik.print.rule", "write", [[rule], {"auto_print_a4_delivery_slip": False}])
    printed_before = len(h.labels())
    action = h.click("stock.picking", "action_zetik_print", picking)
    assert action is True, f"Expected no A4 slip with the option off, got: {action}"
    printed = parcel_labels(h, printed_before)
    assert printed == [carrier_sscc, any_carrier_sscc], f"Expected 1 label for each matching rule, got: {printed}"


def duplicates_are_refused(h: Harness) -> None:
    """The database holds the unique constraints of pools, templates and SSCC codes."""
    for model, field, message in (
        ("zetik.printer.pool", "pool_id", "A Printer Pool ID must be unique per Edge Node."),
        ("zetik.template", "template_id", "A Template ID must be unique per Edge Node."),
    ):
        existing = h.execute(
            model, "search_read", [[("edge_node_id", "=", h.records["node"])]], {"fields": [field], "limit": 1}
        )[0]
        values = {"name": "Duplicate", "edge_node_id": h.records["node"], field: existing[field]}
        reason = h.refused(model, "create", [values])
        assert message in reason, f"Unexpected refusal of a duplicate {model}: {reason}"

    # A package belongs to the company of the stock that it holds.
    product = h.execute("product.product", "create", [{"name": "E2E Packed Item", **STORABLE}])
    location = h.execute("stock.warehouse", "search_read", [[]], {"fields": ["lot_stock_id"], "limit": 1})[0]
    packages = []
    for name in ("PACK-E2E-SSCC-1", "PACK-E2E-SSCC-2"):
        package = h.execute(PACKAGE_MODEL, "create", [{"name": name}])
        quant = h.execute(
            "stock.quant",
            "create",
            [
                {
                    "product_id": product,
                    "location_id": location["lot_stock_id"][0],
                    "package_id": package,
                    "inventory_quantity": 1,
                }
            ],
            {"context": {"inventory_mode": True}},
        )
        h.execute("stock.quant", "action_apply_inventory", [[quant]])
        packages.append(package)
    companies = h.execute(PACKAGE_MODEL, "read", [packages], {"fields": ["company_id"]})
    assert all(package["company_id"] for package in companies), f"Expected packages of a company, got: {companies}"
    sscc = {"zetik_sscc": "095212340000000020"}
    h.execute(PACKAGE_MODEL, "write", [packages[:1], sscc])
    reason = h.refused(PACKAGE_MODEL, "write", [packages[1:], sscc])
    assert "A GS1 SSCC-18 code must be unique per company." in reason, f"Unexpected refusal of a duplicate SSCC: {reason}"


def operator_rights(h: Harness) -> None:
    """A warehouse worker whose only Zetik group is Operator prints, and cannot edit a rule."""
    login, password = "e2e-operator", secrets.token_urlsafe(16)
    groups = [h.ref("odoo_zetik_print.group_zetik_operator"), h.ref("stock.group_stock_user")]
    values = {
        "name": "E2E Operator",
        "login": login,
        "password": password,
        # Until Odoo 18, only a user with an email address can write in the Chatter.
        "email": "operator@example.com",
        USER_GROUPS_FIELD: [(6, 0, groups)],
    }
    user = h.execute("res.users", "create", [values])
    h.records["operator"] = user
    operator = h.as_user(login, password)
    for group, expected in (("operator", True), ("supervisor", False), ("admin", False)):
        xml_id = f"odoo_zetik_print.group_zetik_{group}"
        # Until Odoo 17, the method takes no user and answers for the one who calls it.
        arguments = [xml_id] if ODOO_VERSION in ("16.0", "17.0") else [[user], xml_id]
        assert operator.execute("res.users", "has_group", arguments) is expected, f"Unexpected {xml_id}"

    package = h.execute(PACKAGE_MODEL, "create", [{"name": "PACK-E2E-OPERATOR"}])
    printed_before = len(h.labels())
    operator.execute(PACKAGE_MODEL, "action_zetik_print", [[package]])
    jobs = operator.jobs(PACKAGE_MODEL, package)
    assert len(jobs) == 1 and jobs[0]["status"] == "completed", f"Unexpected operator print jobs: {jobs}"
    assert len(h.labels()) == printed_before + 1, "Expected 1 label printed by the operator"

    rule = h.records["pallet_rule"]
    name = operator.execute("zetik.print.rule", "read", [[rule]], {"fields": ["name"]})[0]["name"]
    reason = operator.refused("zetik.print.rule", "write", [[rule], {"name": "Edited by the operator"}])
    assert "not allowed to modify" in reason, f"Expected an access error, got: {reason}"
    assert h.execute("zetik.print.rule", "read", [[rule]], {"fields": ["name"]})[0]["name"] == name


def signed_webhook(h: Harness) -> None:
    """Odoo accepts a signed pool event and notifies the Zetik users."""
    node = h.execute(
        "zetik.edge.node", "read", [[h.records["node"]]], {"fields": ["node_id", "webhook_secret"]}
    )[0]
    pool = h.execute(
        "zetik.printer.pool", "read", [[h.records["pool"]]], {"fields": ["pool_id", "health_status"]}
    )[0]
    timestamp = int(time.time())
    body = json.dumps(
        {
            "event_id": "evt-e2e-1",
            "event_type": "pool_state",
            "node_id": node["node_id"],
            "timestamp_unix": timestamp,
            "data": {"type": "pool_state", "pool_id": pool["pool_id"], "state": pool["health_status"]},
        }
    ).encode("utf-8")
    signature = hmac.new(node["webhook_secret"].encode("utf-8"), f"{timestamp}.".encode() + body, hashlib.sha256)
    request = urllib.request.Request(
        f"{ODOO_URL}/zetik/webhook/event",
        data=body,
        headers={
            "Content-Type": "application/json",
            "X-Zetik-Timestamp": str(timestamp),
            "X-Zetik-Signature-256": f"sha256={signature.hexdigest()}",
        },
    )
    answer = fetch_json(request)
    assert answer["status"] == "ok" and answer["updated"]["pool_updated"], f"Unexpected webhook answer: {answer}"


def create_work_order(
    h: Harness, name: str, uom: int | None = None, quantity: int = 24, tracking: str = "lot"
) -> dict[str, int]:
    """Confirm a manufacturing order with one work order on the packing line, for a new tracked product."""
    values = {"name": name, **STORABLE, "tracking": tracking}
    in_uom = {"product_uom_id": uom} if uom else {}
    if uom:
        values["uom_id"] = uom
        if ODOO_VERSION != "19.0":
            # The purchase unit, which Odoo 19 removed, must be of the same category.
            values["uom_po_id"] = uom
    product = h.execute("product.product", "create", [values])
    component = h.execute("product.product", "create", [{"name": f"{name} component", "type": "consu"}])
    product_template = h.execute("product.product", "read", [[product]], {"fields": ["product_tmpl_id"]})[0]
    bom = h.execute(
        "mrp.bom",
        "create",
        [
            {
                "product_tmpl_id": product_template["product_tmpl_id"][0],
                "product_qty": 1,
                "bom_line_ids": [(0, 0, {"product_id": component, "product_qty": 0.5})],
                "operation_ids": [
                    (0, 0, {"name": "Weigh and label", "workcenter_id": h.records["workcenter"]})
                ],
                **in_uom,
            }
        ],
    )
    values = {"product_id": product, "product_qty": quantity, "bom_id": bom, **in_uom}
    production = h.execute("mrp.production", "create", [values])
    h.execute("mrp.production", "action_confirm", [[production]])
    workorders = h.execute("mrp.workorder", "search", [[("production_id", "=", production)]])
    assert len(workorders) == 1, f"Expected 1 work order, got: {workorders}"
    return {"product": product, "production": production, "workorder": workorders[0]}


def weigh_and_label(h: Harness, order: dict[str, int], **choices) -> dict:
    """Weigh and print as the panel does, and return the variables of the 1 label that comes out."""
    printed_before = len(h.labels())
    jobs_before = len(h.jobs("mrp.workorder", order["workorder"]))
    result = h.execute("mrp.workorder", "action_zetik_weigh_and_label", [[order["workorder"]]], choices)
    assert result["ok"], f"Weigh and label failed: {result}"
    jobs = h.jobs("mrp.workorder", order["workorder"])[jobs_before:]
    assert [job["status"] for job in jobs] == ["completed"], f"Expected 1 completed job, got: {jobs}"
    (item,) = json.loads(jobs[0]["payload_json"])
    sent = item["variables"]
    printed = h.labels()[printed_before:]
    assert len(printed) == 1, f"Expected 1 label, got: {len(printed)}"
    for barcode in (
        f"^FDNET {sent['net_weight_kg']} kg^FS",
        f"^FDQTY {sent['produced_qty']} {sent['produced_uom']}^FS",
        f"^FDLOT {sent['lot_name']}^FS",
    ):
        assert barcode in printed[0], f"Expected the barcode {barcode} on the label, got: {printed[0]}"
    return sent


def linked_lots(h: Harness, order: dict[str, int]) -> list[str]:
    """The lots or serial numbers that Odoo shows on a manufacturing order, by name."""
    field = "lot_producing_ids" if ODOO_VERSION == "19.0" else "lot_producing_id"
    production = h.execute("mrp.production", "read", [[order["production"]]], {"fields": [field]})[0]
    ids = production[field] if ODOO_VERSION == "19.0" else (production[field] or [])[:1]
    lots = h.execute("stock.lot", "read", [ids], {"fields": ["name", "product_id"]})
    assert all(lot["product_id"][0] == order["product"] for lot in lots), f"Unexpected product: {lots}"
    return sorted(lot["name"] for lot in lots)


def work_order(h: Harness) -> None:
    """Leave a print rule and a work order on a work center with a scale, for the weigh-and-label panel."""
    settings = h.execute("res.config.settings", "create", [{"group_mrp_routings": True}])
    h.execute("res.config.settings", "execute", [[settings]])
    h.records["workcenter"] = h.execute(
        "mrp.workcenter",
        "create",
        [
            {
                "name": "E2E Packing Line",
                "zetik_default_pool_id": h.records["pool"],
                "zetik_scale_id": "demo-scale-line-a",
            }
        ],
    )
    h.create_rule("Weigh and label (E2E)", "mrp.workorder", "workorder_step", "weigh-and-label", {})
    # In grams, because the panel asks for kilograms.
    panel_order = create_work_order(h, "E2E Cheese by the gram", h.ref("uom.product_uom_gram"))
    h.records["workorder"] = panel_order["workorder"]


def create_pack_unit(h: Harness) -> int:
    """A unit of weight that Odoo does not ship: a pack of 500 g."""
    values: dict[str, object] = {"name": "Pack of 500 g"}
    if ODOO_VERSION == "19.0":
        values.update(relative_uom_id=h.ref("uom.product_uom_gram"), relative_factor=500)
    else:
        # Odoo counts how many of the unit make 1 kg.
        values.update(category_id=h.ref("uom.product_uom_categ_kgm"), uom_type="smaller", factor=2)
    return h.execute("uom.uom", "create", [values])


def weigh_products_sold_by_weight(h: Harness) -> None:
    """The label and the manufacturing order carry the weight of the scale, in the unit of the product."""
    pack = create_pack_unit(h)
    pound = h.ref("uom.product_uom_lb")
    # An administrator turns the pound on first: Odoo 19 hides it.
    h.execute("uom.uom", "write", [[pound], {"active": True}])
    for name, uom, unit, kg_per_unit in (
        ("Kilogram", h.ref("uom.product_uom_kgm"), "kg", Decimal("1")),
        ("Gram", h.ref("uom.product_uom_gram"), "g", Decimal("0.001")),
        ("Pound", pound, "lb", Decimal("0.45359237")),
        ("Pack", pack, "Pack of 500 g", Decimal("0.5")),
    ):
        order = create_work_order(h, f"E2E {name}", uom)
        reading = h.execute("mrp.workorder", "action_zetik_read_scale", [[order["workorder"]]])
        assert reading["ok"] and reading["weight_mg"] > 0, f"Unexpected scale reading: {reading}"
        weight_kg = Decimal(reading["weight_mg"]) / 1_000_000
        lot = f"LOT-E2E-{name.upper()}"
        sent = weigh_and_label(h, order, lot_name=lot)
        facts = {key: sent[key] for key in ("weight_source", "net_weight_mg", "produced_uom", "lot_name")}
        assert facts == {
            "weight_source": "scale",
            "net_weight_mg": str(reading["weight_mg"]),
            "produced_uom": unit,
            "lot_name": lot,
        }, f"Expected the weight of the scale {reading} on the label in {unit}, got: {sent}"
        assert Decimal(sent["net_weight_kg"]) == weight_kg, f"Expected {weight_kg} kg on the label, got: {sent}"
        expected = weight_kg / kg_per_unit
        # Odoo rounds its pound: 453.592 g on 19.0 and 1/2.20462 kg before, less than 2 parts per million away.
        tolerance = Decimal("0.000002") if unit == "lb" else 0
        assert abs(Decimal(sent["produced_qty"]) - expected) <= expected * tolerance, (
            f"Expected {expected} {unit} on the label, got: {sent}"
        )
        production = h.execute("mrp.production", "read", [[order["production"]]], {"fields": ["qty_producing"]})[0]
        assert round(production["qty_producing"], 2) == float(round(expected, 2)), (
            f"Expected {expected} {unit} on the manufacturing order, got: {production}"
        )
        assert linked_lots(h, order) == [lot], f"Expected lot {lot} on the manufacturing order of {name}"

        manual = weigh_and_label(h, order, manual_weight="250")
        assert manual["weight_source"] == "manual" and manual["lot_name"] == lot, f"Unexpected label: {manual}"
        expected_mg = 250 * kg_per_unit * 1_000_000
        assert abs(Decimal(manual["net_weight_mg"]) - expected_mg) <= expected_mg * tolerance, (
            f"Expected 250 {unit}, {expected_mg} mg, got: {manual}"
        )
        assert abs(Decimal(manual["produced_qty"]) - 250) <= 250 * tolerance, (
            f"Expected 250 {unit} on the label, got: {manual}"
        )


def weigh_products_sold_by_unit(h: Harness) -> None:
    """The label counts units, and each name typed by the operator ends up on the manufacturing order."""
    order = create_work_order(h, "E2E Granola 500 g")
    h.execute("mrp.workorder", "write", [[order["workorder"]], {"qty_producing": 3}])
    sent = weigh_and_label(h, order, lot_name="LOT-E2E-1")
    assert (Decimal(sent["produced_qty"]), sent["produced_uom"]) == (3, "Units"), f"Expected 3 units, got: {sent}"
    assert sent["weight_source"] == "scale" and sent["lot_name"] == "LOT-E2E-1", f"Unexpected label: {sent}"
    assert linked_lots(h, order) == ["LOT-E2E-1"], "Expected the new lot on the manufacturing order"

    # Without a name, the operator goes on with the lot of the order. Another name replaces it: an order makes 1 lot.
    assert weigh_and_label(h, order)["lot_name"] == "LOT-E2E-1", "Expected the lot of the order on the second label"
    assert weigh_and_label(h, order, lot_name="LOT-E2E-2")["lot_name"] == "LOT-E2E-2"
    assert linked_lots(h, order) == ["LOT-E2E-2"], "Expected the second lot instead of the first"

    serials = create_work_order(h, "E2E Scale", quantity=3, tracking="serial")
    for name in ("SN-E2E-2", "SN-E2E-1"):
        sent = weigh_and_label(h, serials, lot_name=name)
        assert (sent["lot_name"], Decimal(sent["produced_qty"])) == (name, 1), f"Expected 1 unit {name}, got: {sent}"
    # Until Odoo 18, an order makes 1 serial number. Odoo 19 makes them all on the same order.
    expected = ["SN-E2E-1", "SN-E2E-2"] if ODOO_VERSION == "19.0" else ["SN-E2E-1"]
    assert linked_lots(h, serials) == expected, f"Expected the serial numbers {expected} on the manufacturing order"
    if ODOO_VERSION == "19.0":
        # What the order form of Odoo sets once it lists 2 serial numbers.
        h.execute("mrp.production", "write", [[serials["production"]], {"qty_producing": 2}])
    sent = weigh_and_label(h, serials)
    assert (sent["lot_name"], Decimal(sent["produced_qty"])) == ("SN-E2E-1", 1), (
        f"Expected 1 unit with the last serial number, got: {sent}"
    )


def set_core_version(version: str) -> None:
    sql(f"UPDATE ir_module_module SET latest_version = '{version}' WHERE name = 'odoo_zetik_print'")


def write_package_names_as_odoo18(version: str, model_row_renamed: bool) -> None:
    """Give the package rules and jobs the names that the core module writes on Odoo 18.

    The upgrade of Odoo itself may have renamed the row of the package model already
    (`model_row_renamed`). If not, the old row is still there beside the new one, and Odoo deletes it
    at the end of the module update, with every rule that still points to it.
    """
    if model_row_renamed:
        sql("UPDATE zetik_print_rule SET model_name = 'stock.quant.package' WHERE model_name = 'stock.package'")
    else:
        sql(
            """
            WITH old_model AS (
                INSERT INTO ir_model (model, name, "order", state)
                SELECT 'stock.quant.package', name, "order", state FROM ir_model WHERE model = 'stock.package'
                RETURNING id
            ), xml_id AS (
                INSERT INTO ir_model_data (module, name, model, res_id, noupdate)
                SELECT 'odoo_zetik_print', 'model_stock_quant_package', 'ir.model', id, false FROM old_model
            )
            UPDATE zetik_print_rule SET model_id = old_model.id, model_name = 'stock.quant.package'
            FROM old_model WHERE model_name = 'stock.package'
            """
        )
    sql(
        """
        UPDATE zetik_print_job SET res_model = 'stock.quant.package',
            idempotency_key = replace(idempotency_key, ':stock.package:', ':stock.quant.package:')
        WHERE res_model = 'stock.package'
        """
    )
    set_core_version(version)


def update_core_module() -> None:
    """Update the core module as an administrator does, with Odoo stopped, then start Odoo again."""
    current = sql("SELECT latest_version FROM ir_module_module WHERE name = 'odoo_zetik_print_delivery'")[0]
    compose("stop", "odoo")
    options = ("--database", ODOO_DB, "--stop-after-init", "--log-level=warn")
    compose("run", "--rm", "--no-deps", "odoo", "odoo", "-u", "odoo_zetik_print", *options)
    compose("up", "-d", "odoo")
    wait_for_http_ok(f"{ODOO_URL}/web/health", "Odoo after the update")
    version, state = sql("SELECT latest_version, state FROM ir_module_module WHERE name = 'odoo_zetik_print'")[0].split("|")
    assert (version, state) == (current, "installed"), f"Expected the core module at {current}, got: {version} {state}"


def rules_and_jobs() -> dict[str, list[dict]]:
    """Every stored value of the rules and jobs."""
    return {
        table: [json.loads(row) for row in sql(f"SELECT to_jsonb(t) FROM {table} t ORDER BY id")]
        for table in ("zetik_print_rule", "zetik_print_job")
    }


def upgrade_from_odoo18(h: Harness) -> None:
    """The first update on Odoo 19 moves the rules and jobs of packages to the new package model."""
    if ODOO_VERSION != "19.0":
        return skip("Odoo 19 renamed the package model")
    before = rules_and_jobs()
    package = h.records["package"]
    past_jobs = [job["id"] for job in h.jobs(PACKAGE_MODEL, package)]
    assert len(past_jobs) == 2, f"Expected a print and its reprint, got: {past_jobs}"

    # 18.0.1.0.0 was published without this move, and so was 19.0.1.0.0, which does not start.
    for version, model_row_renamed in (("18.0.1.0.1", False), ("18.0.1.0.0", True), ("19.0.1.0.0", False)):
        write_package_names_as_odoo18(version, model_row_renamed)
        # The keys of past jobs are history: a retry must send the key that zetik-edge already knows.
        keys = [job["idempotency_key"] for job in rules_and_jobs()["zetik_print_job"]]
        assert any(":stock.quant.package:" in key for key in keys), f"Expected keys as Odoo 18 writes them: {keys}"
        update_core_module()
        moved = rules_and_jobs()
        for job, key in zip(before["zetik_print_job"], keys, strict=True):
            job["idempotency_key"] = key
        assert moved == before, f"Unexpected rules or jobs after the update from {version}: {moved}"

    update_core_module()
    assert rules_and_jobs() == before, "Expected a second update to change nothing"
    set_core_version("18.0.1.0.1")
    update_core_module()
    assert rules_and_jobs() == before, "Expected the script to change nothing when it runs again"

    action = h.click(PACKAGE_MODEL, "action_view_zetik_print_jobs", package)
    opened = h.execute(action["res_model"], "search", [action["domain"]], {"order": "id"})
    assert opened == past_jobs, f"Expected the past jobs {past_jobs} behind the package button, got: {opened}"
    reprint(h, past_jobs[0], "The count of reprints goes on after the upgrade")
    last = h.jobs(PACKAGE_MODEL, package)[-1]
    assert last["status"] == "completed" and ":reprint:2" in last["idempotency_key"], f"Unexpected: {last}"

    picking = h.create_transfer(["E2E Upgraded Item"])
    printed_before = len(h.labels())
    h.click("stock.picking", "action_put_in_pack", picking)
    printed = package_labels(h, printed_before)
    assert printed == list(h.packed_lines(picking).values()), f"Expected 1 label from the moved rule, got: {printed}"


def ledger_integrity(h: Harness) -> None:
    """Last: every label printed so far must be in a valid ledger."""
    _, ledger = h.edge.request_json("GET", "/api/v1/ledger/verify")
    assert ledger.get("valid") is True, f"Ledger verification failed: {ledger}"
    printed = len(h.labels())
    assert ledger.get("total_entries", 0) >= printed, f"Expected >= {printed} ledger entries, got: {ledger}"


SCENARIOS = (
    sscc_pallet_label,
    controlled_reprint,
    pack_from_the_moves_view,
    pack_after_choosing_a_destination,
    pack_with_the_odoo19_options,
    validated_delivery,
    manual_delivery_print,
    duplicates_are_refused,
    operator_rights,
    signed_webhook,
    work_order,
    weigh_products_sold_by_weight,
    weigh_products_sold_by_unit,
    upgrade_from_odoo18,
    ledger_integrity,
)


def main() -> int:
    wait_for_http_ok(f"{EDGE_URL}/healthz", "zetik-edge")
    wait_for_http_ok(f"{PRINTER_SIM_HTTP_URL}/healthz", "printer-sim")
    wait_for_http_ok(f"{ODOO_URL}/web/health", "Odoo")

    harness = Harness()
    for step in (check_installed_modules, pair, *SCENARIOS):
        print(f"--> {step.__name__}", flush=True)
        step(harness)

    records_path = os.environ.get("ZETIK_E2E_RECORDS")
    if records_path:
        Path(records_path).write_text(json.dumps(harness.records), encoding="utf-8")
    print(f"Odoo {ODOO_VERSION} scenarios passed, {len(harness.labels())} labels printed", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
