/**
 * Waits, as one Odoo user, for the one-time message of the first completed print.
 *
 * `first_completed_print` in `e2e_dod_runner.py` starts this and prints between its steps. The two
 * talk in lines: this script says "ready", then "seen", and the runner answers "printed again".
 */
import { once } from "node:events";
import { createInterface } from "node:readline";
import { chromium } from "@playwright/test";
import { failOnErrors, logIn, openContext, requiredEnv } from "./browser.ts";

const DISCUSSION_URL = "https://github.com/zetik-hq/zetik/discussions/1";
/**
 * Long enough for Odoo to deliver a message, which takes well under a second. The runner counts the
 * messages that Odoo sent, so a slow delivery cannot hide a second one.
 */
const SETTLE_MS = 3_000;

const baseUrl = requiredEnv("ODOO_URL");
const runner = createInterface({ input: process.stdin });

const browser = await chromium.launch();
try {
  const { context, errors } = await openContext(browser);

  const outside: string[] = [];
  context.on("request", (request) => {
    const url = new URL(request.url());
    if (url.protocol.startsWith("http") && url.origin !== new URL(baseUrl).origin) {
      outside.push(request.url());
    }
  });
  await context.route("https://github.com/**", (route) => route.fulfill({ body: "The Discussion" }));

  const page = await logIn(context, baseUrl, requiredEnv("ZETIK_E2E_LOGIN"), requiredEnv("ZETIK_E2E_PASSWORD"));
  const message = page.locator(".o_notification", { hasText: "oss@zetik.io" });
  await page.waitForTimeout(SETTLE_MS);
  if ((await message.count()) > 0) {
    throw new Error("The message is there before the first completed print");
  }
  console.log("ready");

  await message.waitFor();
  await page.waitForTimeout(SETTLE_MS);
  if ((await message.count()) !== 1) {
    throw new Error(`Expected the message once, got it ${await message.count()} times`);
  }
  // Odoo 20 hides the lines of a notification after the second one.
  const isCut = await message
    .locator(".o_notification_content")
    .evaluate((content) => content.scrollHeight > content.clientHeight + 1);
  if (isCut) {
    throw new Error(`Odoo cuts the message: ${await message.innerText()}`);
  }
  if (outside.length > 0) {
    throw new Error(`The browser called another server: ${outside.join(", ")}`);
  }

  const opened = context.waitForEvent("page");
  await message.getByRole("button", { name: "Open the Discussion" }).click();
  const discussion = await opened;
  await discussion.waitForURL(DISCUSSION_URL);
  await discussion.close();
  await message.locator(".o_notification_close").click();
  await message.waitFor({ state: "detached" });
  const printedAgain = once(runner, "line");
  console.log("seen");

  await printedAgain;
  await page.waitForTimeout(SETTLE_MS);
  const countAfter = await message.count();
  await page.reload();
  await page.locator(".o_main_navbar").waitFor();
  await page.waitForTimeout(SETTLE_MS);
  if (countAfter + (await message.count()) > 0) {
    throw new Error("The message came back after a later print");
  }
  failOnErrors(errors);
} finally {
  runner.close();
  await browser.close();
}
