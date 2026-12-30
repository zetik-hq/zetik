import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const srcDir = path.dirname(fileURLToPath(import.meta.url));
const contentRoot = path.join(srcDir, "content/docs");
const setupScriptPath = path.resolve(srcDir, "../../../packaging/scripts/zetik-edge-setup.sh");

function readDoc(localePrefix: "" | "fr", slug: string): string {
  return fs.readFileSync(path.join(contentRoot, localePrefix, "reference", `${slug}.mdx`), "utf-8");
}

const REFERENCE_SLUGS = [
  "cli",
  "edge-rest-api",
  "zetik-ir",
  "zetik-expr",
  "zetik-relay",
  "architecture-and-storage",
  "security-and-cryptography",
  "protocols-and-hardware",
  "standards-and-optical-quality",
] as const;

describe("Ticket #303 — Reference depth, trimmed CLI, and zetik-relay admin page", () => {
  it.each(["", "fr"] as const)("lists every option and variable of zetik-edge-setup in reference/cli.mdx (%s)", (locale) => {
    const usage = /^usage\(\) \{\n([\s\S]*?)^\}/m.exec(fs.readFileSync(setupScriptPath, "utf-8"))?.[1] ?? "";
    const names = usage.match(/--[a-z]+|ZETIK_[A-Z_]+/g) ?? [];
    expect(names).toContain("ZETIK_ADMIN_KEY");
    const cli = readDoc(locale, "cli");
    const start = cli.indexOf("\n## `zetik-edge-setup`");
    expect(start).toBeGreaterThan(-1);
    const section = cli.slice(start, cli.indexOf("\n---", start));
    for (const name of new Set(names)) {
      expect(section).toContain(name);
    }
  });

  it("trims reference/cli.mdx to user-run tools and drops zetik-image and dev/release flags in EN and FR", () => {
    for (const locale of ["", "fr"] as const) {
      const cli = readDoc(locale, "cli");
      const label = locale ? `fr/reference/cli.mdx` : "reference/cli.mdx";

      expect(cli, `${label} must retain zetik-edge`).toContain("zetik-edge");
      expect(cli, `${label} must retain verify-ledger`).toContain("verify-ledger");
      expect(cli, `${label} must retain assist replay`).toContain("assist replay");
      expect(cli, `${label} must retain import-batch`).toContain("import-batch");
      expect(cli, `${label} must retain zetik-dr`).toContain("zetik-dr");
      expect(cli, `${label} must retain zetik-os update`).toContain("zetik-os");
      expect(cli, `${label} must retain zetik-printer-sim`).toContain("zetik-printer-sim");
      expect(cli, `${label} must link to the zetik-relay admin page`).toContain(
        locale ? "/fr/reference/zetik-relay/" : "/reference/zetik-relay/",
      );

      for (const forbidden of [
        "zetik-image",
        "--self-signed-dev",
        "--loopback-relay",
        "--cert-der",
        "--key-der",
        "--node-token",
        "ZETIK_RELAY_NODE_TOKENS",
        "boot-prepare",
        "boot-assess",
      ]) {
        expect(cli, `${label} must not document ${forbidden}`).not.toContain(forbidden);
      }

      expect(cli, `${label} must not link to removed /adr/ routes`).not.toContain("(/adr/");
      expect(cli, `${label} must not link to removed /ops/ routes`).not.toContain("(/ops/");
    }
  });

  it("documents the four maintainer-approved zetik-relay flags and omits --self-signed-dev in EN and FR", () => {
    for (const locale of ["", "fr"] as const) {
      const relay = readDoc(locale, "zetik-relay");
      const label = locale ? "fr/reference/zetik-relay.mdx" : "reference/zetik-relay.mdx";

      expect(relay, `${label} must carry Community edition badge`).toContain('edition="community"');
      if (locale === "fr") {
        expect(relay, `${label} must localize edition badge`).toContain('locale="fr"');
      }

      for (const required of [
        "--bind",
        "127.0.0.1:8443",
        "--cert-der",
        "--key-der",
        "--node-token",
        "ZETIK_RELAY_NODE_TOKENS",
        "ZETIK_ENV=production",
        "x-zetik-node-token",
        "X25519MLKEM768",
      ]) {
        expect(relay, `${label} missing ${required}`).toContain(required);
      }

      expect(relay, `${label} must omit --self-signed-dev`).not.toContain("--self-signed-dev");
      expect(relay, `${label} must not link to removed /adr/ routes`).not.toContain("(/adr/");
      expect(relay, `${label} must not link to removed /ops/ routes`).not.toContain("(/ops/");
    }
  });

  it("keeps core API, IR, and expression references intact in EN and FR", () => {
    for (const locale of ["", "fr"] as const) {
      for (const slug of ["edge-rest-api", "zetik-ir", "zetik-expr"] as const) {
        const body = readDoc(locale, slug);
        expect(body.length, `${locale}/reference/${slug}.mdx should stay populated`).toBeGreaterThan(
          3000,
        );
      }
    }
  });

  it("provides Reference homes for architecture, security/PQC, protocols/hardware, and standards in EN and FR", () => {
    const requiredBySlug: Record<string, readonly string[]> = {
      "architecture-and-storage": [
        "SQLite WAL",
        "Tokio",
        "zetik-wasm",
        "dm-verity",
        "UnifiedKernelImages=unsigned",
        "Should I create a generation 1 or 2 virtual machine in Hyper-V?",
        "DMTF DSP0243",
        "verify-ova",
        "zetik-image",
        "serial_leases",
        "ZETIK_HUB_CA_MASTER_KEY",
        "packages.zetik.io/community",
        "gh attestation verify",
      ],
      "security-and-cryptography": [
        "print_ledger",
        "Ed25519 + ML-DSA-65",
        "Ed25519 + ML-DSA-87",
        "Ed25519 + SLH-DSA-SHA2-256s",
        "X25519 + ML-KEM-1024",
        "KMAC256",
        "ZTK-DOM",
        "zetik-cold-root-2026-v2.pub",
        ".zlic",
        ".zdiag",
        ".zfix",
        ".zdr",
        "PDF/A-2b",
        "rfid-lock.key",
      ],
      "protocols-and-hardware": [
        "METTLER_TOLEDO_SICS",
        "OHAUS",
        "SARTORIUS",
        "PRECIA_MOLEN",
        "SSCC-96",
        "SGTIN-96",
        "~RV",
        "VOID_RFID",
        '{"stream": {...}}',
        "/close",
        "/certificate.pdf",
        "import-batch",
        "READY_STATUS",
        "odoo_zetik_print",
        "erpnext_zetik_print",
        "X-Zetik-Signature",
        "dolibarr_zetik_print",
        "zetik-bc-xom",
        "CAdxWebServiceXmlCC",
        "OPC_UA",
        "MODBUS_SERVER",
        "SPARKPLUG_B",
        "COGNEX",
        "CODER_DOMINO",
      ],
      "standards-and-optical-quality": [
        "validate_sunrise_2027",
        "validate_eu_battery_passport_2027",
        "dot_pitch_nm",
        "125,000 nm",
        "INCO_STANDARD_MIN_FONT_UM",
        "INCO_SMALL_PACKAGE_MIN_FONT_UM",
        "auto_shrink_min_um",
        "die_cut_bicolor_ghs",
        "PreprintedStockMismatch",
      ],
    };

    for (const locale of ["", "fr"] as const) {
      for (const [slug, tokens] of Object.entries(requiredBySlug)) {
        const body = readDoc(locale, slug);
        const label = locale ? `fr/reference/${slug}.mdx` : `reference/${slug}.mdx`;
        for (const token of tokens) {
          expect(body, `${label} missing ${token}`).toContain(token);
        }
        expect(body, `${label} must not link to removed /adr/ routes`).not.toContain("(/adr/");
        expect(body, `${label} must not link to removed /ops/ routes`).not.toContain("(/ops/");
      }
    }
  });

  it("lists every Reference page in both reference/index.mdx and fr/reference/index.mdx", () => {
    for (const locale of ["", "fr"] as const) {
      const index = readDoc(locale, "index");
      const prefix = locale ? "/fr/reference" : "/reference";
      for (const slug of REFERENCE_SLUGS) {
        expect(index, `${prefix}/index.mdx missing link to ${slug}`).toContain(
          `${prefix}/${slug}/`,
        );
      }
    }
  });
});
