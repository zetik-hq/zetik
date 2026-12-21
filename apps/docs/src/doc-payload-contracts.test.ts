import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const THIS_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(THIS_DIR, "../../..");
const DOCS_CONTENT_DIR = path.join(REPO_ROOT, "apps/docs/src/content/docs");
const MIGRATIONS_RS = path.join(REPO_ROOT, "crates/zetik-edge/src/migrations.rs");
const TRANSPORT_RS = path.join(REPO_ROOT, "crates/zetik-spool/src/transport.rs");

interface RustDocContracts {
  failoverPolicies: ReadonlySet<string>;
  payloadFormats: ReadonlySet<string>;
}

interface DocFile {
  relPath: string;
  content: string;
}

function toScreamingSnakeCase(variant: string): string {
  return variant
    .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
    .replace(/([A-Z]+)([A-Z][a-z])/g, "$1_$2")
    .toUpperCase();
}

function parseFailoverPoliciesFromMigrations(source: string): Set<string> {
  const match = /CHECK\s*\(\s*failover_policy\s+IN\s*\(([^)]+)\)\s*\)/i.exec(source);
  if (!match?.[1]) {
    throw new Error("Could not find CHECK (failover_policy IN (...)) in migrations.rs");
  }
  const values = new Set<string>();
  for (const valMatch of match[1].matchAll(/'([^']+)'/g)) {
    if (valMatch[1]) {
      values.add(valMatch[1]);
    }
  }
  if (values.size === 0) {
    throw new Error("Parsed zero failover_policy values from migrations.rs");
  }
  return values;
}

function parsePayloadFormatsFromTransport(source: string): Set<string> {
  const enumMatch =
    /#\[serde\(\s*rename_all\s*=\s*"SCREAMING_SNAKE_CASE"\s*\)\]\s*pub\s+enum\s+PayloadFormat\s*\{([^}]+)\}/.exec(
      source,
    );
  if (!enumMatch?.[1]) {
    throw new Error(
      'Could not find #[serde(rename_all = "SCREAMING_SNAKE_CASE")] pub enum PayloadFormat in transport.rs',
    );
  }
  const values = new Set<string>();
  for (const rawLine of enumMatch[1].split("\n")) {
    const line = rawLine.replace(/\/\/.*$/, "").trim();
    if (!line || line.startsWith("#[")) {
      continue;
    }
    const variantMatch = /^([A-Z][A-Za-z0-9]*)\s*,/.exec(line);
    if (variantMatch?.[1]) {
      values.add(toScreamingSnakeCase(variantMatch[1]));
    }
  }
  if (values.size === 0) {
    throw new Error("Parsed zero PayloadFormat variants from transport.rs");
  }
  return values;
}

function loadRustDocContracts(): RustDocContracts {
  const migrationsSource = fs.readFileSync(MIGRATIONS_RS, "utf8");
  const transportSource = fs.readFileSync(TRANSPORT_RS, "utf8");
  return {
    failoverPolicies: parseFailoverPoliciesFromMigrations(migrationsSource),
    payloadFormats: parsePayloadFormatsFromTransport(transportSource),
  };
}

function collectDocFiles(dir: string, baseDir = dir): DocFile[] {
  const results: DocFile[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const fullPath = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...collectDocFiles(fullPath, baseDir));
    } else if (entry.isFile() && /\.(md|mdx)$/i.test(entry.name)) {
      results.push({
        relPath: path.relative(baseDir, fullPath).split(path.sep).join("/"),
        content: fs.readFileSync(fullPath, "utf8"),
      });
    }
  }
  return results.sort((a, b) => a.relPath.localeCompare(b.relPath));
}

function extractCurlCommands(content: string): Array<{ line: number; command: string }> {
  const lines = content.split("\n");
  const commands: Array<{ line: number; command: string }> = [];

  for (let i = 0; i < lines.length; i += 1) {
    const rawLine = lines[i] ?? "";
    const trimmed = rawLine.trim();
    if (!/^curl(?:\s|$)/.test(trimmed)) {
      continue;
    }
    const startLine = i + 1;
    const parts: string[] = [];
    let inSingleQuote = false;
    let current = rawLine;

    for (;;) {
      parts.push(current.trim().replace(/\\$/, "").trim());
      for (let c = 0; c < current.length; c += 1) {
        if (current[c] === "'") {
          inSingleQuote = !inSingleQuote;
        }
      }
      const continues = inSingleQuote || current.trimEnd().endsWith("\\");
      if (!continues || i + 1 >= lines.length) {
        break;
      }
      i += 1;
      current = lines[i] ?? "";
    }
    commands.push({ line: startLine, command: parts.join(" ") });
  }
  return commands;
}

function checkDocPayloadContracts(files: readonly DocFile[], contracts: RustDocContracts): string[] {
  const errors: string[] = [];

  const failoverRe = /\\?"failover_policy\\?"\s*:\s*\\?"([^"\\]+)\\?"/g;
  const formatRe = /\\?"format\\?"\s*:\s*\\?"([^"\\]+)\\?"/g;
  const pdfOutputRe = /(?:^|\s)(?:-o|--output)(?:\s+|=)["']?[^"'\s]*\.pdf["']?(?=\s|$)/i;
  const streamKeyRe = /\\?"stream\\?"\s*:/;
  const tenantIdKeyRe = /\\?"tenant_id\\?"\s*:/;

  for (const file of files) {
    const lines = file.content.split("\n");
    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i] ?? "";
      for (const match of line.matchAll(failoverRe)) {
        const value = match[1];
        if (value && !contracts.failoverPolicies.has(value)) {
          errors.push(
            `${file.relPath}:${i + 1}: invalid failover_policy "${value}" (allowed: ${[...contracts.failoverPolicies].sort().join(", ")})`,
          );
        }
      }
      for (const match of line.matchAll(formatRe)) {
        const value = match[1];
        if (value && !contracts.payloadFormats.has(value)) {
          errors.push(
            `${file.relPath}:${i + 1}: invalid print PayloadFormat "${value}" (allowed: ${[...contracts.payloadFormats].sort().join(", ")})`,
          );
        }
      }
    }

    for (const { line, command } of extractCurlCommands(file.content)) {
      if (command.includes("/api/v1/migrate/import")) {
        if (!streamKeyRe.test(command)) {
          errors.push(
            `${file.relPath}:${line}: POST /api/v1/migrate/import curl example must wrap payload inside "stream"`,
          );
        }
      }

      if (/\/api\/v1\/compliance\/qualification\/(?:iq|oq)(?:[\s"'?]|$)/.test(command)) {
        if (!tenantIdKeyRe.test(command)) {
          errors.push(
            `${file.relPath}:${line}: POST /api/v1/compliance/qualification/{iq,oq} curl example must send tenant_id in JSON body`,
          );
        }
        if (pdfOutputRe.test(command)) {
          errors.push(
            `${file.relPath}:${line}: POST /api/v1/compliance/qualification/{iq,oq} returns JSON, must not save output as *.pdf`,
          );
        }
      }

      if (command.includes("/api/v1/compliance/inspection/search")) {
        if (!/[?&]tenant_id=/.test(command)) {
          errors.push(
            `${file.relPath}:${line}: GET /api/v1/compliance/inspection/search curl example must include tenant_id query parameter`,
          );
        }
      }
    }
  }

  return errors;
}

describe("doc REST and SQLite payload contracts", () => {
  const contracts = loadRustDocContracts();

  it("loads canonical allowed enums directly from Rust source", () => {
    expect([...contracts.failoverPolicies].sort()).toEqual(["ACTIVE_STANDBY", "LOAD_BALANCED"]);
    expect([...contracts.payloadFormats].sort()).toEqual(["DPL", "PDF", "SBPL", "TSPL2", "ZPL2"]);
  });

  it("validates every EN and FR docs page against Rust payload contracts", () => {
    const files = collectDocFiles(DOCS_CONTENT_DIR);
    expect(files.length).toBeGreaterThan(0);
    expect(checkDocPayloadContracts(files, contracts)).toEqual([]);
  });

  it("fails on invalid failover_policy values", () => {
    const errors = checkDocPayloadContracts(
      [{ relPath: "synthetic.mdx", content: '{"failover_policy": "AUTOMATIC"}' }],
      contracts,
    );
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain("AUTOMATIC");
  });

  it("fails on invalid PayloadFormat values", () => {
    const errors = checkDocPayloadContracts(
      [{ relPath: "synthetic.mdx", content: '{"format": "ZPL"}' }],
      contracts,
    );
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain('"ZPL"');
  });

  it("fails when POST /api/v1/migrate/import omits the stream wrapper", () => {
    const snippet = [
      'curl -fsS -X POST "$EDGE/api/v1/migrate/import" \\',
      '  -H "Content-Type: application/json" \\',
      `  -d '{"name": "label.zpl", "text": "^XA^XZ"}'`,
    ].join("\n");
    const errors = checkDocPayloadContracts([{ relPath: "synthetic.mdx", content: snippet }], contracts);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain('"stream"');
  });

  it("fails when qualification iq/oq saves as PDF or omits tenant_id", () => {
    const pdfSnippet =
      'curl -fsS -X POST -d "{\\"tenant_id\\":\\"$TENANT_ID\\"}" "$HUB/api/v1/compliance/qualification/iq" -o iq.pdf';
    const pdfErrors = checkDocPayloadContracts(
      [{ relPath: "synthetic.mdx", content: pdfSnippet }],
      contracts,
    );
    expect(pdfErrors).toHaveLength(1);
    expect(pdfErrors[0]).toContain("*.pdf");

    const missingTenantSnippet =
      'curl -fsS -X POST -H "Content-Type: application/json" "$HUB/api/v1/compliance/qualification/oq" -o oq.json';
    const tenantErrors = checkDocPayloadContracts(
      [{ relPath: "synthetic.mdx", content: missingTenantSnippet }],
      contracts,
    );
    expect(tenantErrors).toHaveLength(1);
    expect(tenantErrors[0]).toContain("tenant_id");
  });

  it("fails when inspection search omits tenant_id", () => {
    const snippet = 'curl -fsS "$HUB/api/v1/compliance/inspection/search?lot=AVF2649"';
    const errors = checkDocPayloadContracts([{ relPath: "synthetic.mdx", content: snippet }], contracts);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain("tenant_id");
  });
});
