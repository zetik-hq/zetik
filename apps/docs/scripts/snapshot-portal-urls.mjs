#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import {
  PORTAL_URLS_FIXTURE_REL,
  collectBuiltPortalUrls,
} from "./portal-urls.mjs";

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const docsAppRoot = path.resolve(scriptDir, "..");
const repoRoot = path.resolve(docsAppRoot, "../..");
const distDir = path.join(docsAppRoot, "dist");
const fixturePath = path.join(repoRoot, PORTAL_URLS_FIXTURE_REL);

const urls = collectBuiltPortalUrls(distDir);
if (urls.length === 0) {
  console.error(`No portal URLs found in ${distDir}`);
  process.exit(1);
}

fs.mkdirSync(path.dirname(fixturePath), { recursive: true });
fs.writeFileSync(fixturePath, `${JSON.stringify(urls, null, 2)}\n`, "utf-8");
console.log(`Wrote ${urls.length} portal URLs to ${PORTAL_URLS_FIXTURE_REL}`);
