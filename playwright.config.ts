import { defineConfig, devices } from "@playwright/test";

const STUDIO_PORT = Number(process.env["ZETIK_E2E_STUDIO_PORT"] || 4173);
const WEB_PORTAL_PORT = Number(process.env["ZETIK_E2E_WEB_PORTAL_PORT"] || 4174);
const STUDIO_URL = `http://127.0.0.1:${STUDIO_PORT}`;
const WEB_PORTAL_URL = `http://127.0.0.1:${WEB_PORTAL_PORT}`;

export default defineConfig({
  testDir: "./e2e",
  fullyParallel: true,
  forbidOnly: Boolean(process.env["CI"]),
  retries: process.env["CI"] ? 1 : 0,
  workers: Number(process.env["PW_WORKERS"] || 2),
  timeout: 60_000,
  expect: {
    timeout: 15_000,
  },
  reporter: process.env["CI"]
    ? [["github"], ["html", { open: "never" }]]
    : [["list"]],
  use: {
    viewport: { width: 1440, height: 900 },
    trace: "on-first-retry",
    acceptDownloads: true,
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
  ],
  webServer: [
    {
      command: `pnpm --filter @zetik/studio preview --host 127.0.0.1 --port ${STUDIO_PORT} --strictPort`,
      url: STUDIO_URL,
      reuseExistingServer: !process.env["CI"],
      timeout: 60_000,
    },
    {
      command: `pnpm --filter @zetik/web-portal preview --host 127.0.0.1 --port ${WEB_PORTAL_PORT} --strictPort`,
      url: WEB_PORTAL_URL,
      reuseExistingServer: !process.env["CI"],
      timeout: 60_000,
    },
  ],
});
