/**
 * Works through the module screens of a live Odoo in Chromium: maps a right and a wrong field, prints from the
 * weigh-and-label panel, reprints a job when the print fails and when the browser must print over the
 * LAN, and on Odoo 20 validates a delivery whose slip goes to a printer of Odoo.
 * A console error or an uncaught page error fails the run.
 *
 * `scripts/test-odoo-e2e.sh` runs this after `e2e_dod_runner.py`, which writes the record ids to
 * the file named by ZETIK_E2E_RECORDS. To check another screen, add it to `SCREENS`.
 */
import fs from "node:fs";
import { chromium, type Locator, type Page } from "@playwright/test";
import { failOnErrors, logIn, openContext, requiredEnv } from "./browser.ts";

type Records = Record<string, number>;

interface Screen {
  name: string;
  /** XML ID of a window action on `model`. */
  action: string;
  model: string;
  /** Key of the record to open, as `e2e_dod_runner.py` named it. */
  record: string;
  /** First Odoo version to check, for a screen that older versions do not have. */
  since?: number;
  ready: (page: Page) => Promise<void>;
}

const SCREENS: Screen[] = [
  {
    name: "print rule form with its preview",
    action: "odoo_zetik_print.action_zetik_print_rule",
    model: "zetik.print.rule",
    record: "pallet_rule",
    async ready(page) {
      const sample = page
        .locator(".o_zetik_visual_mapper .card", { hasText: "Test on a Real Record" })
        .locator("select");
      await sample.waitFor();
      if ((await sample.inputValue()) === "") {
        await sample.selectOption({ index: 1 });
      }
      await mapField(page, "ship_to", "name");
      await showWrongField(page, "ship_to", "no_such_field");
    },
  },
  {
    name: "weigh-and-label panel",
    action: "mrp.mrp_workorder_todo",
    model: "mrp.workorder",
    record: "workorder",
    async ready(page) {
      const panel = page.locator(".o_zetik_shopfloor_panel");
      await panel.getByRole("button", { name: "Read Scale" }).click();
      const weight = (await panel.locator(".o_zetik_scale_readout .fw-bold").textContent())?.trim();
      await panel.getByPlaceholder("Lot / Batch override (optional)").fill("LOT-E2E-PANEL");
      await printFromPanel(page, [`NET ${weight}`, "LOT LOT-E2E-PANEL"]);

      // The order is in grams, and the panel asks for kilograms.
      await panel.getByPlaceholder("Manual weight fallback (kg)").fill("2.5");
      await printFromPanel(page, ["NET 2.500 kg", "QTY 2500 g"]);
    },
  },
  {
    name: "user form with the Zetik groups",
    action: "base.action_res_users",
    model: "res.users",
    record: "operator",
    async ready(page) {
      const field = page.getByLabel("Zetik Thermal Printing");
      await field.waitFor();
      // A native list until Odoo 18, then an input that opens a menu.
      const isList = (await field.evaluate((element) => element.tagName)) === "SELECT";
      const current = isList
        ? await field.locator("option:checked").textContent()
        : await field.inputValue();
      if (current?.trim() !== "Zetik Operator") {
        throw new Error(`The user form shows "${current}" instead of the Zetik Operator group`);
      }
      if (!isList) {
        await field.click();
      }
      const choices = isList ? field.locator("option") : page.locator(".o_select_menu_item");
      for (const group of ["Zetik Operator", "Zetik Supervisor", "Zetik Administrator"]) {
        await choices.filter({ hasText: group }).first().waitFor({ state: "attached" });
      }
    },
  },
  {
    name: "delivery whose slip goes to a printer of Odoo",
    action: "stock.action_picking_tree_all",
    model: "stock.picking",
    record: "printer_delivery",
    since: 20,
    ready: validateWithLinkedPrinter,
  },
  {
    name: "reprint window after zetik-edge refuses the print",
    action: "odoo_zetik_print.action_zetik_print_job",
    model: "zetik.print.job",
    record: "usual_job",
    async ready(page) {
      await reprint(page, "Removed Pool (E2E)");
      await page.locator(".o_notification", { hasText: "Controlled Reprint Failed" }).waitFor();
    },
  },
  {
    name: "reprint window after the relay fails",
    action: "odoo_zetik_print.action_zetik_print_job",
    model: "zetik.print.job",
    record: "relayed_job",
    ready: reprintOverTheLan,
  },
];

/** Reprints the job of the open form, on another pool if there is one. The window must close by itself. */
async function reprint(page: Page, pool?: string): Promise<void> {
  await page.getByRole("button", { name: "Reprint Identical", exact: true }).click();
  const dialog = page.getByRole("dialog");
  if (pool) {
    await dialog.locator("div[name=pool_id] input").fill(pool);
    await page.locator(".o-autocomplete--dropdown-item", { hasText: pool }).first().click();
  }
  await selectReason(page, "Damaged Label");
  await dialog.getByRole("button", { name: "Authorize & Reprint Identical" }).click();
  await dialog.waitFor({ state: "detached" });
}

/** A native list until Odoo 18, then an input that opens a menu. */
async function selectReason(page: Page, reason: string): Promise<void> {
  const list = page.getByRole("dialog").locator("div[name=reason] select");
  const input = page.getByRole("dialog").locator("div[name=reason] input");
  await list.or(input).waitFor();
  if ((await list.count()) > 0) {
    await list.selectOption({ label: reason });
    return;
  }
  await input.click();
  await page.locator(".o_select_menu_item", { hasText: reason }).click();
}

/** The browser sends the reprint to zetik-edge by itself, and 1 label comes out. */
async function reprintOverTheLan(page: Page): Promise<void> {
  // Only the containers resolve this host name.
  await page.route("http://zetik-edge:4175/**", async (route) => {
    const { pathname } = new URL(route.request().url());
    const response = await route.fetch({ url: `${requiredEnv("ZETIK_EDGE_URL")}${pathname}` });
    await route.fulfill({ response });
  });
  const printedBefore = (await printedLabels()).length;
  await reprint(page);
  await page.locator(".o_notification", { hasText: "directly over LAN" }).waitFor();
  const printed = (await printedLabels()).length - printedBefore;
  if (printed !== 1) {
    throw new Error(`Expected 1 label from the browser, got ${printed}`);
  }
}

/** Every label that the printer simulator has received, oldest first. */
async function printedLabels(): Promise<string[]> {
  const response = await fetch(`${requiredEnv("PRINTER_SIM_HTTP_URL")}/labels`);
  const { labels } = (await response.json()) as { labels: { payload: string }[] };
  return labels.map((label) => label.payload);
}

/** Points a template variable at an Odoo field: the preview follows, and the saved rule keeps the field. */
async function mapField(page: Page, variable: string, field: string): Promise<void> {
  const mapper = page.locator(".o_zetik_visual_mapper");
  const before = await mapper.locator(".o_zetik_preview_img").getAttribute("src");
  const row = mappingRow(page, variable);
  const path = row.getByPlaceholder("Click Pick...");
  if ((await path.inputValue()) === field) {
    throw new Error(`${variable} already prints ${field}, so this check would prove nothing`);
  }

  await row.getByRole("button", { name: "Pick" }).click();
  const picker = mapper.locator(".o_zetik_field_picker");
  const fields = picker.locator(".list-group-item");
  // Into the first relation and back, through the path at the top of the picker.
  await fields.getByTitle("Traverse Many2one relation").first().click();
  const steps = picker.locator(".btn-link:not(.text-start)");
  await steps.nth(1).waitFor();
  await steps.first().click();
  await steps.nth(1).waitFor({ state: "detached" });
  await picker.getByPlaceholder("Filter fields by name or label...").fill(field);
  const choice = fields.filter({ has: page.locator("code").getByText(field, { exact: true }) });
  await choice.locator(".text-start").click();

  await mapper.locator(`.o_zetik_preview_img:not([src="${before}"])`).waitFor();
  await mapper.getByRole("button", { name: "Save Mappings" }).click();
  await page.getByText("Zetik field mappings saved.").waitFor();
  await mapper.getByText("Unsaved changes").waitFor({ state: "detached" });
  await page.reload();
  const saved = await path.inputValue();
  if (saved !== field) {
    throw new Error(`The rule was saved with "${saved}" for ${variable} instead of "${field}"`);
  }
}

/** Types a field that does not exist. Odoo refuses to save it, and the mapper says why. */
async function showWrongField(page: Page, variable: string, field: string): Promise<void> {
  await mappingRow(page, variable).getByPlaceholder("Click Pick...").fill(field);
  const mapper = page.locator(".o_zetik_visual_mapper");
  await mapper.getByRole("button", { name: "Save Mappings" }).click();
  await page.locator(".o_notification", { hasText: `\`${field}\` does not exist on model` }).waitFor();
  await mapper.getByText("Unsaved changes").waitFor();
}

function mappingRow(page: Page, variable: string): Locator {
  return page
    .locator(".o_zetik_visual_mapper tbody tr")
    .filter({ has: page.getByText(variable, { exact: true }) });
}

/** Clicks "Weigh & Print Label", and checks the barcodes of the 1 label that comes out of the printer. */
async function printFromPanel(page: Page, barcodes: string[]): Promise<void> {
  const printedBefore = (await printedLabels()).length;
  const answered = page.waitForResponse((response) => response.url().includes("action_zetik_weigh_and_label"));
  await page.getByRole("button", { name: "Weigh & Print Label" }).click();
  const answer = await (await answered).text();
  await page.locator(".o_zetik_shopfloor_panel .alert").waitFor();

  const printed = (await printedLabels()).slice(printedBefore);
  if (printed.length !== 1 || !barcodes.every((barcode) => printed[0]?.includes(`^FD${barcode}^FS`))) {
    throw new Error(
      `Expected 1 label with ${barcodes.join(" and ")}, got ${printed.length}: ${printed.join("\n")}. ` +
        `Odoo answered: ${answer}`,
    );
  }
}

/** The barcodes of the 2 print rules in `e2e_dod_runner.py` that match the delivery. */
const PARCEL_SSCCS = ["095212340000000013", "095212340000000037"];

/** Validates a delivery: 1 label for each rule, and 1 slip on the ePOS printer linked to the delivery report. */
async function validateWithLinkedPrinter(page: Page): Promise<void> {
  const slips: string[] = [];
  // The answer that Odoo gives in its own tests: `mockPrinterRequest` in `printer/static/tests/tours/utils.js`.
  await page.route("**/cgi-bin/epos/service.cgi*", async (route) => {
    slips.push(route.request().postData() ?? "");
    await route.fulfill({
      contentType: "application/xml",
      headers: { "Access-Control-Allow-Origin": "*" },
      body: '<response success="true" code=""/>',
    });
  });
  const downloads: string[] = [];
  page.on("request", (request) => {
    if (request.url().includes("/report/download")) {
      downloads.push(request.url());
    }
  });
  const printedBefore = (await printedLabels()).length;

  await page.getByRole("button", { name: "Validate", exact: true }).click();
  // Odoo gives its dialogs no accessible name.
  const wizard = page.getByRole("dialog").filter({ hasText: "Select Printers for" });
  await wizard.locator("div[name=printer_ids] input").fill("E2E Slip Printer");
  await page.locator(".o-autocomplete--dropdown-item", { hasText: "E2E Slip Printer" }).first().click();
  await wizard.locator(".o_tag").waitFor();
  await wizard.getByRole("button", { name: "Print", exact: true }).click();
  // Odoo reloads the form once every document is out.
  await page.locator(".o_statusbar_status [aria-checked=true]", { hasText: "Done" }).waitFor();

  const labels = (await printedLabels()).slice(printedBefore);
  const eachOnce = PARCEL_SSCCS.every((sscc) => labels.filter((label) => label.includes(sscc)).length === 1);
  if (labels.length !== PARCEL_SSCCS.length || !eachOnce) {
    throw new Error(`Expected 1 label for each of ${PARCEL_SSCCS.join(" and ")}, got: ${labels.join("\n")}`);
  }
  const validSlips = slips.filter((slip) => slip.includes("<epos-print")).length;
  if (slips.length !== 1 || validSlips !== 1 || downloads.length > 0) {
    throw new Error(
      `Expected 1 slip on the printer and no download; ` +
        `got ${slips.length} (${validSlips} valid) and ${downloads.length}`,
    );
  }
}

function screenUrl(baseUrl: string, major: number, screen: Screen, id: number): string {
  // Odoo 18 introduced the /odoo/ paths.
  return major >= 18
    ? `${baseUrl}/odoo/action-${screen.action}/${id}`
    : `${baseUrl}/web#action=${screen.action}&model=${screen.model}&view_type=form&id=${id}`;
}

const baseUrl = requiredEnv("ODOO_URL");
const major = Number.parseInt(requiredEnv("ZETIK_ODOO_VERSION"), 10);
const records = JSON.parse(fs.readFileSync(requiredEnv("ZETIK_E2E_RECORDS"), "utf8")) as Records;

const browser = await chromium.launch();
try {
  const { context, errors } = await openContext(browser);

  // Default credentials of the disposable Odoo test database.
  const page = await logIn(context, baseUrl, "admin", "admin");

  for (const screen of SCREENS.filter(({ since }) => major >= (since ?? 0))) {
    const id = records[screen.record];
    if (id === undefined) {
      throw new Error(`No "${screen.record}" record for the ${screen.name}`);
    }
    console.log(`--> ${screen.name}`);
    try {
      // A fresh document: before Odoo 18 the URLs differ by their fragment only.
      await page.goto("about:blank");
      await page.goto(screenUrl(baseUrl, major, screen, id));
      await screen.ready(page);
    } catch (error) {
      // A broken screen usually times out here; the browser errors say why.
      throw new Error([`The ${screen.name} did not work`, ...errors].join("\n"), { cause: error });
    }
  }
  failOnErrors(errors);
  console.log("Browser checks passed without a console error");
} finally {
  await browser.close();
}
