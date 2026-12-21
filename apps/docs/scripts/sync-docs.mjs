#!/usr/bin/env node
import path from "node:path";
import { fileURLToPath } from "node:url";
import { syncDocs } from "./sync-docs-core.mjs";

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const docsAppRoot = path.resolve(scriptDir, "..");
const repoRoot = path.resolve(docsAppRoot, "../..");
const contentDocsDir = path.join(docsAppRoot, "src/content/docs");

const summary = syncDocs({ repoRoot, contentDocsDir });
console.log(
  `Synced docs/: ${summary.migrate.length} migrate (ADRs and internal runbooks excluded).`,
);
