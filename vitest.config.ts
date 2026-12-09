import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  test: {
    environment: "jsdom",
    environmentOptions: {
      jsdom: {
        url: "http://localhost/",
      },
    },
    globals: true,
    setupFiles: ["./vitest.setup.ts"],
    include: [
      "packages/*/src/**/*.test.{ts,tsx}",
      "apps/*/src/**/*.test.{ts,tsx}",
    ],
    css: false,
    // Studio and Station suites render full React trees in jsdom. Under full parallel
    // load (cargo builds, Playwright, other worktrees) unbounded workers starved each
    // other and tripped the 5000 ms default test timeout and Testing Library
    // findBy/waitFor timeouts in unrelated files. Two workers keep CI and local runs
    // on the same footing; the extra timeout headroom absorbs remaining jitter.
    maxWorkers: 2,
    testTimeout: 15_000,
    hookTimeout: 15_000,
  },
});
