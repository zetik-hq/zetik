/**
 * Opens the module screens of a live Odoo in Chromium, and prints from the weigh-and-label panel.
 * A console error or an uncaught page error fails the run.
 *
 * `scripts/test-odoo-e2e.sh` runs this after `e2e_dod_runner.py`, which writes the record ids to
 * the file named by ZETIK_E2E_RECORDS. To check another screen, add it to `SCREENS`.
 */
import fs from "node:fs";
import { type BrowserContext, chromium, type Page } from "@playwright/test";

type Records = Record<string, number>;

interface Screen {
  name: string;
  /** XML ID of a window action on `model`. */
  action: string;
  model: string;
  /** Key of the record to open, as `e2e_dod_runner.py` named it. */
  record: string;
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
      await page.locator(".o_zetik_preview_img").waitFor();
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
];

function requiredEnv(name: string): string {
  const value = process.env[name];
  if (!value) {
    throw new Error(`${name} is not set`);
  }
  return value;
}

/** Every label that the printer simulator has received, oldest first. */
async function printedLabels(): Promise<string[]> {
  const response = await fetch(`${requiredEnv("PRINTER_SIM_HTTP_URL")}/labels`);
  const { labels } = (await response.json()) as { labels: { payload: string }[] };
  return labels.map((label) => label.payload);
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

/** Collects the errors of every page of the context. The returned array keeps growing. */
function collectErrors(context: BrowserContext): string[] {
  const errors: string[] = [];
  context.on("console", (message) => {
    if (message.type() === "error") {
      errors.push(`console error: ${message.text()} (${message.location().url})`);
    }
  });
  context.on("weberror", (webError) => {
    const error = webError.error();
    errors.push(`uncaught error: ${error.stack ?? error.message}`);
  });
  return errors;
}

/** Without this, a listener that stopped working would look like a clean run. */
async function proveErrorsAreCaught(context: BrowserContext, errors: string[]): Promise<void> {
  const page = await context.newPage();
  const uncaught = context.waitForEvent("weberror");
  await page.evaluate(() => {
    console.error("probe console error");
    setTimeout(() => {
      throw new Error("probe uncaught error");
    }, 0);
  });
  await uncaught;
  await page.close();
  for (const probe of ["probe console error", "probe uncaught error"]) {
    if (!errors.some((error) => error.includes(probe))) {
      throw new Error(`The browser check does not see a "${probe}"`);
    }
  }
  errors.length = 0;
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
  const context = await browser.newContext({ locale: "en-US", viewport: { width: 1280, height: 1000 } });
  context.setDefaultTimeout(60_000);
  const errors = collectErrors(context);
  await proveErrorsAreCaught(context, errors);

  const page = await context.newPage();
  await page.goto(`${baseUrl}/web/login?db=zetik_e2e`);
  // Default credentials of the disposable Odoo test database.
  await page.locator("input[name=login]").fill("admin");
  await page.locator("input[name=password]").fill("admin");
  await page.locator(".oe_login_buttons button[type=submit]").click();
  await page.locator(".o_main_navbar").waitFor();

  for (const screen of SCREENS) {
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
  if (errors.length > 0) {
    throw new Error([`${errors.length} browser error(s)`, ...errors].join("\n"));
  }
  console.log("Browser checks passed without a console error");
} finally {
  await browser.close();
}
