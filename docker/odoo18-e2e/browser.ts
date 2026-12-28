/** What the browser scripts of the Odoo harness share. */
import type { Browser, BrowserContext, Page } from "@playwright/test";

export function requiredEnv(name: string): string {
  const value = process.env[name];
  if (!value) {
    throw new Error(`${name} is not set`);
  }
  return value;
}

/** A context, and the errors of all its pages. The array keeps growing. */
export async function openContext(browser: Browser): Promise<{ context: BrowserContext; errors: string[] }> {
  const context = await browser.newContext({ locale: "en-US", viewport: { width: 1280, height: 1000 } });
  context.setDefaultTimeout(60_000);
  const errors = collectErrors(context);
  await proveErrorsAreCaught(context, errors);
  return { context, errors };
}

export function failOnErrors(errors: string[]): void {
  if (errors.length > 0) {
    throw new Error([`${errors.length} browser error(s)`, ...errors].join("\n"));
  }
}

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

/** Opens a page of the context in the Odoo of the harness, logged in and past the loading of the web client. */
export async function logIn(context: BrowserContext, baseUrl: string, login: string, password: string): Promise<Page> {
  const page = await context.newPage();
  await page.goto(`${baseUrl}/web/login?db=zetik_e2e`);
  await page.locator("input[name=login]").fill(login);
  await page.locator("input[name=password]").fill(password);
  await page.locator(".oe_login_buttons button[type=submit]").click();
  await page.locator(".o_main_navbar").waitFor();
  return page;
}
