#!/usr/bin/env node
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import { verifyDist } from "./verify-dist-core.mjs";

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const docsAppRoot = path.resolve(scriptDir, "..");
const repoRoot = path.resolve(docsAppRoot, "../..");
const distDir = path.join(docsAppRoot, "dist");

const result = verifyDist({ distDir, repoRoot });
if (result.errors.length > 0) {
  console.error("DOCS DIST VERIFICATION FAILED:");
  for (const err of result.errors) {
    console.error(`  - ${err}`);
  }
  process.exit(1);
}

console.log(
  `Docs dist verification OK: ${result.htmlFileCount} HTML pages, ${result.checkedInternalLinks} internal links, ${result.checkedTemplateLinks} Studio template deep links, ${result.checkedArchiveLinks} offline docs archive links, ${result.checkedPortalUrls} snapshot URLs verified (zero broken links).`,
);
