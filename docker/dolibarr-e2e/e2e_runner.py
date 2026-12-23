#!/usr/bin/env python3
"""Real Dolibarr + zetik-edge + TCP 9100 printer simulator check of the Zetik module.

Started by scripts/test-dolibarr-e2e.sh, which sets COMPOSE_FILE and COMPOSE_PROJECT_NAME.
Every user step goes through the pages a user opens:
1. Install the release ZIP on the module page, then enable the module.
2. Validate a shipment: its label prints with the final reference.
3. Click the print button on the shipment: one more label, even when the form is sent twice.
4. Validate a shipment while the Edge is down: the shipment stays validated, the user is warned,
   and the button prints the label once the Edge is back.
5. Save the module setup with the per-call CSRF token renewal of Dolibarr off, then on. A forged or
   missing token is refused both times.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import urllib.parse
import urllib.request
import uuid
from html.parser import HTMLParser
from http.cookiejar import CookieJar
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "docker" / "odoo18-e2e"))

from e2e_dod_runner import EdgeAdminClient, fetch_json, wait_for_http_ok  # noqa: E402

DOLIBARR_URL = os.environ["DOLIBARR_URL"]
EDGE_URL = os.environ["ZETIK_EDGE_URL"]
PRINTER_SIM_HTTP_URL = os.environ["PRINTER_SIM_HTTP_URL"]
PRINTER_SIM_IP = os.environ["PRINTER_SIM_IP"]

POOL_ID = "dolibarr-e2e-pool"
PRINT_ACTION = "zetik_print_label"
SETUP_PAGE = "/custom/zetikprint/admin/setup.php"
MAX_PAGE_BYTES = 8 * 1024 * 1024
# Throwaway credentials of the disposable stack, same policy as docker/odoo18-e2e.
EDGE_CREDENTIALS = {"username": "e2e-admin", "password": "E2eStrongPassword!2026"}
DOLIBARR_CREDENTIALS = {"username": "admin", "password": "admin"}


class FormParser(HTMLParser):
    """Collects each form of a page with its hidden fields."""

    def __init__(self) -> None:
        super().__init__()
        self.forms: list[dict] = []
        self._open = False

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        attributes = dict(attrs)
        if tag == "form":
            self.forms.append({"action": attributes.get("action") or "", "fields": {}})
            self._open = True
        elif tag == "input" and self._open and attributes.get("type") == "hidden":
            name = attributes.get("name")
            if name:
                self.forms[-1]["fields"][name] = attributes.get("value") or ""

    def handle_endtag(self, tag: str) -> None:
        if tag == "form":
            self._open = False


def form_with(page: str, field: str, value: str) -> dict | None:
    parser = FormParser()
    parser.feed(page)
    return next((form for form in parser.forms if form["fields"].get(field) == value), None)


class DolibarrBrowser:
    """The few browser features the scenario needs: cookies, forms and one file upload."""

    def __init__(self, base_url: str) -> None:
        self.base_url = base_url
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(CookieJar()))

    def _open(self, request: urllib.request.Request) -> str:
        with self.opener.open(request, timeout=60) as resp:
            page = resp.read(MAX_PAGE_BYTES).decode("utf-8", errors="replace")
        if "Fatal error" in page:
            raise AssertionError(f"PHP fatal error on {request.full_url}")
        return page

    def get(self, path: str) -> str:
        return self._open(urllib.request.Request(urllib.parse.urljoin(self.base_url, path)))

    def post(self, path: str, fields: dict[str, str]) -> str:
        data = urllib.parse.urlencode(fields).encode("utf-8")
        return self._open(urllib.request.Request(urllib.parse.urljoin(self.base_url, path), data=data))

    def upload(self, path: str, fields: dict[str, str], file_field: str, file: Path) -> str:
        boundary = uuid.uuid4().hex
        parts = [
            f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'.encode()
            for name, value in fields.items()
        ]
        parts.append(
            f'--{boundary}\r\nContent-Disposition: form-data; name="{file_field}"; '
            f'filename="{file.name}"\r\nContent-Type: application/zip\r\n\r\n'.encode()
            + file.read_bytes()
            + f"\r\n--{boundary}--\r\n".encode()
        )
        return self._open(
            urllib.request.Request(
                urllib.parse.urljoin(self.base_url, path),
                data=b"".join(parts),
                headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
            )
        )

    def token(self, path: str) -> str:
        """CSRF token of a page, valid for the next request."""
        match = re.search(r'name="anti-csrf-newtoken" content="([^"]+)"', self.get(path))
        require(match is not None, f"{path} has no CSRF token")
        return match.group(1)

    def login(self) -> None:
        form = form_with(self.get("/index.php"), "actionlogin", "login")
        require(form is not None, "the Dolibarr login form is missing")
        page = self.post("/index.php?mainmenu=home", {**form["fields"], **DOLIBARR_CREDENTIALS})
        require(form_with(page, "actionlogin", "login") is None, "Dolibarr refused the login")


def require(condition: bool, message: str) -> None:
    if not condition:
        raise AssertionError(message)


def compose(*args: str, stdin: str | None = None) -> str:
    result = subprocess.run(
        ["docker", "compose", *args], input=stdin, capture_output=True, text=True, timeout=180, check=False
    )
    if result.returncode != 0:
        raise RuntimeError(f"docker compose {args[0]} failed: {result.stderr[-2000:]}{result.stdout[-2000:]}")
    return result.stdout


def printed_labels() -> list[str]:
    return [label["payload"] for label in fetch_json(f"{PRINTER_SIM_HTTP_URL}/labels")["labels"]]


def expect_new_labels(before: list[str], count: int, step: str) -> list[str]:
    # The Edge answers after the printer took the label, so there is nothing to wait for.
    new = printed_labels()[len(before):]
    require(len(new) == count, f"{step}: expected {count} new label(s), the printer got {len(new)}")
    return new


def seed_edge() -> EdgeAdminClient:
    wait_for_http_ok(f"{EDGE_URL}/healthz", "zetik-edge")
    edge = EdgeAdminClient(EDGE_URL)
    edge.request_json("POST", "/api/v1/auth/bootstrap", EDGE_CREDENTIALS)
    edge.request_json("POST", "/api/v1/auth/login", EDGE_CREDENTIALS)
    edge.request_json(
        "POST", "/api/v1/pools", {"id": POOL_ID, "name": "Dock 1", "failover_policy": "ACTIVE_STANDBY"}
    )
    edge.request_json(
        "POST",
        f"/api/v1/pools/{POOL_ID}/printers",
        {
            "id": "dolibarr-e2e-printer",
            "name": "Demo Printer 01",
            "host": PRINTER_SIM_IP,
            "port": 9100,
            "protocol": "ZPL",
            "role": "PRIMARY",
            "dpi": 203,
        },
    )
    return edge


def install_module(browser: DolibarrBrowser, archive: Path) -> None:
    form = form_with(browser.get("/admin/modules.php?mode=deploy"), "action", "install")
    require(form is not None, "the module page shows no upload form")
    browser.upload("/admin/modules.php?mode=deploy", form["fields"], "fileinstall", archive)
    compose("exec", "-T", "dolibarr", "test", "-f", "/var/www/html/custom/zetikprint/core/modules/modZetikPrint.class.php")

    token = browser.token("/admin/modules.php?mode=common")
    browser.get(f"/admin/modules.php?mode=common&action=set&value=modZetikPrint&token={token}")
    setup = browser.get(SETUP_PAGE)
    require("Zetik Print Connector Setup" in setup, "the module setup page does not load once enabled")


def validate(browser: DolibarrBrowser, card: str, action: str) -> str:
    """Confirm the validation of a document, as the "Yes" of the confirmation box does."""
    return browser.post(card, {"token": browser.token(card), "action": action, "confirm": "yes"})


def print_form(page: str, card: str) -> dict:
    form = form_with(page, "action", PRINT_ACTION)
    require(form is not None, f"{card} shows no Zetik print button")
    return form


def reference(page: str, prefix: str) -> str:
    match = re.search(rf"\b{prefix}\d{{4}}-\d{{4}}\b", page)
    require(match is not None, f"no final {prefix} reference on the page: the document is not validated")
    return match.group(0)


def check_shipment(browser: DolibarrBrowser, shipment_id: int) -> None:
    card = f"/expedition/card.php?id={shipment_id}"
    require(form_with(browser.get(card), "action", PRINT_ACTION) is None, "a draft shipment shows the print button")

    before = printed_labels()
    page = validate(browser, card, "confirm_valid")
    ref = reference(page, "SH")
    (label,) = expect_new_labels(before, 1, "shipment validation")
    require(ref in label, f"the automatic label does not carry the final reference {ref}")
    require("PROV" not in label, "the automatic label carries the provisional reference")
    require("SAMPLE CUSTOMER 01" in label, f"the automatic label does not name the customer: {label}")
    print(f"    shipment {ref} validated, label printed")

    before = printed_labels()
    form = print_form(browser.get(card), card)
    page = browser.post(form["action"], form["fields"])
    require("The label was printed." in page, "the print button does not confirm the print")
    (label,) = expect_new_labels(before, 1, "print button")
    require(ref in label, f"the label of the button does not carry {ref}")
    print("    print button clicked, label printed")

    before = printed_labels()
    browser.post(form["action"], form["fields"])
    expect_new_labels(before, 0, "same form sent twice")
    print("    same form sent again, nothing printed")


def check_edge_outage(browser: DolibarrBrowser, shipment_id: int) -> None:
    card = f"/expedition/card.php?id={shipment_id}"
    before = printed_labels()
    compose("stop", "zetik-edge")
    page = validate(browser, card, "confirm_valid")
    ref = reference(page, "SH")
    require("The label was not printed" in page, "the user is not warned that the label did not print")
    print(f"    shipment {ref} validated while the Edge was down, user warned")

    compose("start", "zetik-edge")
    wait_for_http_ok(f"{EDGE_URL}/healthz", "zetik-edge")
    expect_new_labels(before, 0, "Edge outage")
    form = print_form(browser.get(card), card)
    browser.post(form["action"], form["fields"])
    (label,) = expect_new_labels(before, 1, "print button after the outage")
    require(ref in label, f"the label printed after the outage does not carry {ref}")
    print("    print button prints the missing label once the Edge is back")


def check_other_cards(browser: DolibarrBrowser, ids: dict) -> None:
    for card in (
        f"/commande/card.php?id={ids['order']}",
        f"/product/card.php?id={ids['product']}",
        f"/mrp/mo_card.php?id={ids['mo']}",
    ):
        before = printed_labels()
        form = print_form(browser.get(card), card)
        browser.post(form["action"], form["fields"])
        expect_new_labels(before, 1, card)
        print(f"    print button works on {card}")


def check_manufacturing_order_change(browser: DolibarrBrowser, mo_id: int) -> None:
    card = f"/mrp/mo_card.php?id={mo_id}"
    before = printed_labels()
    browser.post(card, {"token": browser.token(card), "action": "update", "label": "Demo Granola night batch"})
    (label,) = expect_new_labels(before, 1, "manufacturing order change")
    require("Demo Granola night batch" in label, "the label does not carry the changed manufacturing order")
    require("DEMO-GRANOLA-500" in label, f"the manufacturing order label does not name the product: {label}")
    print("    manufacturing order changed, label printed")


def check_stock_movement(browser: DolibarrBrowser, product_id: int, warehouse_id: int) -> None:
    page = f"/product/stock/product.php?id={product_id}"
    before = printed_labels()
    browser.post(
        page,
        {
            "token": browser.token(page),
            "action": "correct_stock",
            "id_entrepot": str(warehouse_id),
            "nbpiece": "12",
            "mouvement": "0",
            "label": "Demo stock count",
        },
    )
    (label,) = expect_new_labels(before, 1, "stock movement")
    require("Demo stock count" in label, "the label does not carry the stock movement")
    require("DEMO-GRANOLA-500" in label, f"the stock movement label does not name the product: {label}")
    print("    stock corrected, label printed")


def set_dolibarr_option(name: str, value: str) -> None:
    script = f"""<?php
define('NOSESSION', 1);
require '/var/www/html/master.inc.php';
require_once DOL_DOCUMENT_ROOT . '/core/lib/admin.lib.php';
exit(dolibarr_set_const($db, '{name}', '{value}', 'chaine', 0, '', 1) > 0 ? 0 : 1);
"""
    compose("exec", "-T", "dolibarr", "php", stdin=script)


def saved_default_pool(browser: DolibarrBrowser) -> str:
    match = re.search(r'name="zetik_default_pool_id"[^>]*value="([^"]*)"', browser.get(SETUP_PAGE))
    require(match is not None, "the setup page has no default pool field")
    return match.group(1)


def save_default_pool(browser: DolibarrBrowser, pool_id: str, **overrides: str) -> str:
    form = form_with(browser.get(SETUP_PAGE), "action", "save_config")
    require(form is not None, "the setup page has no configuration form")
    return browser.post(SETUP_PAGE, {**form["fields"], "zetik_default_pool_id": pool_id, **overrides})


def check_setup_csrf(browser: DolibarrBrowser) -> None:
    """Saves the setup, which clears the Edge address: nothing can print after this step."""
    for renewal, state in (("0", "off"), ("1", "on")):
        set_dolibarr_option("MAIN_SECURITY_CSRF_TOKEN_RENEWAL_ON_EACH_CALL", renewal)
        pool_id = f"pool-renewal-{state}"
        save_default_pool(browser, pool_id)
        require(saved_default_pool(browser) == pool_id, f"token renewal {state}: the setup form saves nothing")

        # Dolibarr refuses these requests before the module runs. Without its check, the module must refuse them.
        set_dolibarr_option("MAIN_SECURITY_CSRF_WITH_TOKEN", "0")
        for case, token in (("forged", "0" * 32), ("missing", "")):
            page = save_default_pool(browser, "pool-refused", token=token)
            require("Invalid or missing CSRF token" in page, f"token renewal {state}: no error for a {case} token")
            require(saved_default_pool(browser) == pool_id, f"token renewal {state}: a {case} token saved the setup")
        set_dolibarr_option("MAIN_SECURITY_CSRF_WITH_TOKEN", "2")
        print(f"    token renewal {state}: setup saved, forged and missing tokens refused")


def main() -> int:
    archive = Path(sys.argv[1])
    print("==> Seeding the Edge", flush=True)
    edge = seed_edge()
    _, pairing = edge.request_json(
        "POST",
        "/api/v1/auth/pairing-keys",
        {"name": "dolibarr-e2e", "edge_url": "http://zetik-edge:4175", "ttl_seconds": 600},
    )

    print(f"==> Installing {archive.name} through the Dolibarr module page", flush=True)
    wait_for_http_ok(f"{DOLIBARR_URL}/index.php", "dolibarr")
    browser = DolibarrBrowser(DOLIBARR_URL)
    browser.login()
    install_module(browser, archive)

    print("==> Creating the documents", flush=True)
    seed_input = json.dumps({"pairing_key": pairing["pairing_key"], "pool_id": POOL_ID})
    seeded = compose("exec", "-T", "dolibarr", "php", "/opt/dolibarr-e2e/seed.php", stdin=seed_input)
    ids = json.loads(seeded.strip().splitlines()[-1])

    print("==> Validating a shipment, then using its print button", flush=True)
    check_shipment(browser, ids["shipments"][0])
    print("==> Using the print button on the other cards", flush=True)
    check_other_cards(browser, ids)
    print("==> Changing a manufacturing order", flush=True)
    check_manufacturing_order_change(browser, ids["mo"])
    print("==> Correcting a stock level", flush=True)
    check_stock_movement(browser, ids["product"], ids["warehouse"])
    print("==> Validating a shipment while the Edge is down", flush=True)
    check_edge_outage(browser, ids["shipments"][1])
    print("==> Saving the module setup", flush=True)
    check_setup_csrf(browser)
    return 0


if __name__ == "__main__":
    sys.exit(main())
