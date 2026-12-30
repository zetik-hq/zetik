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
import shutil
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import xmlrpc.client
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from decimal import Decimal
from http.cookiejar import CookieJar
from pathlib import Path
from xml.etree import ElementTree

REPO_ROOT = Path(__file__).resolve().parents[2]

ODOO_VERSION = os.environ.get("ZETIK_ODOO_VERSION", "18.0")
ODOO_MAJOR = int(ODOO_VERSION.split(".")[0])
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
# What zetik-edge-setup creates.
SETUP_TEMPLATE = "parcel-shipping"
SETUP_PRINTER = "/api/v1/pools/pool-parcel-labels/printers/printer-parcel-labels"
# A pallet label for a transfer: printed in each language other than ZPL, and by each step of the routing order.
TRANSFER_SSCC = "095212340000000051"
TRANSFER_LABEL = {
    "shipper_name": "ZETIK E2E",
    "ship_to": ("name", False),
    "sscc": TRANSFER_SSCC,
    "content_gtin": "03760012345670",
    "batch_lot": "LOT-2026-E2E",
    "case_count": "48",
    "best_before_gs1": "271231",
}
# The label of a package, with the SSCC that zetik-edge gives to it.
PALLET_LABEL = {
    "shipper_name": "ZETIK INDUSTRIAL LOGISTICS",
    "ship_to": "CARREFOUR SUPPLY CHAIN LYON",
    "sscc": ("zetik_sscc", False),
    "content_gtin": "03760012345670",
    "batch_lot": "LOT-2026-E2E",
    "case_count": "48",
    "best_before_gs1": "271231",
}
# The label of a delivery to a customer. Each rule adds its own `sscc`.
PARCEL_LABEL = {
    "carrier": ("carrier_id.name", False),
    "recipient": ("partner_id.name", False),
    "address": ("partner_id.street", False),
    "postal_code": ("partner_id.zip", False),
    "gtin": "09521234543213",
    "parcel_seq": "1/1",
}
# Printed by the rule for the carrier of the delivery, the rule for any carrier, and the rule for another carrier.
PARCEL_SSCCS = ("095212340000000013", "095212340000000037", "095212340000000044")
# Odoo 19 renamed the model behind a package and the groups field of a user.
PACKAGE_MODEL = "stock.package" if ODOO_MAJOR >= 19 else "stock.quant.package"
USER_GROUPS_FIELD = "group_ids" if ODOO_MAJOR >= 19 else "groups_id"
# Odoo 20 renamed the unit of a manufacturing order and of its bill of materials.
UNIT_FIELD = "uom_id" if ODOO_MAJOR >= 20 else "product_uom_id"
# Odoo 18 replaced a type of product with a checkbox on goods.
STORABLE = {"type": "product"} if ODOO_MAJOR < 18 else {"type": "consu", "is_storable": True}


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
        self.login, self.password = login, password

    def execute(self, model: str, method: str, args: list, kwargs: dict | None = None):
        try:
            return self._models.execute_kw(ODOO_DB, self.uid, self.password, model, method, args, kwargs or {})
        except xmlrpc.client.Fault as fault:
            # Odoo cannot send None over XML-RPC; the action itself has succeeded.
            if "cannot marshal None" in fault.faultString:
                return None
            raise

    def click(self, model: str, method: str, record_ids: int | list[int], context: dict | None = None):
        """Call a button over JSON-RPC, which can carry the None values of the action it returns."""
        ids = [record_ids] if isinstance(record_ids, int) else record_ids
        call = [ODOO_DB, self.uid, self.password, model, method, [ids], {"context": context or {}}]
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
        """`mapping` values are a static text, a `(field_path, fallback)` pair, or the values of a mapping row."""
        rows = []
        for variable, value in mapping.items():
            if not isinstance(value, dict):
                path, fallback = value if isinstance(value, tuple) else (False, value)
                value = {"field_path": path, "static_fallback": fallback}
            rows.append((0, 0, {"variable_name": variable, **value}))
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
                    "next_step",
                    "total_labels",
                    "res_id",
                    "ledger_ref",
                    "idempotency_key",
                    "is_reprint",
                    "reprint_reason",
                    "reprint_note",
                    "requested_by_id",
                    "remote_job_id",
                    "payload_json",
                    "routing_level",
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
            if ODOO_MAJOR < 19:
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


def run_edge_setup(h: Harness) -> None:
    """Create the printer, its pool, and the parcel template with the script that ships with zetik-edge."""
    _, issued = h.edge.request_json("POST", "/api/v1/auth/keys", {"name": "E2E setup", "scope": "admin"})
    environment = {**os.environ, "ZETIK_EDGE_URL": EDGE_URL, "ZETIK_ADMIN_KEY": issued["api_key"]}
    with tempfile.TemporaryDirectory() as folder:
        # The layout of a release archive: the template is next to the script.
        setup = Path(folder) / "zetik-edge-setup"
        shutil.copy2(REPO_ROOT / "packaging" / "scripts" / "zetik-edge-setup.sh", setup)
        shutil.copy2(CATALOG / f"{SETUP_TEMPLATE}.zetik.json", folder)
        # `pair` counts the pools and the templates, so it sees what a second run would duplicate.
        for _ in range(2):
            subprocess.run([str(setup), PRINTER_SIM_IP], env=environment, check=True)


def configure_edge(h: Harness) -> str:
    """Create a printer pool and the templates, and return a one-time pairing key."""
    credentials = {"username": "e2e-admin", "password": "E2eStrongPassword!2026"}
    h.edge.request_json("POST", "/api/v1/auth/bootstrap", credentials)
    h.edge.request_json("POST", "/api/v1/auth/login", credentials)
    run_edge_setup(h)
    for slug, folder in TEMPLATES.items():
        if slug == SETUP_TEMPLATE:
            continue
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


@contextmanager
def unreachable_edge(h: Harness):
    """Odoo calls a port where nothing listens."""
    node = h.records["node"]
    address = h.execute("zetik.edge.node", "read", [[node]], {"fields": ["edge_url"]})[0]["edge_url"]
    h.execute("zetik.edge.node", "write", [[node], {"edge_url": "http://zetik-edge:9"}])
    try:
        yield
    finally:
        h.execute("zetik.edge.node", "write", [[node], {"edge_url": address}])


@contextmanager
def browser_waiting_for_the_first_print(user: Harness):
    """A browser where `user` is logged in. Yields it with a function that waits for the next line it says."""
    script = Path(__file__).with_name("first-print-check.ts")
    environment = {
        **os.environ,
        "ODOO_URL": ODOO_URL,
        "ZETIK_E2E_LOGIN": user.login,
        "ZETIK_E2E_PASSWORD": user.password,
    }
    with subprocess.Popen(
        ["node", str(script)], env=environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
    ) as browser:

        def expect(line: str) -> None:
            said = browser.stdout.readline().strip()
            assert said == line, f"Expected the browser to say {line!r}, got: {said!r}"

        try:
            yield browser, expect
        except BaseException:
            browser.kill()
            raise
        browser.stdin.close()
        assert browser.wait(timeout=120) == 0, "The browser check of the first print failed"


def first_print_messages() -> int:
    """How many times Odoo sent the message of the first completed print."""
    return len(sql("SELECT id FROM bus_bus WHERE message::text LIKE '%zetik_first_print%'"))


def forget_the_first_print() -> None:
    """What is left if the message was never sent: a database can hold jobs that printed before the module had it."""
    sql("DELETE FROM ir_config_parameter WHERE key = 'odoo_zetik_print.first_print_job_id'")


def first_completed_print(h: Harness) -> None:
    """The user of the first completed job sees one message, even when two jobs finish together. No later job shows it."""
    _, operator = create_user(
        h, "E2E First Printer", "odoo_zetik_print.group_zetik_operator", "stock.group_stock_user"
    )
    rule = h.create_rule("First print (E2E)", "stock.picking", "manual", "gs1-a5-pallet", TRANSFER_LABEL)
    transfers = [h.create_transfer(["E2E First Item"]) for _ in range(5)]

    def print_together(*pickings: int) -> list[str]:
        """Print each transfer in its own request, all at the same time. Returns the status of each job."""
        with ThreadPoolExecutor() as pool:
            list(pool.map(lambda picking: operator.click("stock.picking", "action_zetik_print", picking), pickings))
        return [job["status"] for picking in pickings for job in h.jobs("stock.picking", picking)]

    with browser_waiting_for_the_first_print(operator) as (browser, expect):
        expect("ready")
        with unreachable_edge(h):
            assert print_together(transfers[0]) == ["failed"], "Expected a failed job"
        assert first_print_messages() == 0, "A failed job showed the message of the first print"

        statuses = print_together(*transfers[1:3])
        assert statuses == ["completed", "completed"], f"Expected 2 completed jobs, got: {statuses}"
        sent = first_print_messages()
        assert sent == 1, f"Expected 1 message for 2 jobs that finish together, got: {sent}"
        expect("seen")

        assert print_together(transfers[3]) == ["completed"]
        forget_the_first_print()
        assert print_together(transfers[4]) == ["completed"]
        sent = first_print_messages()
        assert sent == 1, f"A later job showed the message again: {sent} in total"
        print("printed again", file=browser.stdin, flush=True)
    h.records["first_failed_job"] = h.jobs("stock.picking", transfers[0])[0]["id"]
    h.execute("zetik.print.rule", "write", [[rule], {"active": False}])


def first_print_from_each_path(h: Harness) -> None:
    """The first completed job also shows the message if it comes from Retry, a webhook, or a reprint."""
    job = h.records["first_failed_job"]

    def finish_by_webhook() -> None:
        remote_id = h.execute("zetik.print.job", "read", [[job]], {"fields": ["remote_job_id"]})[0]["remote_job_id"]
        updated = send_webhook(h, "job_completed", {"job_id": remote_id})
        assert updated["job_updated"], f"Expected Odoo to complete the job, got: {updated}"

    paths = {
        "Retry": lambda: retry(h, job),
        "a webhook": finish_by_webhook,
        "a reprint": lambda: reprint(h, job, "First print of the E2E run"),
    }
    for name, finish_a_job in paths.items():
        forget_the_first_print()
        # As if zetik-edge had only answered with jobs it already knew.
        sql("UPDATE zetik_print_job SET status = 'deduplicated' WHERE status = 'completed'")
        before = first_print_messages()
        finish_a_job()
        sent = first_print_messages() - before
        assert sent == 1, f"Expected 1 message when the first job is completed by {name}, got: {sent}"


def sscc_pallet_label(h: Harness) -> None:
    """Put in Pack on a transfer prints the label of the new package."""
    h.records["pallet_rule"] = h.create_rule(
        "A5 GS1-128 Pallet Label (E2E)",
        PACKAGE_MODEL,
        "on_pack",
        "gs1-a5-pallet",
        PALLET_LABEL,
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
    if ODOO_MAJOR < 17:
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
    if ODOO_MAJOR < 17:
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
    if ODOO_MAJOR < 19:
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


def reprint(h: Harness, job: int, note: str, pool: int | None = None) -> dict:
    """Reprint a job, on the usual pool by default. Returns the action that the window opens next."""
    values = {"job_id": job, "pool_id": pool or h.records["pool"], "reason": "damaged_label", "note": note}
    wizard = h.execute("zetik.reprint.wizard", "create", [values])
    return h.click("zetik.reprint.wizard", "action_confirm_reprint", wizard)


def controlled_reprint(h: Harness) -> None:
    package_id = h.records["package"]
    jobs = h.jobs(PACKAGE_MODEL, package_id)
    assert len(jobs) == 1 and jobs[0]["status"] == "completed", f"Unexpected initial job state: {jobs}"
    assert (jobs[0]["ledger_ref"] or "").startswith("sha512:"), f"Expected a sha512 ledger_ref, got: {jobs}"
    printed_before = len(h.labels())

    _, supervisor = create_user(h, "E2E Supervisor", "odoo_zetik_print.group_zetik_supervisor")
    without_reason = {"job_id": jobs[0]["id"], "pool_id": h.records["pool"]}
    refusal = supervisor.refused("zetik.reprint.wizard", "create", [without_reason])
    assert "Reprint Reason" in refusal, f"Expected Odoo to ask for a reason, got: {refusal}"
    action = reprint(supervisor, jobs[0]["id"], "Forklift tear at Dock 1 during the E2E run")

    reprints = [job for job in h.jobs(PACKAGE_MODEL, package_id) if job["is_reprint"]]
    assert len(reprints) == 1 and reprints[0]["status"] == "completed", f"Unexpected reprint jobs: {reprints}"
    opened = (action["res_model"], action["res_id"])
    assert opened == ("zetik.print.job", reprints[0]["id"]), f"Expected Odoo to open the new job, got: {action}"
    assert ":reprint:1" in reprints[0]["idempotency_key"], f"Unexpected reprint key: {reprints}"
    assert "damaged" in (reprints[0]["reprint_reason"] or "").lower(), f"Unexpected reprint reason: {reprints}"
    sent, sent_again = (json.loads(job["payload_json"]) for job in (jobs[0], reprints[0]))
    assert sent_again == sent, f"Expected the data of the first print, {sent}, got: {sent_again}"
    assert (reprints[0]["ledger_ref"] or "").startswith("sha512:"), f"Expected a sha512 ledger_ref, got: {reprints}"

    sscc = h.execute(PACKAGE_MODEL, "read", [[package_id]], {"fields": ["zetik_sscc"]})[0]["zetik_sscc"]
    printed = h.labels()[printed_before:]
    assert len(printed) == 1 and sscc in printed[0], f"Expected 1 reprinted label with SSCC {sscc}, got: {printed}"
    chatter = h.chatter(PACKAGE_MODEL, package_id)
    assert any("Controlled Reprint" in body and "E2E Supervisor" in body for body in chatter), (
        f"Expected a Controlled Reprint badge with the supervisor in the package Chatter, found: {chatter}"
    )


def validate_transfer(h: Harness, picking: int):
    """Click Validate on a transfer, which must then be done. Returns what Odoo answers to the last click."""
    printed_before = len(h.labels())
    result = h.click("stock.picking", "button_validate", picking)
    if ODOO_MAJOR < 17:
        # Without done quantities, Odoo 16 first asks whether to ship everything that is reserved.
        assert result["res_model"] == "stock.immediate.transfer", f"Expected the wizard of Odoo 16, got: {result}"
        assert len(h.labels()) == printed_before, "Expected no label before the transfer is done"
        context = result["context"]
        wizard = h.execute("stock.immediate.transfer", "create", [{}], {"context": context})
        result = h.click("stock.immediate.transfer", "process", wizard, context)

    state = h.execute("stock.picking", "read", [[picking]], {"fields": ["state"]})[0]["state"]
    assert state == "done", f"Expected the transfer to be done, got: {state} ({result})"
    return result


def validated_delivery(h: Harness) -> None:
    """Validating a delivery with a carrier prints one label for each rule that matches it."""
    carriers = []
    for name in ("E2E Carrier", "E2E Other Carrier"):
        service = h.execute("product.product", "create", [{"name": name, "type": "service"}])
        # Odoo ships through a carrier with a fixed price on validation, as it does through a carrier API.
        values = {"name": name, "product_id": service, "delivery_type": "fixed"}
        carriers.append(h.execute("delivery.carrier", "create", [values]))
    carrier, other_carrier = carriers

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
            {**PARCEL_LABEL, "sscc": sscc},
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
    result = validate_transfer(h, picking)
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


def create_user(h: Harness, name: str, *groups: str) -> tuple[int, Harness]:
    """A user without an email address, and the stack through their login."""
    login, password = name.lower().replace(" ", "-"), secrets.token_urlsafe(16)
    group_ids = [h.ref(xml_id) for xml_id in groups]
    values = {"name": name, "login": login, "password": password, USER_GROUPS_FIELD: [(6, 0, group_ids)]}
    user = h.execute("res.users", "create", [values])
    email = h.execute("res.users", "read", [[user]], {"fields": ["email"]})[0]["email"]
    assert not email, f"Expected {name} to have no email address, got: {email}"
    return user, h.as_user(login, password)


def print_package(h: Harness, package: int) -> None:
    """Print the label of a package as the user of `h`: 1 label comes out, and Odoo keeps 1 job for it."""
    printed_before, jobs_before = len(h.labels()), len(h.jobs(PACKAGE_MODEL, package))
    h.execute(PACKAGE_MODEL, "action_zetik_print", [[package]])
    jobs = h.jobs(PACKAGE_MODEL, package)[jobs_before:]
    assert [job["status"] for job in jobs] == ["completed"], f"Unexpected print jobs of the package: {jobs}"
    assert len(h.labels()) == printed_before + 1, "Expected 1 label"


def note_authors(h: Harness, model: str, record_id: int) -> list[str]:
    """Who wrote each note about a printed label in the Chatter of a record, oldest first."""
    notes = h.execute(
        "mail.message",
        "search_read",
        [[("model", "=", model), ("res_id", "=", record_id), ("body", "like", "Zetik: Printed")]],
        {"fields": ["author_id"], "order": "id"},
    )
    return [note["author_id"][1] for note in notes]


def operator_rights(h: Harness) -> None:
    """A warehouse worker whose only Zetik group is Operator prints. Editing a rule takes a Zetik administrator."""
    user, operator = create_user(
        h, "E2E Operator", "odoo_zetik_print.group_zetik_operator", "stock.group_stock_user"
    )
    h.records["operator"] = user
    for group, expected in (("operator", True), ("supervisor", False), ("admin", False)):
        xml_id = f"odoo_zetik_print.group_zetik_{group}"
        # Until Odoo 17, the method takes no user and answers for the one who calls it.
        arguments = [xml_id] if ODOO_MAJOR < 18 else [[user], xml_id]
        assert operator.execute("res.users", "has_group", arguments) is expected, f"Unexpected {xml_id}"

    package = h.execute(PACKAGE_MODEL, "create", [{"name": "PACK-E2E-OPERATOR"}])
    print_package(operator, package)
    assert note_authors(h, PACKAGE_MODEL, package) == ["E2E Operator"], "Expected 1 note by the operator"

    (job,) = h.jobs(PACKAGE_MODEL, package)
    reason = operator.refused("zetik.print.job", "action_open_reprint_wizard", [[job["id"]]])
    assert "Only Zetik Supervisors" in reason, f"Expected an access error, got: {reason}"
    values = {"job_id": job["id"], "pool_id": h.records["pool"], "reason": "damaged_label"}
    reason = operator.refused("zetik.reprint.wizard", "create", [values])
    assert "not allowed to create" in reason, f"Expected an access error, got: {reason}"

    rule = h.records["pallet_rule"]

    def rule_name(reader: Harness) -> str:
        return reader.execute("zetik.print.rule", "read", [[rule]], {"fields": ["name"]})[0]["name"]

    name = rule_name(operator)
    reason = operator.refused("zetik.print.rule", "write", [[rule], {"name": "Edited by the operator"}])
    assert "not allowed to modify" in reason, f"Expected an access error, got: {reason}"
    reason = operator.refused("zetik.print.rule", "unlink", [[rule]])
    assert "not allowed to delete" in reason, f"Expected an access error, got: {reason}"
    assert rule_name(h) == name

    _, administrator = create_user(h, "E2E Zetik Administrator", "odoo_zetik_print.group_zetik_admin")
    administrator.execute("zetik.print.rule", "write", [[rule], {"name": "Edited by the administrator"}])
    assert rule_name(operator) == "Edited by the administrator"
    administrator.execute("zetik.print.rule", "write", [[rule], {"name": name}])


def refused_chatter_note(h: Harness) -> None:
    """A note that Odoo cannot write does not cancel the print: the label is out, and the job stays."""
    package = h.execute(PACKAGE_MODEL, "create", [{"name": "PACK-E2E-REFUSED-NOTE"}])
    # The first print writes the SSCC, and Odoo tracks that change with a message of its own.
    print_package(h, package)
    notes = note_authors(h, PACKAGE_MODEL, package)
    sql(
        f"""
        CREATE FUNCTION e2e_refuse_note() RETURNS trigger LANGUAGE plpgsql AS
            $$ BEGIN RAISE EXCEPTION 'E2E refused note'; END $$;
        CREATE TRIGGER e2e_refuse_note BEFORE INSERT ON mail_message
            FOR EACH ROW WHEN (NEW.model = '{PACKAGE_MODEL}' AND NEW.res_id = {package})
            EXECUTE FUNCTION e2e_refuse_note();
        """
    )
    try:
        print_package(h, package)
    finally:
        sql("DROP FUNCTION e2e_refuse_note CASCADE")
    assert note_authors(h, PACKAGE_MODEL, package) == notes, "Expected the database to refuse the note"


def print_without_inventory_rights(h: Harness) -> None:
    """The Operator group is enough to print a package, and gives no other right on packages."""
    _, operator = create_user(h, "E2E Print Operator", "odoo_zetik_print.group_zetik_operator")
    _, employee = create_user(h, "E2E Employee", "base.group_user")
    package = h.execute(PACKAGE_MODEL, "create", [{"name": "PACK-E2E-PRINT-ONLY"}])

    def stored() -> dict:
        return h.execute(PACKAGE_MODEL, "read", [[package]], {"fields": ["name", "zetik_sscc"]})[0]

    before, printed_before = stored(), len(h.labels())
    reason = employee.refused(PACKAGE_MODEL, "action_zetik_print", [[package]])
    assert "not allowed to access" in reason, f"Expected an access error, got: {reason}"
    assert stored() == before and len(h.labels()) == printed_before, "Expected no SSCC and no label"

    print_package(operator, package)
    printed = stored()
    sscc = printed["zetik_sscc"]
    assert sscc and printed["name"] == sscc, f"Expected the package to be named after its SSCC, got: {printed}"
    assert sscc in h.labels()[-1], f"SSCC-18 {sscc} is missing from the printed label"
    # The SSCC is on the package now: the second print uses the same one.
    print_package(operator, package)
    assert stored() == printed and sscc in h.labels()[-1], f"Expected the same SSCC twice, got: {stored()}"
    assert note_authors(h, PACKAGE_MODEL, package) == ["E2E Print Operator"] * 2

    for values in ({"name": "Edited by the operator"}, {"zetik_sscc": False}):
        reason = operator.refused(PACKAGE_MODEL, "write", [[package], values])
        assert "not allowed to modify" in reason, f"Expected an access error, got: {reason}"
    assert stored() == printed


def records_the_operator_cannot_read(h: Harness) -> None:
    """Printing gives no way to change, or to write in the Chatter of, a record that the user cannot read."""
    _, operator = create_user(h, "E2E Curious Operator", "odoo_zetik_print.group_zetik_operator")

    packages = h.execute(PACKAGE_MODEL, "create", [[{"name": f"PACK-E2E-{name}"} for name in ("SHOWN", "HIDDEN")]])
    others = f"[('id', '!=', {packages[1]})]"
    hide = {
        "name": "E2E hidden package",
        "model_id": h.execute("ir.model", "search", [[("model", "=", PACKAGE_MODEL)]])[0],
    }
    if ODOO_MAJOR >= 20:
        # Without a group, the access rule restricts everyone.
        rule_model = "ir.access"
        hide.update(operation="crud", domain=others)
    else:
        rule_model = "ir.rule"
        hide.update(domain_force=others)
    record_rule = h.execute(rule_model, "create", [hide])
    printed_before = len(h.labels())
    # The package that the user can read comes first, and must not open the way to the other one.
    operator.refused(PACKAGE_MODEL, "action_zetik_print", [packages])
    h.execute(rule_model, "unlink", [[record_rule]])
    stored = h.execute(PACKAGE_MODEL, "read", [packages], {"fields": ["zetik_sscc"]})
    assert not any(package["zetik_sscc"] for package in stored), f"Expected no SSCC, got: {stored}"
    assert len(h.labels()) == printed_before, "Expected no label"

    # Only the Inventory groups can read a transfer.
    picking = h.create_transfer(["E2E Hidden transfer"])
    job = operator.execute(
        "zetik.print.job",
        "create",
        [
            {
                "res_model": "stock.picking",
                "res_id": picking,
                "edge_node_id": h.records["node"],
                "pool_id": h.records["pool"],
                "idempotency_key": "e2e-hidden-transfer",
                "status": "failed",
            }
        ],
    )
    notes = h.chatter("stock.picking", picking)
    answer = {"job_id": "e2e", "status": "COMPLETED", "total_labels": 1}
    result = operator.execute("zetik.print.job", "action_report_lan_fallback_result", [[job], answer])
    assert result["status"] == "completed", f"Expected the job to be kept, got: {result}"
    assert h.chatter("stock.picking", picking) == notes, "Expected no note on a transfer the user cannot read"


def pack_and_deliver(h: Harness, worker: Harness) -> tuple[int, int]:
    """Pack a new transfer, then validate it, as the user of `worker`. Returns the transfer and its package."""
    picking = h.create_transfer(["E2E Shift Item"])
    moves = h.execute("stock.move", "search", [[("picking_id", "=", picking)]])
    done = {"quantity_done": 1} if ODOO_MAJOR < 17 else {"quantity": 1, "picked": True}
    h.execute("stock.move", "write", [moves, done])
    worker.click("stock.picking", "action_put_in_pack", picking)
    (package,) = h.packed_lines(picking).values()
    assert package, "Expected the transfer to be packed"

    # With a carrier, Odoo asks for the package type before it packs: the transfer gets its carrier here.
    delivery = h.execute("stock.picking", "read", [[h.records["delivery"]]], {"fields": ["partner_id", "carrier_id"]})
    shipping = {field: delivery[0][field][0] for field in ("partner_id", "carrier_id")}
    h.execute("stock.picking", "write", [[picking], shipping])
    result = worker.click("stock.picking", "button_validate", picking)
    state = h.execute("stock.picking", "read", [[picking]], {"fields": ["state"]})[0]["state"]
    assert state == "done", f"Expected the transfer to be done, got: {state} ({result})"
    return picking, package


def transfers_without_a_zetik_group(h: Harness) -> None:
    """Without the Operator group, a warehouse worker packs and validates as usual, and nothing is printed."""
    _, worker = create_user(h, "E2E Warehouse Worker", "stock.group_stock_user")
    printed_before = len(h.labels())
    picking, package = pack_and_deliver(h, worker)
    assert len(h.labels()) == printed_before, "Expected no label"
    jobs = h.jobs("stock.picking", picking) + h.jobs(PACKAGE_MODEL, package)
    assert not jobs, f"Expected no print job, got: {jobs}"
    sscc = h.execute(PACKAGE_MODEL, "read", [[package]], {"fields": ["zetik_sscc"]})[0]["zetik_sscc"]
    assert not sscc, f"Expected no SSCC on the package, got: {sscc}"

    # The same work prints 1 package label and 2 parcel labels for an operator.
    _, operator = create_user(
        h, "E2E Packing Operator", "odoo_zetik_print.group_zetik_operator", "stock.group_stock_user"
    )
    picking, package = pack_and_deliver(h, operator)
    assert len(h.labels()) == printed_before + 3, "Expected 3 labels"
    records = ((PACKAGE_MODEL, package), ("stock.picking", picking))
    statuses = [[job["status"] for job in h.jobs(*record)] for record in records]
    assert statuses == [["completed"], ["completed"] * 2], f"Unexpected print jobs: {statuses}"


def send_webhook(h: Harness, event_type: str, data: dict) -> dict:
    """Send Odoo a signed event, as zetik-edge does. Returns what Odoo updated."""
    node = h.execute(
        "zetik.edge.node", "read", [[h.records["node"]]], {"fields": ["node_id", "webhook_secret"]}
    )[0]
    timestamp = int(time.time())
    body = json.dumps(
        {
            "event_id": f"evt-e2e-{event_type}",
            "event_type": event_type,
            "node_id": node["node_id"],
            "timestamp_unix": timestamp,
            "data": {"type": event_type, **data},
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
    assert answer["status"] == "ok", f"Unexpected webhook answer: {answer}"
    return answer["updated"]


def signed_webhook(h: Harness) -> None:
    """Odoo accepts a signed pool event and notifies the Zetik users."""
    pool = h.execute(
        "zetik.printer.pool", "read", [[h.records["pool"]]], {"fields": ["pool_id", "health_status"]}
    )[0]
    updated = send_webhook(h, "pool_state", {"pool_id": pool["pool_id"], "state": pool["health_status"]})
    assert updated["pool_updated"], f"Expected Odoo to update the pool, got: {updated}"


def create_work_order(
    h: Harness, name: str, uom: int | None = None, quantity: int = 24, tracking: str = "lot"
) -> dict[str, int]:
    """Confirm a manufacturing order with one work order on the packing line, for a new tracked product."""
    values = {"name": name, **STORABLE, "tracking": tracking}
    in_uom = {UNIT_FIELD: uom} if uom else {}
    if uom:
        values["uom_id"] = uom
        if ODOO_MAJOR < 19:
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
    notes_before = len(note_authors(h, "mrp.production", order["production"]))
    result = h.execute("mrp.workorder", "action_zetik_weigh_and_label", [[order["workorder"]]], choices)
    assert result["ok"], f"Weigh and label failed: {result}"
    notes = note_authors(h, "mrp.production", order["production"])
    assert len(notes) == notes_before + 1, f"Expected 1 note on the manufacturing order, got: {notes}"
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
    field = "lot_producing_ids" if ODOO_MAJOR >= 19 else "lot_producing_id"
    production = h.execute("mrp.production", "read", [[order["production"]]], {"fields": [field]})[0]
    ids = production[field] if ODOO_MAJOR >= 19 else (production[field] or [])[:1]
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
    if ODOO_MAJOR >= 19:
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
    expected = ["SN-E2E-1", "SN-E2E-2"] if ODOO_MAJOR >= 19 else ["SN-E2E-1"]
    assert linked_lots(h, serials) == expected, f"Expected the serial numbers {expected} on the manufacturing order"
    if ODOO_MAJOR >= 19:
        # What the order form of Odoo sets once it lists 2 serial numbers.
        h.execute("mrp.production", "write", [[serials["production"]], {"qty_producing": 2}])
    sent = weigh_and_label(h, serials)
    assert (sent["lot_name"], Decimal(sent["produced_qty"])) == ("SN-E2E-1", 1), (
        f"Expected 1 unit with the last serial number, got: {sent}"
    )


def print_from_the_work_order_form(h: Harness) -> None:
    """The work order form shows the Zetik button at its top, and the button prints 1 label."""
    _, operator = create_user(
        h, "E2E Production Operator", "odoo_zetik_print.group_zetik_operator", "mrp.group_mrp_user"
    )
    form = operator.execute(
        "mrp.workorder", "get_view", [h.ref("mrp.mrp_production_workorder_form_view_inherit"), "form"]
    )
    buttons = [
        button.get("name") for button in ElementTree.fromstring(form["arch"]).iterfind("./header//button")
    ]
    assert buttons.count("action_zetik_weigh_and_label_button") == 1, f"Expected the Zetik button, got: {buttons}"

    order = create_work_order(h, "E2E Work order button")
    printed_before = len(h.labels())
    action = operator.click("mrp.workorder", "action_zetik_weigh_and_label_button", order["workorder"])
    assert action["params"]["type"] == "success", f"Expected a success message, got: {action}"
    assert len(h.labels()) == printed_before + 1, "Expected 1 label"
    jobs = h.jobs("mrp.workorder", order["workorder"])
    assert [job["status"] for job in jobs] == ["completed"], f"Expected 1 completed job, got: {jobs}"


def close_order(h: Harness, order: dict[str, int]) -> dict[str, float]:
    """Close a manufacturing order. Returns the quantity that enters the stock for each lot, by name."""
    production = order["production"]
    result = h.click("mrp.production", "button_mark_done", production)
    state = h.execute("mrp.production", "read", [[production]], {"fields": ["state"]})[0]["state"]
    assert state == "done", f"Expected the manufacturing order to be done, got: {state} ({result})"
    quantity = "qty_done" if ODOO_MAJOR < 17 else "quantity"
    lines = h.execute(
        "stock.move.line",
        "search_read",
        [[("move_id.production_id", "=", production), ("product_id", "=", order["product"])]],
        {"fields": ["lot_id", quantity]},
    )
    assert all(line["lot_id"] for line in lines), f"Expected a lot on every finished product, got: {lines}"
    return {line["lot_id"][1]: line[quantity] for line in lines}


def close_an_order_with_a_lot(h: Harness) -> None:
    """The stock receives the lot that is on the label, and Odoo adds none of its own."""
    kilogram = h.ref("uom.product_uom_kgm")
    order = create_work_order(h, "E2E Closed by weight", kilogram)
    weigh_and_label(h, order, lot_name="LOT-E2E-CLOSED-KG", manual_weight="24")
    finished = close_order(h, order)
    assert finished == {"LOT-E2E-CLOSED-KG": 24}, f"Unexpected finished products: {finished}"
    assert linked_lots(h, order) == ["LOT-E2E-CLOSED-KG"]


def close_an_order_with_serial_numbers(h: Harness) -> None:
    """The stock receives the serial numbers that are on the labels, 1 unit each."""
    if ODOO_MAJOR < 19:
        return skip("an order makes 1 serial number")
    serials = create_work_order(h, "E2E Closed by unit", quantity=2, tracking="serial")
    names = ["SN-E2E-CLOSED-1", "SN-E2E-CLOSED-2"]
    for name in names:
        weigh_and_label(h, serials, lot_name=name)
    if ODOO_MAJOR < 20:
        # The operator enters the quantity, which also consumes the components. Odoo 20 does it on closing.
        h.execute("mrp.workorder", "write", [[serials["workorder"]], {"qty_producing": 2}])
    finished = close_order(h, serials)
    assert finished == dict.fromkeys(names, 1), f"Unexpected finished products: {finished}"


def close_an_order_without_a_lot(h: Harness) -> None:
    """Odoo 20 generates the missing lot when the order closes. A label printed before that names no lot."""
    if ODOO_MAJOR < 20:
        return skip("closing an order does not generate its lot")
    order = create_work_order(h, "E2E Closed without a lot", quantity=3)
    assert weigh_and_label(h, order)["lot_name"] == "", "Expected no lot on the label"
    finished = close_order(h, order)
    assert list(finished.values()) == [3], f"Expected 3 units in 1 generated lot, got: {finished}"
    assert linked_lots(h, order) == list(finished)


def core_version() -> str:
    return sql("SELECT latest_version FROM ir_module_module WHERE name = 'odoo_zetik_print'")[0]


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


def update_core_module(current: str) -> None:
    """Update the core module as an administrator does, with Odoo stopped, then start Odoo again."""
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
    if ODOO_MAJOR != 19:
        return skip("this checks the update from 18.0 to 19.0")
    before, current = rules_and_jobs(), core_version()
    package = h.records["package"]
    past_jobs = [job["id"] for job in h.jobs(PACKAGE_MODEL, package)]
    assert len(past_jobs) == 2, f"Expected a print and its reprint, got: {past_jobs}"

    # 18.0.1.0.0 was published without this move, and so was 19.0.1.0.0, which does not start.
    for version, model_row_renamed in (("18.0.1.0.1", False), ("18.0.1.0.0", True), ("19.0.1.0.0", False)):
        write_package_names_as_odoo18(version, model_row_renamed)
        # The keys of past jobs are history: a retry must send the key that zetik-edge already knows.
        keys = [job["idempotency_key"] for job in rules_and_jobs()["zetik_print_job"]]
        assert any(":stock.quant.package:" in key for key in keys), f"Expected keys as Odoo 18 writes them: {keys}"
        update_core_module(current)
        moved = rules_and_jobs()
        for job, key in zip(before["zetik_print_job"], keys, strict=True):
            job["idempotency_key"] = key
        assert moved == before, f"Unexpected rules or jobs after the update from {version}: {moved}"

    update_core_module(current)
    assert rules_and_jobs() == before, "Expected a second update to change nothing"
    set_core_version("18.0.1.0.1")
    update_core_module(current)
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


def printer_linked_to_the_delivery_slip(h: Harness) -> None:
    """Odoo 20 can send the A4 slip to a printer itself. The Zetik labels still come out once, and so does the slip.

    `browser-checks.ts` then validates the delivery prepared here, because the browser is what sends
    the slip to the printer.
    """
    if ODOO_MAJOR < 20:
        return skip("Odoo has no printer module")
    module = h.execute("ir.module.module", "search", [[("name", "=", "printer")]])
    h.execute("ir.module.module", "button_immediate_install", [module])
    # The address that Odoo has in its own container, to load the styles of the slip.
    h.execute("ir.config_parameter", "set_str", ["report.url", "http://127.0.0.1:8069"])
    slip = h.ref("stock.action_report_delivery")
    printer = h.execute(
        "printer.printer",
        "create",
        # Nothing listens there: the browser check answers in place of the printer.
        [{"name": "E2E Slip Printer", "type": "zpl", "ip_address": "localhost:9109", "report_ids": [(6, 0, [slip])]}],
    )

    # The hardest case: the print button of Zetik asks for the slip too.
    _, any_carrier_sscc, _ = PARCEL_SSCCS
    rule = h.records[f"parcel_rule_{any_carrier_sscc}"]
    h.execute("zetik.print.rule", "write", [[rule], {"auto_print_a4_delivery_slip": True}])

    def slips_for_the_printer() -> list[str]:
        """The format of each slip that the Zetik print button hands to the printer of Odoo."""
        printed_before = len(h.labels())
        action = h.click("stock.picking", "action_zetik_print", h.records["delivery"])
        assert action["report_name"] == "stock.report_deliveryslip", f"Expected the A4 slip, got: {action}"
        printed = parcel_labels(h, printed_before)
        assert printed == list(PARCEL_SSCCS[:2]), f"Expected 1 label for each matching rule, got: {printed}"
        return [job["type"] for job in action["context"]["jobs"]]

    # The slip is not a ZPL document: Odoo downloads the PDF, as it does without a printer.
    assert slips_for_the_printer() == [], "Expected no slip for a ZPL printer"
    h.execute("printer.printer", "write", [[printer], {"type": "epos"}])
    assert slips_for_the_printer() == ["epos"], "Expected 1 slip for an ePOS printer"

    out_type = h.execute("stock.picking.type", "search", [[("code", "=", "outgoing")]], {"limit": 1})
    h.execute("stock.picking.type", "write", [out_type, {"auto_print_delivery_slip": True}])
    # The labels need the address and the carrier of the delivery.
    sent = h.execute("stock.picking", "read", [[h.records["delivery"]]], {"fields": ["partner_id", "carrier_id"]})[0]
    h.records["printer_delivery"] = h.create_transfer(
        ["E2E Slip Item"], partner_id=sent["partner_id"][0], carrier_id=sent["carrier_id"][0]
    )


def routing_order(h: Harness) -> None:
    """The pool of the user comes first, then the operation type, the location, the warehouse and the rule."""
    rule = h.create_rule("Routing order (E2E)", "stock.picking", "manual", "gs1-a5-pallet", TRANSFER_LABEL)
    picking = h.create_transfer(["E2E Routed Item"])
    transfer = h.execute(
        "stock.picking", "read", [[picking]], {"fields": ["picking_type_id", "location_dest_id"]}
    )[0]
    operation_type = transfer["picking_type_id"][0]
    warehouse = h.execute("stock.picking.type", "read", [[operation_type]], {"fields": ["warehouse_id"]})[0]
    steps = (
        ("operator", "res.users", h.uid),
        ("operation", "stock.picking.type", operation_type),
        ("location", "stock.location", transfer["location_dest_id"][0]),
        ("warehouse", "stock.warehouse", warehouse["warehouse_id"][0]),
    )
    for _, model, record in steps:
        h.execute(model, "write", [[record], {"zetik_default_pool_id": h.records["pool"]}])
    # After each print, the first pool still set goes away, and the next one in the order takes over.
    for _, model, record in steps:
        h.click("stock.picking", "action_zetik_print", picking)
        h.execute(model, "write", [[record], {"zetik_default_pool_id": False}])
    h.click("stock.picking", "action_zetik_print", picking)
    h.execute("zetik.print.rule", "write", [[rule], {"active": False}])

    jobs = h.jobs("stock.picking", picking)
    assert {job["status"] for job in jobs} == {"completed"}, f"Unexpected print jobs: {jobs}"
    levels = [job["routing_level"] for job in jobs]
    assert levels == [*(level for level, *_ in steps), "rule_default"], f"Unexpected routing order: {levels}"


def print_in(h: Harness, language: str) -> tuple[list[str], dict]:
    """Click the print button of a new transfer whose only rule prints in `language`. Returns the labels and the job."""
    rule = h.create_rule(
        f"Pallet label in {language} (E2E)",
        "stock.picking",
        "manual",
        "gs1-a5-pallet",
        TRANSFER_LABEL,
        payload_format=language,
    )
    return print_transfer(h, rule)


def print_transfer(h: Harness, rule: int, **values) -> tuple[list[str], dict]:
    """Click the print button of a new transfer that only `rule` prints. Returns the labels and the job."""
    picking = h.create_transfer(["E2E Printed Item"], **values)
    printed_before = len(h.labels())
    h.click("stock.picking", "action_zetik_print", picking)
    # A manual rule without a filter would print for the transfers of the other scenarios too.
    h.execute("zetik.print.rule", "write", [[rule], {"active": False}])
    (job,) = h.jobs("stock.picking", picking)
    return h.labels()[printed_before:], job


def printers_that_do_not_speak_zpl(h: Harness) -> None:
    """A print rule can use the language of a TSC, a SATO or a Datamax printer. The simulator answers `~HS` for them."""
    # How a label starts, from the programming manuals: the label size, ESC A, and STX.
    for language, start in {"TSPL2": "SIZE ", "SBPL": "\x1bA", "DPL": "\x02"}.items():
        printed, job = print_in(h, language)
        assert job["status"] == "completed", f"Expected a completed {language} job, got: {job}"
        assert len(printed) == 1, f"Expected 1 {language} label, got: {len(printed)}"
        assert printed[0].startswith(start), f"Expected a {language} label, got: {printed[0][:80]!r}"
        assert TRANSFER_SSCC in printed[0], f"The SSCC is missing from the {language} label"

    printed, job = print_in(h, "PDF")
    assert (len(printed), job["status"]) == (1, "completed"), f"Expected 1 PDF label, got: {job}"
    assert printed[0].startswith("%PDF-"), f"Expected a PDF label, got: {printed[0][:80]!r}"


def print_parcel_to(h: Harness, postal_code: str) -> tuple[list[str], dict]:
    """Print the parcel label of a transfer to a customer with this postal code. Returns the labels and the job."""
    mapping = {**PARCEL_LABEL, "carrier": "E2E Carrier", "sscc": PARCEL_SSCCS[0]}
    rule = h.create_rule(f"Parcel to {postal_code} (E2E)", "stock.picking", "manual", "parcel-shipping", mapping)
    customer = {"name": f"E2E Customer {postal_code}", "street": "1 Example Street", "zip": postal_code}
    return print_transfer(h, rule, partner_id=h.execute("res.partner", "create", [customer]))


def parcel_to_a_postal_code_with_a_space(h: Harness) -> None:
    """Odoo sends the postal code of the customer, and the barcode leaves the space out."""
    printed, job = print_parcel_to(h, "SW1A 1AA")
    assert (len(printed), job["status"]) == (1, "completed"), f"Expected 1 printed label, got: {job}"
    (sent,) = json.loads(job["payload_json"])
    assert sent["variables"]["postal_code"] == "SW1A 1AA", f"Expected the space in the variable, got: {sent}"
    assert "420SW1A1AA" in printed[0], f"The barcode of the postal code is missing from the label: {printed[0]}"


def value_that_zetik_edge_refuses(h: Harness) -> None:
    """The job and the Chatter show the sentence of zetik-edge: which barcode, and what is wrong with its value."""
    printed, job = print_parcel_to(h, "75€01")
    assert (printed, job["status"]) == ([], "failed"), f"Expected a refused print, got: {printed}, {job}"
    reason = "invalid character `€` at position 2 for AI `420`"
    assert job["error_message"].startswith("HTTP 400: ") and reason in job["error_message"], (
        f"Expected {reason!r} in the job, got: {job}"
    )
    (note,) = failure_notes(h, "stock.picking", job["res_id"])
    assert reason in note, f"Expected {reason!r} in the note, got: {note}"


@contextmanager
def printer_without_answers():
    """The printer prints, and does not answer `~HS`. It then stays out of use until `recover_printer`."""
    printer = urllib.request.Request(f"{PRINTER_SIM_HTTP_URL}/mute", method="POST")
    assert fetch_json(printer) == {"answers_status": False}
    try:
        yield
    finally:
        fetch_json(urllib.request.Request(f"{PRINTER_SIM_HTTP_URL}/unmute", method="POST"))


def recover_printer(h: Harness) -> None:
    h.edge.request_json("POST", f"{SETUP_PRINTER}/recover")


def printer_that_does_not_answer(h: Harness) -> None:
    """The first label comes out and its job fails. Nothing more is printed until someone recovers the printer."""
    with printer_without_answers():
        printed, job = print_in(h, "TSPL2")
    assert len(printed) == 1, f"Expected the label to come out once, got: {len(printed)}"
    assert job["status"] == "failed" and job["error_message"], f"Expected a failed job with its reason, got: {job}"

    printed, refused_job = print_in(h, "TSPL2")
    assert (printed, refused_job["status"]) == ([], "failed"), f"Expected no label, got: {printed}, {refused_job}"

    recover_printer(h)
    printed, job = print_in(h, "TSPL2")
    assert (len(printed), job["status"]) == (1, "completed"), f"Expected the printer to be back, got: {job}"

    # zetik-edge keeps the failed job under its key, so it never prints that job again.
    printed_before = len(h.labels())
    message = shown_failure(h.click("zetik.print.job", "action_retry", refused_job["id"]))
    assert len(h.labels()) == printed_before, "Expected Retry to print nothing"
    picking = refused_job["res_id"]
    (job,) = h.jobs("stock.picking", picking)
    check_replayed_failure(job, h.chatter("stock.picking", picking)[-1], message)
    assert job["error_message"] == refused_job["error_message"], f"Expected the first error to stay, got: {job}"


def check_replayed_failure(job: dict, note: str, message: str) -> None:
    """The job is a failure that zetik-edge had already. The operator reads the `message`, then the `note`."""
    instruction = "Check whether a label came out, then print again from the document."
    assert (job["status"], job["total_labels"]) == ("failed", 0), f"Expected a failed job without labels, got: {job}"
    assert job["error_message"].rstrip(".") in message and instruction in message, f"Unexpected message: {message}"
    assert "Zetik: Print Failed" in note and instruction in note, f"Expected the instruction in the note: {note}"
    assert "to resend safely" not in note, f"Retry cannot print this job: {note}"


def forget_failed_jobs(model: str, record_id: int) -> None:
    """Remove the failed jobs of a record, as a restored backup does. The next print then uses the same key."""
    sql(f"DELETE FROM zetik_print_job WHERE res_model = '{model}' AND res_id = {record_id} AND status = 'failed'")


def failures_that_zetik_edge_already_has(h: Harness) -> None:
    """Whatever the button, an answer about an earlier failed job is a failure, and prints nothing."""
    supervisor = create_user(h, "E2E Replayer", "odoo_zetik_print.group_zetik_supervisor")[1]
    order = create_work_order(h, "E2E Replayed work order")
    workorder = order["workorder"]
    names = ("PACK-E2E-REPLAY", "PACK-E2E-REPLAY-REPRINT", "PACK-E2E-REPLAY-LAN")
    package, reprinted, relayed = (h.execute(PACKAGE_MODEL, "create", [{"name": name}]) for name in names)
    for printed_package in (reprinted, relayed):
        print_package(h, printed_package)
    original = h.jobs(PACKAGE_MODEL, reprinted)[0]["id"]
    relay_action = reprint(
        supervisor, h.jobs(PACKAGE_MODEL, relayed)[0]["id"], "Torn at Dock 6", pool_behind_a_dead_relay(h)
    )

    with printer_without_answers():
        choices = {"lot_name": "LOT-E2E-REPLAY", "manual_weight": "24"}
        weighed = h.execute("mrp.workorder", "action_zetik_weigh_and_label", [[workorder]], choices)
        assert not weighed["ok"], f"Expected a failed print, got: {weighed}"
        shown_failure(h.click(PACKAGE_MODEL, "action_zetik_print", package))
        shown_failure(reprint(supervisor, original, "Torn at Dock 5"))
        try:
            print_from_the_browser(h, relay_action)
        except urllib.error.HTTPError:
            pass
        else:
            raise AssertionError("Expected zetik-edge to refuse the print of the browser")
    recover_printer(h)
    printed_before = len(h.labels())

    retried = h.execute("mrp.workorder", "action_zetik_retry_job", [[workorder], weighed["job_id"]])
    assert not retried["ok"], f"Expected Retry to report an error, got: {retried}"
    (job,) = h.jobs("mrp.workorder", workorder)
    check_replayed_failure(job, h.chatter("mrp.production", order["production"])[-1], retried["error"])

    forget_failed_jobs(PACKAGE_MODEL, package)
    message = shown_failure(h.click(PACKAGE_MODEL, "action_zetik_print", package))
    (job,) = h.jobs(PACKAGE_MODEL, package)
    check_replayed_failure(job, h.chatter(PACKAGE_MODEL, package)[-1], message)

    # A Retry that does not reach zetik-edge changes nothing about the job that zetik-edge has.
    with unreachable_edge(h):
        message = shown_failure(h.click("zetik.print.job", "action_retry", job["id"]))
    assert job["next_step"] in message, f"Expected what to do in: {message}"
    assert job["error_message"] not in message, f"Expected the error of this Retry in: {message}"
    (after_retry,) = h.jobs(PACKAGE_MODEL, package)
    for field in ("status", "error_message", "next_step"):
        assert after_retry[field] == job[field], f"Expected the same {field}, got: {after_retry}"
    assert "to resend safely" not in h.chatter(PACKAGE_MODEL, package)[-1], "Retry cannot print this job"

    # zetik-edge can still say that the job is printed.
    assert send_webhook(h, "job_completed", {"job_id": job["remote_job_id"]})["job_updated"], "Expected a job update"
    (job,) = h.jobs(PACKAGE_MODEL, package)
    assert (job["status"], job["error_message"], job["next_step"]) == ("completed", False, False), (
        f"Expected a completed job with nothing left to do, got: {job}"
    )

    forget_failed_jobs(PACKAGE_MODEL, reprinted)
    message = shown_failure(reprint(supervisor, original, "Torn at Dock 5"))
    (_, job) = h.jobs(PACKAGE_MODEL, reprinted)
    check_replayed_failure(job, h.chatter(PACKAGE_MODEL, reprinted)[-1], message)

    (relayed_job,) = relay_action["params"]["job_ids"]
    reported = print_job_from_the_browser(h, relayed_job)
    (_, job) = h.jobs(PACKAGE_MODEL, relayed)
    assert job["id"] == relayed_job, f"Expected the job of the browser, got: {job}"
    check_replayed_failure(job, h.chatter(PACKAGE_MODEL, relayed)[-1], reported["error"])
    assert len(h.labels()) == printed_before, "Expected no label for the jobs that zetik-edge already has"

    # The other states of a job that zetik-edge already has.
    for status, expected, instruction in (
        ("PAUSED", "failed", "Resume or cancel it in Zetik Edge."),
        ("DISPATCHING", "failed", "Wait, then click Retry."),
        ("COMPLETED", "deduplicated", None),
    ):
        answer = {"job_id": "job-replayed", "status": status, "deduplicated": True, "total_labels": 0}
        result = h.execute("zetik.print.job", "action_report_lan_fallback_result", [[job["id"]], answer])
        assert result["status"] == expected, f"Expected {expected} for {status}, got: {result}"
        note = h.chatter(PACKAGE_MODEL, relayed)[-1]
        if instruction:
            assert instruction in result["error"] and instruction in note, f"{status}: {result}, {note}"
            assert "print again" not in result["error"], f"{status} can still print: {result}"
        else:
            assert not result["error"] and "Zetik: Deduplicated" in note, f"{status}: {result}, {note}"


def retry(h: Harness, job: int) -> tuple[list[str], str]:
    """Click Retry on a failed job. Returns the labels and the new status of the job."""
    printed_before = len(h.labels())
    h.click("zetik.print.job", "action_retry", job)
    status = h.execute("zetik.print.job", "read", [[job]], {"fields": ["status"]})[0]["status"]
    return h.labels()[printed_before:], status


def retry_after_zetik_edge_was_unreachable(h: Harness) -> None:
    """zetik-edge never received the job, so Retry prints its label."""
    with unreachable_edge(h):
        printed, job = print_in(h, "ZPL2")
    assert (printed, job["status"]) == ([], "failed"), f"Expected no label, got: {printed}, {job}"

    printed, status = retry(h, job["id"])
    assert (len(printed), status) == (1, "completed"), f"Expected 1 label from Retry, got: {printed}, {status}"
    assert TRANSFER_SSCC in printed[0], f"The SSCC is missing from the label: {printed[0][:80]!r}"


def shown_failure(action: dict) -> str:
    """The text of the red notification that a button returns. It stays until the user closes it."""
    assert isinstance(action, dict) and action.get("tag") == "display_notification", (
        f"Expected a notification, got: {action}"
    )
    params = action["params"]
    assert (params["type"], params["sticky"]) == ("danger", True), f"Expected a red, sticky notification: {params}"
    # Odoo then closes the window of the button, or reloads the form with the new job.
    assert params["next"] == {"type": "ir.actions.act_window_close"}, f"Unexpected next action: {params}"
    return params["message"]


def failure_notes(h: Harness, model: str, record_id: int) -> list[str]:
    return [body for body in h.chatter(model, record_id) if "Zetik: Print Failed" in body]


def package_sscc(h: Harness, package: int) -> str:
    return h.execute(PACKAGE_MODEL, "read", [[package]], {"fields": ["zetik_sscc"]})[0]["zetik_sscc"]


def failures_shown_at_once(h: Harness) -> None:
    """The button of a package shows why the print failed. Odoo keeps the job, its note, and the SSCC."""
    package = h.execute(PACKAGE_MODEL, "create", [{"name": "PACK-E2E-NO-ANSWER"}])
    with printer_without_answers():
        reason = shown_failure(h.click(PACKAGE_MODEL, "action_zetik_print", package))
    (job,) = h.jobs(PACKAGE_MODEL, package)
    assert job["status"] == "failed" and job["error_message"] in reason, f"Expected {job} in: {reason}"
    assert len(failure_notes(h, PACKAGE_MODEL, package)) == 1, "Expected 1 note about the failure"
    sscc = package_sscc(h, package)
    assert sscc, "Expected the package to keep the SSCC of the label"

    recover_printer(h)
    printed_before = len(h.labels())
    h.click(PACKAGE_MODEL, "action_zetik_print", package)
    printed = h.labels()[printed_before:]
    assert len(printed) == 1 and sscc in printed[0], f"Expected 1 label with SSCC {sscc}, got: {printed}"
    assert package_sscc(h, package) == sscc, "Expected the package to keep its SSCC"
    statuses = [job["status"] for job in h.jobs(PACKAGE_MODEL, package)]
    assert statuses == ["failed", "completed"], f"Unexpected jobs: {statuses}"


def pack_while_the_print_fails(h: Harness) -> None:
    """Put in Pack never waits for a label. The package keeps the failed job, or has none without an SSCC."""
    pallet_rule = h.records["pallet_rule"]
    h.execute("zetik.print.rule", "write", [[pallet_rule], {"default_pool_id": unknown_pool(h)}])
    picking = h.create_transfer(["E2E Refused Pallet Item"])
    h.click("stock.picking", "action_put_in_pack", picking)
    h.execute("zetik.print.rule", "write", [[pallet_rule], {"default_pool_id": h.records["pool"]}])
    (package,) = h.packed_lines(picking).values()
    assert package and package_sscc(h, package), "Expected a package with its SSCC"
    assert [job["status"] for job in h.jobs(PACKAGE_MODEL, package)] == ["failed"], "Expected 1 failed job"

    picking = h.create_transfer(["E2E Unreachable Pallet Item"])
    with unreachable_edge(h):
        h.click("stock.picking", "action_put_in_pack", picking)
    (package,) = h.packed_lines(picking).values()
    assert package and h.jobs(PACKAGE_MODEL, package) == [], "Expected a package without a job"


def failed_reprint(h: Harness) -> None:
    """A failed reprint closes its window and shows why. Its job stays, and the next reprint prints."""
    user, supervisor = create_user(h, "E2E Reprinter", "odoo_zetik_print.group_zetik_supervisor")
    package = h.execute(PACKAGE_MODEL, "create", [{"name": "PACK-E2E-REPRINT"}])
    print_package(h, package)
    original = h.jobs(PACKAGE_MODEL, package)[0]["id"]

    with printer_without_answers():
        message = shown_failure(reprint(supervisor, original, "Torn at Dock 2"))
    (job,) = (job for job in h.jobs(PACKAGE_MODEL, package) if job["is_reprint"])
    assert job["status"] == "failed" and job["error_message"] in message, f"Expected {job} in: {message}"
    recorded = (job["reprint_reason"], job["reprint_note"], job["requested_by_id"][0])
    assert recorded == ("Damaged Label", "Torn at Dock 2", user), f"Unexpected reprint job: {job}"
    assert len(failure_notes(h, PACKAGE_MODEL, package)) == 1, "Expected 1 note about the failure"

    recover_printer(h)
    printed_before = len(h.labels())
    reprint(supervisor, original, "Torn again at Dock 2")
    statuses = [job["status"] for job in h.jobs(PACKAGE_MODEL, package)]
    assert statuses == ["completed", "failed", "completed"], f"Unexpected jobs: {statuses}"
    assert len(h.labels()) == printed_before + 1, "Expected 1 label from the second reprint"


def recorded_reprint(h: Harness, package: int) -> tuple[str, str]:
    """The reason and the operator that zetik-edge wrote in its ledger for the last reprint of a package."""
    job = [job for job in h.jobs(PACKAGE_MODEL, package) if job["is_reprint"]][-1]
    assert job["status"] == "completed", f"Expected a completed reprint, got: {job}"
    _, entries = h.edge.request_json("GET", "/api/v1/ledger/entries?from_seq=1&limit=1000")
    (entry,) = (e for e in entries if e["job_id"] == job["remote_job_id"] and "reprint_reason" in e)
    return entry["reprint_reason"], entry["reprint_operator"]


def reprint_that_reaches_zetik_edge_later(h: Harness) -> None:
    """Retry and the LAN fallback send the reason, the note, and the supervisor of the reprint that failed."""
    _, supervisor = create_user(h, "E2E Shift Lead", "odoo_zetik_print.group_zetik_supervisor")
    package = h.execute(PACKAGE_MODEL, "create", [{"name": "PACK-E2E-REPRINT-LATER"}])
    print_package(h, package)
    original = h.jobs(PACKAGE_MODEL, package)[0]["id"]

    with unreachable_edge(h):
        shown_failure(reprint(supervisor, original, "Wet at Dock 3"))
    failed = h.jobs(PACKAGE_MODEL, package)[-1]
    # Another user clicks Retry.
    assert retry(h, failed["id"])[1] == "completed", "Expected Retry to print the label"
    assert recorded_reprint(h, package) == ("Damaged Label: Wet at Dock 3", "E2E Shift Lead")

    printed_before = len(h.labels())
    action = reprint(supervisor, original, "Wet at Dock 4", pool_behind_a_dead_relay(h))
    assert print_from_the_browser(h, action) == {"type": "ir.actions.act_window_close"}
    assert len(h.labels()) == printed_before + 1, "Expected 1 label from the browser"
    assert recorded_reprint(h, package) == ("Damaged Label: Wet at Dock 4", "E2E Shift Lead")


def unknown_pool(h: Harness) -> int:
    """A pool that Odoo still lists and that zetik-edge no longer has: zetik-edge refuses to print there."""
    if "unknown_pool" not in h.records:
        values = {"name": "Removed Pool (E2E)", "pool_id": "pool-removed-e2e", "edge_node_id": h.records["node"]}
        h.records["unknown_pool"] = h.execute("zetik.printer.pool", "create", [values])
    return h.records["unknown_pool"]


def one_failure_among_several_rules(h: Harness) -> None:
    """When the second rule of a package fails, Odoo shows why, and keeps the job and the SSCC of the first rule."""
    unpaired = h.execute("zetik.edge.node", "create", [{"name": "Unpaired Node (E2E)", "edge_url": EDGE_INTERNAL_URL}])
    template = {"name": "Unpaired (E2E)", "template_id": "tpl-unpaired", "slug": "unpaired", "edge_node_id": unpaired}
    template_id = h.execute("zetik.template", "create", [template])
    not_a_number = {**PALLET_LABEL, "case_count": {"field_path": "create_uid.name", "formatter": "int"}}
    # The mapping, the settings of the second rule, the jobs that Odoo keeps, and the reason that it shows.
    failures = {
        "Refused": (PALLET_LABEL, {"default_pool_id": unknown_pool(h)}, ["completed", "failed"], "HTTP 404"),
        "No pool": (PALLET_LABEL, {"default_pool_id": False}, ["completed"], "No Printer Pool"),
        "Wrong field": (PALLET_LABEL, {}, ["completed"], "no_such_field"),
        "Not a number": (not_a_number, {}, ["completed"], "as a number"),
        "No SSCC": (PALLET_LABEL, {"template_id": template_id}, ["completed"], "Unpaired Node (E2E)"),
    }
    for name, (mapping, settings, expected, reason) in failures.items():
        # After the pallet rule: the default sequence is 10.
        rule = h.create_rule(name, PACKAGE_MODEL, "on_pack", "gs1-a5-pallet", mapping, sequence=20, **settings)
        if name == "Wrong field":
            break_field_path(rule, "batch_lot")
        package = h.execute(PACKAGE_MODEL, "create", [{"name": f"PACK-E2E {name}"}])
        printed_before = len(h.labels())
        message = shown_failure(h.click(PACKAGE_MODEL, "action_zetik_print", package))
        h.execute("zetik.print.rule", "write", [[rule], {"active": False}])

        assert name in message and reason in message, f"Expected the rule and {reason!r} in: {message}"
        statuses = [job["status"] for job in h.jobs(PACKAGE_MODEL, package)]
        assert statuses == expected, f"{name}: unexpected jobs: {statuses}"
        printed = h.labels()[printed_before:]
        sscc = package_sscc(h, package)
        assert len(printed) == 1 and sscc and sscc in printed[0], f"{name}: expected 1 label with SSCC {sscc!r}"


def break_field_path(rule: int, variable: str) -> None:
    """Leave a rule as it is after someone removes a field that it prints. Odoo refuses to save such a path."""
    sql(
        "UPDATE zetik_field_mapping SET field_path = 'no_such_field' "
        f"WHERE rule_id = {rule} AND variable_name = '{variable}'"
    )


def not_started_notes(h: Harness, model: str, record_id: int) -> list[str]:
    return [body for body in h.chatter(model, record_id) if "Zetik: Print Not Started" in body]


@contextmanager
def without_the_other_rules(h: Harness, model: str, *triggers: str):
    """Turn off the rules of the other scenarios, then those of this one, and turn the first ones on again."""
    domain = [("model_name", "=", model), ("trigger_event", "in", triggers)]
    others = h.execute("zetik.print.rule", "search", [domain])
    h.execute("zetik.print.rule", "write", [others, {"active": False}])
    try:
        yield
    finally:
        h.execute("zetik.print.rule", "write", [h.execute("zetik.print.rule", "search", [domain]), {"active": False}])
        h.execute("zetik.print.rule", "write", [others, {"active": True}])


def wrong_field_paths_are_refused(h: Harness) -> None:
    """Odoo does not save a path that no record can have. It names the wrong part, and the rule stays as it was."""
    mapping = {**TRANSFER_LABEL, "batch_lot": ("origin", "NO-LOT")}
    rule = h.create_rule("Checked paths (E2E)", "stock.picking", "manual", "gs1-a5-pallet", mapping)

    def saved() -> tuple[list[dict], list[dict]]:
        fields = {"fields": ["variable_name", "field_path"], "order": "id"}
        return (
            h.execute("zetik.print.rule", "read", [[rule], ["model_id", "granularity", "line_field", "qty_field"]]),
            h.execute("zetik.field.mapping", "search_read", [[("rule_id", "=", rule)]], fields),
        )

    def mapped_to(path: str) -> dict:
        return {"mapping_ids": [(0, 0, {"variable_name": "note", "field_path": path})]}

    before = saved()
    package_model = h.execute("ir.model", "search", [[("model", "=", PACKAGE_MODEL)]])[0]
    refusals = (
        (mapped_to("partner_id.no_such_field"), "`no_such_field` does not exist on model `res.partner`"),
        (mapped_to("origin.name"), "Cannot traverse through non-relational field `stock.picking.origin`"),
        ({"model_id": package_model}, f"`origin` does not exist on model `{PACKAGE_MODEL}`"),
        ({"granularity": "per_line", "line_field": "no_such_lines"}, "`no_such_lines` does not exist"),
        ({"granularity": "per_line", "line_field": "partner_id"}, "`partner_id` on model `stock.picking` is not a list"),
        (
            {"granularity": "per_unit", "line_field": "move_ids", "qty_field": "no_such_quantity"},
            "`no_such_quantity` does not exist on model `stock.move`",
        ),
    )
    for values, reason in refusals:
        refusal = h.refused("zetik.print.rule", "write", [[rule], values])
        assert reason in refusal, f"Expected {reason!r} for {values}, got: {refusal}"
    rows = [{"variable_name": "ship_to", "field_path": "partner_id.no_such_field"}]
    refusal = h.refused("zetik.print.rule", "action_save_visual_mappings", [[rule], rows])
    assert refusals[0][1] in refusal, f"Expected the visual mapper to get the reason, got: {refusal}"
    assert saved() == before, f"Expected an unchanged rule, got: {saved()}"

    h.execute("zetik.print.rule", "write", [[rule], {**mapped_to(""), "active": False}])


def one_label_per_line_or_unit(h: Harness) -> None:
    """A rule can print the lines of a transfer. A path starts from the line, or else from the transfer."""
    # A line has a product. Only the transfer has a tracking reference.
    mapping = {**TRANSFER_LABEL, "ship_to": ("product_id.name", False), "batch_lot": ("carrier_tracking_ref", False)}
    items = ["E2E Line Item 1", "E2E Line Item 2"]
    for granularity, expected in (("per_line", items), ("per_unit", [item for item in items for _ in range(3)])):
        rule = h.create_rule(
            f"{granularity} (E2E)",
            "stock.picking",
            "manual",
            "gs1-a5-pallet",
            mapping,
            granularity=granularity,
            line_field="move_ids",
            qty_field="product_uom_qty",
        )
        picking = h.create_transfer(items, quantity=3, carrier_tracking_ref="TRACK-430")
        printed_before = len(h.labels())
        h.click("stock.picking", "action_zetik_print", picking)
        h.execute("zetik.print.rule", "write", [[rule], {"active": False}])
        (job,) = h.jobs("stock.picking", picking)
        sent = [item["variables"] for item in json.loads(job["payload_json"])]
        assert job["status"] == "completed", f"Expected a completed {granularity} job, got: {job}"
        assert [label["ship_to"] for label in sent] == expected, f"Unexpected {granularity} labels: {sent}"
        assert {label["batch_lot"] for label in sent} == {"TRACK-430"}, f"Unexpected value of the transfer: {sent}"
        printed = len(h.labels()) - printed_before
        assert printed == len(expected), f"Expected {len(expected)} {granularity} labels, got: {printed}"


def print_that_cannot_start(h: Harness) -> None:
    """A rule that cannot print leaves 1 note that says why. Validation goes on, and so do the other rules."""
    with without_the_other_rules(h, "stock.picking", "on_validate", "manual"):
        wrong_path, no_pool, wrong_value, _ = (
            h.create_rule(name, "stock.picking", "on_validate", "gs1-a5-pallet", {**TRANSFER_LABEL, **mapping}, **extra)
            for name, mapping, extra in (
                ("<b>Wrong</b> path (E2E)", {}, {"sequence": 1}),
                ("No pool (E2E)", {}, {"sequence": 2, "default_pool_id": False}),
                ("Wrong value (E2E)", {"case_count": {"field_path": "origin", "formatter": "int"}}, {"sequence": 3}),
                ("Right path (E2E)", {}, {"sequence": 4}),
            )
        )
        break_field_path(wrong_path, "ship_to")
        picking = h.create_transfer(["E2E Unprinted Item"], origin="<i>many</i>")
        printed_before = len(h.labels())
        validate_transfer(h, picking)
        for clicks in (1, 2):
            jobs = [job["status"] for job in h.jobs("stock.picking", picking)]
            assert jobs == ["completed"] * clicks, f"Expected only the jobs of the right rule, got: {jobs}"
            assert len(h.labels()) == printed_before + clicks, "Expected 1 label from the right rule"
            notes = not_started_notes(h, "stock.picking", picking)[3 * (clicks - 1) :]
            assert len(notes) == 3, f"Expected 1 note for each rule that cannot print, got: {notes}"
            expected = (
                ("&lt;b&gt;Wrong&lt;/b&gt; path (E2E)", "`no_such_field`", "`stock.picking`"),
                ("No pool (E2E)", "No Printer Pool"),
                ("Wrong value (E2E)", "&lt;i&gt;many&lt;/i&gt;", "`origin`"),
            )
            for note, texts in zip(notes, expected, strict=True):
                assert all(text in note for text in texts), f"Expected {texts} in the note, got: {note}"
            if clicks == 1:
                # Without a manual rule, the button prints with the rules of the validation.
                h.click("stock.picking", "action_zetik_print", picking)


def pack_with_a_wrong_field_path(h: Harness) -> None:
    """Put in Pack still packs, and the new package gets 1 note."""
    with without_the_other_rules(h, PACKAGE_MODEL, "on_pack"):
        rule = h.create_rule("Wrong pallet path (E2E)", PACKAGE_MODEL, "on_pack", "gs1-a5-pallet", PALLET_LABEL)
        break_field_path(rule, "ship_to")
        picking = h.create_transfer(["E2E Unprinted Pallet Item"])
        h.click("stock.picking", "action_put_in_pack", picking)
        (package,) = h.packed_lines(picking).values()
        assert package and h.jobs(PACKAGE_MODEL, package) == [], "Expected a package without a job"
        (note,) = not_started_notes(h, PACKAGE_MODEL, package)
        assert "Wrong pallet path (E2E)" in note and "`no_such_field`" in note, f"Unexpected note: {note}"


def work_order_with_a_wrong_field_path(h: Harness) -> None:
    """The weigh-and-label panel shows the wrong path, and the manufacturing order gets 1 note."""
    order = create_work_order(h, "E2E Unprinted Cheese")
    with without_the_other_rules(h, "mrp.workorder", "workorder_step"):
        rule = h.create_rule(
            "Wrong work order path (E2E)",
            "mrp.workorder",
            "workorder_step",
            "weigh-and-label",
            {"operator": ("name", False)},
        )
        break_field_path(rule, "operator")
        result = h.execute("mrp.workorder", "action_zetik_weigh_and_label", [[order["workorder"]]], {})
    assert not result["ok"] and h.jobs("mrp.workorder", order["workorder"]) == [], f"Expected no print, got: {result}"
    (note,) = not_started_notes(h, "mrp.production", order["production"])
    for shown in (result["error"], note):
        assert "Wrong work order path (E2E)" in shown and "`no_such_field`" in shown, f"Unexpected reason: {shown}"


def wrong_field_path_from_an_older_version(h: Harness) -> None:
    """A rule saved before Odoo checked the paths survives the update, and its other fields can change."""
    rule = h.create_rule("Older rule (E2E)", "stock.picking", "manual", "gs1-a5-pallet", TRANSFER_LABEL)
    break_field_path(rule, "ship_to")
    update_core_module(core_version())
    # An archived rule would not be found.
    mapping = h.execute(
        "zetik.field.mapping",
        "search_read",
        [[("rule_id", "=", rule), ("rule_id.active", "=", True), ("variable_name", "=", "ship_to")]],
        {"fields": ["field_path"]},
    )[0]
    assert mapping["field_path"] == "no_such_field", f"Expected the path as it was, got: {mapping}"

    def change_mapping(values: dict) -> list:
        return [[rule], {"mapping_ids": [(1, mapping["id"], values)]}]

    h.execute("zetik.print.rule", "write", [[rule], {"name": "Older rule, renamed (E2E)", "sequence": 30}])
    h.execute("zetik.print.rule", "write", change_mapping({"prefix": "To "}))
    refusal = h.refused("zetik.print.rule", "write", change_mapping({"field_path": "no_such_field_either"}))
    assert "`no_such_field_either`" in refusal, f"Expected the new wrong path in the refusal, got: {refusal}"
    h.execute("zetik.print.rule", "write", change_mapping({"field_path": "origin"}))
    h.execute("zetik.print.rule", "write", [[rule], {"active": False}])


def pool_behind_a_dead_relay(h: Harness) -> int:
    """The pool of zetik-edge on a node whose relay does not answer. Only a browser in the warehouse reaches it."""
    if "relay_pool" not in h.records:
        _, issued = h.edge.request_json("POST", "/api/v1/auth/keys", {"name": "E2E relay", "scope": "admin"})
        node = {
            "name": "Relayed Node (E2E)",
            "node_id": "relayed-e2e",
            "connection_mode": "cloud_relay",
            "relay_url": "http://zetik-edge:9",
            "edge_url": EDGE_INTERNAL_URL,
            "api_key": issued["api_key"],
        }
        node_id = h.execute("zetik.edge.node", "create", [node])
        pool = {"name": "Relayed Pool (E2E)", "pool_id": "pool-parcel-labels", "edge_node_id": node_id}
        h.records["relay_pool"] = h.execute("zetik.printer.pool", "create", [pool])
    return h.records["relay_pool"]


def print_from_the_browser(h: Harness, action: dict) -> dict:
    """Do what the browser does with the LAN fallback action of a button. Returns the action that comes next."""
    assert isinstance(action, dict) and action.get("tag") == "zetik_lan_fallback_dispatch", (
        f"Expected the LAN fallback, got: {action}"
    )
    for job in action["params"]["job_ids"]:
        print_job_from_the_browser(h, job)
    return action["params"]["next"]


def print_job_from_the_browser(h: Harness, job: int) -> dict:
    """Print a job over the LAN, and give the answer of zetik-edge to Odoo. Returns what Odoo tells the browser."""
    descriptor = h.click("zetik.print.job", "action_get_lan_fallback_descriptor", job)
    request = urllib.request.Request(
        EDGE_URL + descriptor["endpoint"],
        data=json.dumps(descriptor["body"]).encode("utf-8"),
        headers=descriptor["headers"],
    )
    return h.execute("zetik.print.job", "action_report_lan_fallback_result", [[job], fetch_json(request)])


def print_over_the_lan(h: Harness) -> None:
    """When the relay fails, the button of a package makes the browser print. It then shows the other failures."""
    rules = [
        h.create_rule(
            name, PACKAGE_MODEL, "on_pack", "gs1-a5-pallet", PALLET_LABEL, sequence=20, default_pool_id=pool
        )
        for name, pool in (("Relayed", pool_behind_a_dead_relay(h)), ("Refused", unknown_pool(h)))
    ]
    package = h.execute(PACKAGE_MODEL, "create", [{"name": "PACK-E2E-RELAY"}])
    printed_before = len(h.labels())
    action = h.click(PACKAGE_MODEL, "action_zetik_print", package)
    h.execute("zetik.print.rule", "write", [rules, {"active": False}])
    message = shown_failure(print_from_the_browser(h, action))
    assert "Refused" in message and "Relayed" not in message, f"Expected only the refused print in: {message}"

    jobs = h.jobs(PACKAGE_MODEL, package)
    statuses = [job["status"] for job in jobs]
    assert statuses == ["completed", "completed", "failed"], f"Unexpected jobs: {statuses}"
    # For the browser checks, which reprint both labels.
    h.records["usual_job"], h.records["relayed_job"] = jobs[0]["id"], jobs[1]["id"]
    printed, sscc = h.labels()[printed_before:], package_sscc(h, package)
    assert len(printed) == 2 and all(sscc in label for label in printed), f"Expected 2 labels, got: {len(printed)}"


def new_package_while_zetik_edge_is_unreachable(h: Harness) -> None:
    """Without an SSCC, there is nothing to keep: the button raises the error. The next click prints."""
    package = h.execute(PACKAGE_MODEL, "create", [{"name": "PACK-E2E-UNREACHABLE"}])
    with unreachable_edge(h):
        reason = h.refused(PACKAGE_MODEL, "action_zetik_print", [[package]])
    assert "SSCC-18 allocation/validation failed" in reason, f"Unexpected reason: {reason}"
    assert h.jobs(PACKAGE_MODEL, package) == [], "Expected no job"
    print_package(h, package)


def ledger_integrity(h: Harness) -> None:
    """Every label printed so far must be in a valid ledger."""
    _, ledger = h.edge.request_json("GET", "/api/v1/ledger/verify")
    assert ledger.get("valid") is True, f"Ledger verification failed: {ledger}"
    _, entries = h.edge.request_json("GET", "/api/v1/ledger/entries?from_seq=1&limit=1000")
    # One entry can count several labels: a job with a label for each line has only one entry.
    jobs = {entry["job_id"] for entry in entries if entry["job_id"]}
    counted = sum(h.edge.request_json("GET", f"/api/v1/jobs/{job}")[1]["printed_count"] for job in jobs)
    printed = len(h.labels())
    assert counted == printed, f"Expected {printed} labels in the jobs of the ledger, got: {counted}"


SCENARIOS = (
    # Before any other print: the message comes with the first completed job of the database.
    first_completed_print,
    first_print_from_each_path,
    sscc_pallet_label,
    controlled_reprint,
    pack_from_the_moves_view,
    pack_after_choosing_a_destination,
    pack_with_the_odoo19_options,
    validated_delivery,
    manual_delivery_print,
    duplicates_are_refused,
    operator_rights,
    refused_chatter_note,
    print_without_inventory_rights,
    records_the_operator_cannot_read,
    transfers_without_a_zetik_group,
    signed_webhook,
    work_order,
    weigh_products_sold_by_weight,
    weigh_products_sold_by_unit,
    print_from_the_work_order_form,
    close_an_order_with_a_lot,
    close_an_order_with_serial_numbers,
    close_an_order_without_a_lot,
    upgrade_from_odoo18,
    printer_linked_to_the_delivery_slip,
    routing_order,
    printers_that_do_not_speak_zpl,
    parcel_to_a_postal_code_with_a_space,
    value_that_zetik_edge_refuses,
    retry_after_zetik_edge_was_unreachable,
    one_failure_among_several_rules,
    wrong_field_paths_are_refused,
    print_that_cannot_start,
    pack_with_a_wrong_field_path,
    work_order_with_a_wrong_field_path,
    wrong_field_path_from_an_older_version,
    one_label_per_line_or_unit,
    print_over_the_lan,
    new_package_while_zetik_edge_is_unreachable,
    pack_while_the_print_fails,
    reprint_that_reaches_zetik_edge_later,
    ledger_integrity,
    # After the ledger check: the ledger does not count a label whose printer gave no answer.
    printer_that_does_not_answer,
    failures_that_zetik_edge_already_has,
    failures_shown_at_once,
    failed_reprint,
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
