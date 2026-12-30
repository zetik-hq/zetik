import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const srcDir = path.dirname(fileURLToPath(import.meta.url));
const contentRoot = path.join(srcDir, "content/docs");
const setupScriptPath = path.resolve(srcDir, "../../../packaging/scripts/zetik-edge-setup.sh");
const parcelTemplatePath = path.resolve(srcDir, "../../../templates-catalog/logistics/parcel-shipping.zetik.json");

function readPage(locale: "en" | "fr", slug: string): string {
  return fs.readFileSync(path.join(contentRoot, locale === "fr" ? "fr" : "", `${slug}.mdx`), "utf-8");
}

function tableRows(text: string): string[][] {
  return text
    .split("\n")
    .filter((line) => /^\s*\| /.test(line) && !/^\s*\| ---/.test(line))
    .map((line) =>
      line
        .trim()
        .slice(1, -1)
        .split("|")
        .map((cell) => cell.trim()),
    );
}

function stepOf(locale: "en" | "fr", slug: string, number: number): string {
  const page = readPage(locale, slug);
  const start = page.indexOf(`\n${number}. **`);
  const end = page.indexOf(`\n${number + 1}. **`);
  expect(start, `${locale} ${slug} must have a step ${number}`).toBeGreaterThan(-1);
  expect(end, `${locale} ${slug} must have a step ${number + 1}`).toBeGreaterThan(start);
  return page.slice(start, end);
}

function installStep(locale: "en" | "fr", slug: string): string {
  return stepOf(locale, `connect-your-erp-or-machines/${slug}`, 1);
}

/** Name that zetik-edge-setup gives to an object, read from the constants at the top of the script. */
function setupName(constant: "POOL_NAME" | "PRINTER_NAME" | "TEMPLATE_NAME" | "POOL_ID"): string {
  const name = new RegExp(`^${constant}="(.+)"$`, "m").exec(fs.readFileSync(setupScriptPath, "utf-8"))?.[1];
  if (!name) throw new Error(`${constant} is missing in ${setupScriptPath}`);
  return name;
}

// Issue #333: only 1.0.0 could not print from documents, so no page may still state that limit.
const DOLIBARR_LIMIT = { en: /do(?:es)? not (?:work|print)/, fr: /ne (?:fonctionnent|fonctionne|impriment|imprime) pas/ } as const;

const TRIGGERS_AND_BUTTON = { en: /5 triggers.*card button/, fr: /5 déclencheurs.*bouton/ } as const;

const A4_BUTTON_ONLY = {
  en: /only applies to the \*\*Print Zetik Labels\*\* button/,
  fr: /ne concerne que le bouton \*\*Print Zetik Labels\*\*/,
} as const;

const A4_NOT_ON_16 = {
  en: /Odoo 16\.0 has no such option/,
  fr: /Odoo 16\.0 n'a pas cette option/,
} as const;

const ODOO_HOSTING = {
  en: /Odoo\.sh or a self-hosted Odoo\. Odoo Online cannot run Zetik/,
  fr: /Odoo\.sh ou un Odoo auto-hébergé\. Odoo Online ne peut pas faire tourner Zetik/,
} as const;

const RESTART_ODOO = { en: /restart Odoo/i, fr: /redémarrez Odoo/i } as const;

const NO_USB = {
  en: /USB printers are not supported/,
  fr: /imprimantes USB ne sont pas prises en charge/,
} as const;

const BARCODE_VARIABLES_NEED_A_VALUE = {
  en: /`gtin`, `postal_code`, and `sscc` are barcodes\. If one of them has no value, the print fails/,
  fr: /`gtin`, `postal_code` et `sscc` sont des codes-barres\. Si l'un d'eux n'a pas de valeur, l'impression échoue/,
} as const;

const ONE_LABEL_PER_RULE = { en: "One label per matching rule.", fr: "Une étiquette par règle applicable." } as const;

const ODOO_SLIP = {
  en: ["The A4 slip, once.", "Nothing.", "The A4 slip, once."],
  fr: ["Le bon A4, une fois.", "Rien.", "Le bon A4, une fois."],
} as const;

const NO_BARCODE_ON_20 = {
  en: /Odoo 20\.0 has the other three/,
  fr: /Odoo 20\.0 a les trois autres/,
} as const;

const NOT_LISTED_YET = { en: /until/i, fr: /tant que/i } as const;

describe.each(["en", "fr"] as const)("ERP connector install channels (%s)", (locale) => {
  it("links the Odoo Apps Store pages, the per-version branches, and the published ZIPs", () => {
    const step = installStep(locale, "odoo");
    expect(step).toContain("Odoo Apps Store");
    expect(step).toContain("(https://github.com/zetik-hq/odoo-zetik-print)");
    for (const branch of ["16.0", "17.0", "18.0", "19.0", "20.0"]) {
      expect(step).toContain(`\`${branch}\``);
      expect(step).toContain(`(https://apps.odoo.com/apps/modules/${branch}/odoo_zetik_print)`);
    }
    expect(step).toContain("(https://github.com/zetik-hq/zetik/releases/latest)");
    expect(step).not.toMatch(NOT_LISTED_YET[locale]);
  });

  // Issue #383: names as Odoo shows them, from the addon manifests of 1.1.0.
  it("names each Odoo module as Odoo shows it, and says that Odoo 20.0 has no Barcode module", () => {
    const step = installStep(locale, "odoo");
    expect(step).toContain("**Thermal Label Printing**");
    for (const [name, technicalName] of [
      ["Thermal Labels: Barcode", "odoo_zetik_print_barcode"],
      ["Thermal Labels: MRP", "odoo_zetik_print_mrp"],
      ["Thermal Labels: Delivery", "odoo_zetik_print_delivery"],
    ]) {
      expect(step).toContain(`**${name}** (\`${technicalName}\``);
    }
    expect(step).not.toContain("Zetik Industrial Thermal Printing");
    expect(step).toMatch(NO_BARCODE_ON_20[locale]);
  });

  it("turns on the Odoo developer mode before it asks for Update Apps List", () => {
    const step = installStep(locale, "odoo");
    const developerMode = step.indexOf("**Activate the developer mode**");
    expect(developerMode).toBeGreaterThan(-1);
    expect(step.indexOf("Update Apps List")).toBeGreaterThan(developerMode);
  });

  // Issue #439: Odoo reads `addons_path` when it starts, so a new folder stays invisible until a restart.
  it("restarts a self-hosted Odoo between the copy of the modules and Update Apps List", () => {
    const step = installStep(locale, "odoo");
    const restart = step.search(RESTART_ODOO[locale]);
    expect(restart).toBeGreaterThan(step.indexOf("`addons_path`"));
    expect(step.indexOf("Update Apps List")).toBeGreaterThan(restart);
  });

  it.each([
    "connect-your-erp-or-machines/odoo",
    "connect-your-erp-or-machines/index",
    "connect-your-erp-or-machines/blurry-odoo-labels",
    "reference/protocols-and-hardware",
  ])("gives Odoo 16 to 20 as the supported versions in %s", (slug) => {
    const page = readPage(locale, slug);
    expect(page).toMatch(/16(?:–| to | à )20/);
    expect(page).not.toMatch(/16(?:–| to | à )19/);
  });

  // Issue #365: the delivery module drops the A4 action on validation; only the button returns it.
  it("ties the Odoo A4 slip to the manual button and points to Odoo's own option from 17.0 on", () => {
    const step = installStep(locale, "odoo");
    expect(step).toMatch(A4_BUTTON_ONLY[locale]);
    expect(step).toMatch(/17\.0.*\*\*Delivery Slip\*\*.*\*\*Hardware\*\*/);
    expect(step).toMatch(A4_NOT_ON_16[locale]);
  });

  it("says which Odoo hosting and printers work before the first step", () => {
    const page = readPage(locale, "connect-your-erp-or-machines/odoo");
    const needs = page.slice(page.indexOf("\n## "), page.indexOf("\n1. **"));
    expect(needs).toMatch(ODOO_HOSTING[locale]);
    for (const language of ["ZPL II", "TSPL2", "SBPL", "DPL"]) {
      expect(needs).toContain(`\`${language}\``);
    }
    expect(needs).toMatch(NO_USB[locale]);
    const prefix = locale === "fr" ? "/fr" : "";
    expect(needs).toContain(`(${prefix}/install/)`);
    expect(needs).toContain(`(${prefix}/reference/edge-rest-api/#`);
  });

  it("explains how an Odoo on another machine reaches Edge before pairing", () => {
    const step = stepOf(locale, "connect-your-erp-or-machines/odoo", 2);
    expect(step).toContain("ZETIK_TRUSTED_PROXY=true");
    expect(step).toContain("--public-edge-url https://");
    expect(step).toContain("/reference/zetik-relay/");
    expect(step).not.toContain("0.0.0.0");
  });

  // Issue #439: a warehouse network often has no public domain, so no public certificate either.
  it("shows how the Odoo server trusts a private certificate, in the order of the commands", () => {
    const step = stepOf(locale, "connect-your-erp-or-machines/odoo", 2);
    const positions = [
      "tls internal",
      "/var/lib/caddy/.local/share/caddy/pki/authorities/local/root.crt",
      "/usr/local/share/ca-certificates/",
      "sudo update-ca-certificates",
    ].map((text) => step.indexOf(text));
    expect(positions).not.toContain(-1);
    expect(positions).toEqual([...positions].sort((a, b) => a - b));
    expect(step).toContain("`/etc/hosts`");
    expect(step).toContain("`REQUESTS_CA_BUNDLE`");
    expect(step.slice(positions.at(-1))).toMatch(RESTART_ODOO[locale]);
  });

  // Docker writes `/etc/hosts` again at each start, and a recreated container loses the certificate.
  it("sets the Edge name of an Odoo container outside of it, before the certificate goes in", () => {
    const step = stepOf(locale, "connect-your-erp-or-machines/odoo", 2);
    const extraHosts = step.indexOf("`extra_hosts`");
    expect(extraHosts).toBeGreaterThan(-1);
    expect(step.indexOf("docker cp zetik-edge-ca.crt")).toBeGreaterThan(extraHosts);
    expect(step).toContain("docker exec -u root");
  });

  it("maps every variable of the parcel template that zetik-edge-setup installs", () => {
    const template = JSON.parse(fs.readFileSync(parcelTemplatePath, "utf-8")) as { variables: Record<string, unknown> };
    const step = stepOf(locale, "connect-your-erp-or-machines/odoo", 4);
    const [header, ...rows] = tableRows(step);
    expect(header?.slice(1)).toEqual(["**Odoo Field Path**", "**Fallback**"]);
    expect(rows.map(([variable]) => variable)).toEqual(
      Object.keys(template.variables)
        .sort()
        .map((name) => `\`${name}\``),
    );
    for (const [variable, fieldPath, fallback] of rows) {
      expect(`${fieldPath}${fallback}`, `${variable} needs a field or a fallback`).not.toBe("");
    }
    for (const label of [setupName("TEMPLATE_NAME"), setupName("POOL_NAME"), "Operation Types Filter", "Payload Format", "Save Mappings"]) {
      expect(step).toContain(`**${label}**`);
    }
    expect(step).toMatch(BARCODE_VARIABLES_NEED_A_VALUE[locale]);
  });

  // A package has no `partner_id`, and it only knows its transfers from Odoo 19.0 on.
  it("gives a path to the SSCC-18 that exists in each Odoo version", () => {
    const lines = stepOf(locale, "connect-your-erp-or-machines/odoo", 4).split("\n");
    const recent = lines.find((line) => line.includes("19.0")) ?? "";
    expect(recent).toContain("20.0");
    expect(recent).toContain("`stock.package`");
    expect(recent).toContain("`picking_ids.partner_id.zip`");
    const older = lines.find((line) => line.includes("16.0")) ?? "";
    expect(older).toContain("18.0");
    expect(older).toContain("`move_line_ids.result_package_id.zetik_sscc`");
  });

  // Issue #381: what an Odoo 20.0 with its own printer module prints next to Zetik.
  it("says what Zetik and the printer module of Odoo 20.0 each do with a delivery", () => {
    const step = stepOf(locale, "connect-your-erp-or-machines/odoo", 5);
    expect(step).toContain("Odoo 20.0");
    expect(step).toContain("`printer`");
    const [, ...rows] = tableRows(step);
    expect(rows).toHaveLength(3);
    expect(rows.map(([, zetik]) => zetik)).toEqual(Array(3).fill(ONE_LABEL_PER_RULE[locale]));
    expect(rows.map(([, , odoo]) => odoo)).toEqual(ODOO_SLIP[locale]);
    expect(step).toContain("ePOS");
    expect(step).toContain("`PDF`");
  });

  it("documents both calls that create and approve a label template", () => {
    const page = readPage(locale, "reference/edge-rest-api");
    expect(page).toContain("http://127.0.0.1:4175/api/v1/templates/parcel-label/commits");
    expect(page).toContain("`APPROVED_PROD`");
    expect(page).toContain("`activate: false`");
  });

  // Issue #383: the short way from a running Edge to a printer that Odoo can use.
  it("registers a printer or the simulator with zetik-edge-setup, then sends the reader to Odoo", () => {
    const page = readPage(locale, "connect-a-printer/add-a-printer");
    const step = stepOf(locale, "connect-a-printer/add-a-printer", 3);
    expect(step).toContain("   zetik-edge-setup 127.0.0.1\n");
    expect(step).toContain("`v1.4.0`");
    expect(step).toContain("`--dpi 300`");
    expect(step).toContain(`**${setupName("POOL_NAME")}**`);
    const prefix = locale === "fr" ? "/fr" : "";
    expect(step).toContain(`(${prefix}/connect-your-erp-or-machines/odoo/)`);
    expect(step, "an admin key on the command line ends up in the shell history").not.toMatch(/zetik-edge-setup.*ztk_/);
    expect(page).toContain(`(${prefix}/reference/cli/#zetik-edge-setup)`);
  });

  it("names the pool and the printer of zetik-edge-setup on the test print page", () => {
    const page = readPage(locale, "connect-a-printer/run-a-test-print");
    expect(page).toContain(`\`${setupName("POOL_ID")}\``);
    expect(page).toContain(`**${setupName("PRINTER_NAME")}**`);
  });

  it("installs the Frappe app from its own repository, not from the Community source tree", () => {
    const step = installStep(locale, "erpnext");
    expect(step).toContain("bench get-app https://github.com/zetik-hq/erpnext_zetik_print\n");
    expect(step).not.toContain("zetik-hq/zetik.git");
    expect(step).toContain("scripts/package-erpnext-addon.py");
    expect(step).toMatch(NOT_LISTED_YET[locale]);
  });

  it("names the Dolistore archive without saying that the listing is live", () => {
    const step = installStep(locale, "dolibarr");
    expect(step).toContain("Dolistore");
    expect(step).toContain("scripts/package-dolibarr-addon.py");
    expect(step).toMatch(NOT_LISTED_YET[locale]);
  });

  it("names the first Dolibarr module version that prints, before the first step", () => {
    const page = readPage(locale, "connect-your-erp-or-machines/dolibarr");
    const intro = page.slice(0, page.indexOf("\n## "));
    expect(intro).toContain("`2.0.0`");
    expect(intro).not.toMatch(DOLIBARR_LIMIT[locale]);
  });

  it("names the directory Dolibarr loads the module from and the one to delete when upgrading", () => {
    const step = installStep(locale, "dolibarr");
    expect(step).toContain("module_zetikprint-<version>.zip");
    expect(step).toContain("`htdocs/custom/zetikprint/`");
    expect(step).toContain("`htdocs/custom/dolibarr_zetik_print/`");
  });

  it("checks the Dolibarr connection with the setup page, not with a printed document", () => {
    const page = readPage(locale, "connect-your-erp-or-machines/dolibarr");
    expect(page).toContain("**Test Zetik Edge Connection**");
    expect(page).not.toContain("printer-test-print-done");
  });

  it.each(["connect-your-erp-or-machines/index", "reference/protocols-and-hardware"])(
    "lists the Dolibarr triggers and card button in the addon table of %s",
    (slug) => {
      const row = readPage(locale, slug)
        .split("\n")
        .find((line) => line.startsWith("|") && line.includes("Dolibarr"));
      expect(row).toMatch(TRIGGERS_AND_BUTTON[locale]);
      expect(row).not.toMatch(DOLIBARR_LIMIT[locale]);
    },
  );

  it("presents Dolibarr as a way to send print jobs, like Odoo and ERPNext", () => {
    const sentenceWith = (slug: string, text: string): string =>
      readPage(locale, slug)
        .split("\n")
        .find((line) => line.includes(text)) ?? "";

    const description = sentenceWith("connect-your-erp-or-machines/index", "description:");
    expect(description).toContain("ERPNext, Dolibarr");

    const pairing = sentenceWith("reference/protocols-and-hardware", "ztk_pair_<base64url>");
    expect(pairing).toContain("Idempotency-Key");
    expect(pairing).not.toMatch(DOLIBARR_LIMIT[locale]);

    expect(readPage(locale, "use-cases/eu-inco-agrifood")).toContain("ERPNext, Dolibarr");
  });
});
