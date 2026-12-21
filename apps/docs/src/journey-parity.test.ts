import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { sidebar, type SidebarItem } from "./sidebar.mjs";

const srcDir = path.dirname(fileURLToPath(import.meta.url));
const contentRoot = path.join(srcDir, "content/docs");

const EXPECTED_JOURNEY_SECTIONS = [
  { label: "Install", fr: "Installer" },
  { label: "Connect a printer", fr: "Connecter une imprimante" },
  { label: "Design a label", fr: "Concevoir une étiquette" },
  { label: "Print", fr: "Imprimer" },
  { label: "Supervise", fr: "Superviser" },
  { label: "Connect your ERP or machines", fr: "Connecter votre ERP ou vos machines" },
  { label: "Move from your old labels", fr: "Migrer vos anciennes étiquettes" },
  { label: "Use cases", fr: "Cas d'usage" },
  { label: "Reference", fr: "Référence" },
  { label: "Contribute", fr: "Contribuer" },
] as const;

// Synced from docs/migrate in English only; Starlight serves them under /fr/ via fallback.
const SYNCED_EN_ONLY_DIRS = new Set(["migrate"]);

interface PageEntry {
  key: string;
  order: number;
  filePath: string;
}

interface SectionResolution {
  label: string;
  frLabel: string | undefined;
  pages: string[];
  authoredDirs: string[];
  files: PageEntry[];
}

function parseSidebarOrder(markdown: string): number {
  const normalized = markdown.replace(/\r\n/g, "\n");
  if (!normalized.startsWith("---\n")) {
    return Number.POSITIVE_INFINITY;
  }
  const endIdx = normalized.indexOf("\n---\n", 4);
  if (endIdx === -1) {
    return Number.POSITIVE_INFINITY;
  }
  const lines = normalized.slice(4, endIdx).split("\n");
  let inSidebar = false;
  for (const line of lines) {
    if (!inSidebar) {
      if (/^sidebar:\s*$/.test(line)) {
        inSidebar = true;
      }
      continue;
    }
    if (/^\S/.test(line)) {
      break;
    }
    const orderMatch = /^\s+order:\s*(-?\d+(?:\.\d+)?)\s*$/.exec(line);
    if (orderMatch && orderMatch[1] !== undefined) {
      return Number.parseFloat(orderMatch[1]);
    }
  }
  return Number.POSITIVE_INFINITY;
}

function listDocFilesRelative(dir: string, prefix = ""): string[] {
  if (!fs.existsSync(dir)) {
    return [];
  }
  const out: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...listDocFilesRelative(full, rel));
    } else if (entry.isFile() && (entry.name.endsWith(".mdx") || entry.name.endsWith(".md"))) {
      out.push(rel);
    }
  }
  return out.sort();
}

function toPageKey(relFile: string): string {
  return relFile.replace(/\.(mdx|md)$/, "");
}

function resolveDirectoryEntries(localeRoot: string, directory: string): PageEntry[] {
  const fullDir = path.join(localeRoot, directory);
  const relFiles = listDocFilesRelative(fullDir);
  const entries = relFiles.map((rel) => {
    const filePath = path.join(fullDir, rel);
    const body = fs.readFileSync(filePath, "utf-8");
    return {
      key: `${directory}/${toPageKey(rel)}`,
      order: parseSidebarOrder(body),
      filePath,
    };
  });
  entries.sort((a, b) => {
    if (a.order !== b.order) {
      return a.order - b.order;
    }
    return a.key < b.key ? -1 : a.key > b.key ? 1 : 0;
  });
  return entries;
}

function collectSectionPages(
  items: readonly SidebarItem[],
  localeRoot: string,
): { pages: string[]; authoredDirs: string[]; files: PageEntry[] } {
  const pages: string[] = [];
  const authoredDirs: string[] = [];
  const files: PageEntry[] = [];

  for (const item of items) {
    if ("autogenerate" in item) {
      const dir = item.autogenerate.directory;
      if (SYNCED_EN_ONLY_DIRS.has(dir)) {
        continue;
      }
      authoredDirs.push(dir);
      const entries = resolveDirectoryEntries(localeRoot, dir);
      files.push(...entries);
      pages.push(...entries.map((e) => e.key));
    } else if ("items" in item) {
      const nested = collectSectionPages(item.items, localeRoot);
      pages.push(...nested.pages);
      authoredDirs.push(...nested.authoredDirs);
      files.push(...nested.files);
    } else if ("slug" in item) {
      pages.push(item.slug);
    } else if ("link" in item) {
      pages.push(item.link.replace(/^\/fr\//, "/"));
    }
  }

  return { pages, authoredDirs, files };
}

function resolveJourney(
  sidebarConfig: readonly SidebarItem[],
  localeRoot: string,
): SectionResolution[] {
  return sidebarConfig.map((section) => {
    if (!("items" in section)) {
      throw new Error("Top-level sidebar entries must be journey section groups.");
    }
    const collected = collectSectionPages(section.items, localeRoot);
    return {
      label: section.label,
      frLabel: section.translations?.fr,
      pages: collected.pages,
      authoredDirs: collected.authoredDirs,
      files: collected.files,
    };
  });
}

function listAuthoredTopLevelEntries(dir: string, excludeFr: boolean): { dirs: string[]; files: string[] } {
  if (!fs.existsSync(dir)) {
    return { dirs: [], files: [] };
  }
  const dirs: string[] = [];
  const files: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (excludeFr && entry.name === "fr") {
      continue;
    }
    if (SYNCED_EN_ONLY_DIRS.has(entry.name)) {
      continue;
    }
    if (entry.isDirectory()) {
      dirs.push(entry.name);
    } else if (entry.isFile() && (entry.name.endsWith(".mdx") || entry.name.endsWith(".md"))) {
      files.push(entry.name);
    }
  }
  return { dirs: dirs.sort(), files: files.sort() };
}

function validateJourneyParity(
  sidebarConfig: readonly SidebarItem[],
  docsRoot: string,
): string[] {
  const errors: string[] = [];
  const frRoot = path.join(docsRoot, "fr");

  const actualLabels = sidebarConfig.map((section) =>
    "items" in section
      ? { label: section.label, fr: section.translations?.fr }
      : { label: "", fr: undefined },
  );
  if (JSON.stringify(actualLabels) !== JSON.stringify(EXPECTED_JOURNEY_SECTIONS)) {
    errors.push(
      `Sidebar sections do not match expected journey order: got ${JSON.stringify(actualLabels)}`,
    );
  }

  const enSections = resolveJourney(sidebarConfig, docsRoot);
  const frSections = resolveJourney(sidebarConfig, frRoot);

  const registeredDirs = new Set<string>();
  for (let i = 0; i < enSections.length; i += 1) {
    const enSec = enSections[i];
    const frSec = frSections[i];
    if (!enSec || !frSec) {
      continue;
    }
    for (const d of enSec.authoredDirs) {
      if (registeredDirs.has(d)) {
        errors.push(`Authored directory "${d}" is registered more than once in sidebar.mjs`);
      }
      registeredDirs.add(d);
    }
    if (enSec.pages.length === 0) {
      errors.push(`Section "${enSec.label}" has no EN authored pages.`);
    }
    if (JSON.stringify(enSec.pages) !== JSON.stringify(frSec.pages)) {
      errors.push(
        `Section "${enSec.label}" EN/FR mismatch: EN=${JSON.stringify(enSec.pages)} FR=${JSON.stringify(frSec.pages)}`,
      );
    }
  }

  const enTop = listAuthoredTopLevelEntries(docsRoot, true);
  const frTop = listAuthoredTopLevelEntries(frRoot, false);

  for (const file of enTop.files) {
    if (file !== "index.mdx" && file !== "index.md") {
      errors.push(`Orphaned EN top-level page: ${file}`);
    }
  }
  for (const file of frTop.files) {
    if (file !== "index.mdx" && file !== "index.md") {
      errors.push(`Orphaned FR top-level page: fr/${file}`);
    }
  }
  for (const dir of enTop.dirs) {
    if (!registeredDirs.has(dir)) {
      errors.push(`Orphaned EN directory not in any journey section: ${dir}/`);
    }
  }
  for (const dir of frTop.dirs) {
    if (!registeredDirs.has(dir)) {
      errors.push(`Orphaned FR directory not in any journey section: fr/${dir}/`);
    }
  }

  return errors;
}

function writeSyntheticFixture(root: string, files: Record<string, string>): void {
  for (const [rel, content] of Object.entries(files)) {
    const full = path.join(root, rel);
    fs.mkdirSync(path.dirname(full), { recursive: true });
    fs.writeFileSync(full, content, "utf-8");
  }
}

function buildValidSyntheticFiles(): Record<string, string> {
  const dirs = [
    "install",
    "connect-a-printer",
    "design-a-label",
    "print",
    "supervise",
    "connect-your-erp-or-machines",
    "move-from-your-old-labels",
    "use-cases",
    "reference",
    "contribute",
  ];
  const files: Record<string, string> = {
    "index.mdx": "---\ntitle: Home\n---\n",
    "fr/index.mdx": "---\ntitle: Accueil\n---\n",
  };
  for (const dir of dirs) {
    files[`${dir}/index.mdx`] = "---\ntitle: Overview\nsidebar:\n  order: 0\n---\n";
    files[`fr/${dir}/index.mdx`] = "---\ntitle: Présentation\nsidebar:\n  order: 0\n---\n";
  }
  files["install/alpha.mdx"] = "---\ntitle: Alpha\nsidebar:\n  order: 1\n---\n";
  files["fr/install/alpha.mdx"] = "---\ntitle: Alpha FR\nsidebar:\n  order: 1\n---\n";
  files["install/beta.mdx"] = "---\ntitle: Beta\nsidebar:\n  order: 2\n---\n";
  files["fr/install/beta.mdx"] = "---\ntitle: Beta FR\nsidebar:\n  order: 2\n---\n";
  return files;
}

const SYNTHETIC_JOURNEY_SIDEBAR: readonly SidebarItem[] = [
  { label: "Install", translations: { fr: "Installer" }, items: [{ autogenerate: { directory: "install" } }] },
  { label: "Connect a printer", translations: { fr: "Connecter une imprimante" }, items: [{ autogenerate: { directory: "connect-a-printer" } }] },
  { label: "Design a label", translations: { fr: "Concevoir une étiquette" }, items: [{ autogenerate: { directory: "design-a-label" } }] },
  { label: "Print", translations: { fr: "Imprimer" }, items: [{ autogenerate: { directory: "print" } }] },
  { label: "Supervise", translations: { fr: "Superviser" }, items: [{ autogenerate: { directory: "supervise" } }] },
  { label: "Connect your ERP or machines", translations: { fr: "Connecter votre ERP ou vos machines" }, items: [{ autogenerate: { directory: "connect-your-erp-or-machines" } }] },
  { label: "Move from your old labels", translations: { fr: "Migrer vos anciennes étiquettes" }, items: [{ autogenerate: { directory: "move-from-your-old-labels" } }] },
  { label: "Use cases", translations: { fr: "Cas d'usage" }, items: [{ autogenerate: { directory: "use-cases" } }] },
  { label: "Reference", translations: { fr: "Référence" }, items: [{ autogenerate: { directory: "reference" } }] },
  { label: "Contribute", translations: { fr: "Contribuer" }, items: [{ autogenerate: { directory: "contribute" } }] },
];

describe("User-journey sidebar parity — EN and FR", () => {
  it("shows the ten journey sections in exact order with identical EN/FR pages and zero orphans", () => {
    const errors = validateJourneyParity(sidebar as readonly SidebarItem[], contentRoot);
    expect(errors).toEqual([]);
  });

  it("includes EditionBadge on every authored page and locale=\"fr\" on every FR page", () => {
    const enSections = resolveJourney(sidebar as readonly SidebarItem[], contentRoot);
    const frSections = resolveJourney(sidebar as readonly SidebarItem[], path.join(contentRoot, "fr"));

    for (let i = 0; i < enSections.length; i += 1) {
      const enFiles = enSections[i]?.files ?? [];
      const frFiles = frSections[i]?.files ?? [];
      for (const entry of enFiles) {
        const body = fs.readFileSync(entry.filePath, "utf-8");
        expect(body, `EN ${entry.key} missing <EditionBadge />`).toContain("<EditionBadge ");
      }
      for (const entry of frFiles) {
        const body = fs.readFileSync(entry.filePath, "utf-8");
        expect(body, `FR ${entry.key} missing <EditionBadge />`).toContain("<EditionBadge ");
        expect(body, `FR ${entry.key} missing locale="fr" on <EditionBadge />`).toContain(
          'locale="fr"',
        );
      }
    }
  });

  it("fails when a page exists in one locale only", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-journey-one-locale-"));
    try {
      const files = buildValidSyntheticFiles();
      files["print/en-only.mdx"] = "---\ntitle: EN only\nsidebar:\n  order: 1\n---\n";
      writeSyntheticFixture(tmp, files);

      const errors = validateJourneyParity(SYNTHETIC_JOURNEY_SIDEBAR, tmp);
      expect(errors.some((e) => e.includes('Section "Print"') && e.includes("print/en-only"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("fails when a page sits in a different section between EN and FR", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-journey-diff-section-"));
    try {
      const files = buildValidSyntheticFiles();
      files["print/shared-task.mdx"] = "---\ntitle: Task\nsidebar:\n  order: 1\n---\n";
      files["fr/supervise/shared-task.mdx"] = "---\ntitle: Tâche\nsidebar:\n  order: 1\n---\n";
      writeSyntheticFixture(tmp, files);

      const errors = validateJourneyParity(SYNTHETIC_JOURNEY_SIDEBAR, tmp);
      expect(errors.some((e) => e.includes('Section "Print"'))).toBe(true);
      expect(errors.some((e) => e.includes('Section "Supervise"'))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("fails when a page sits at a different position between EN and FR", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-journey-diff-order-"));
    try {
      const files = buildValidSyntheticFiles();
      files["fr/install/alpha.mdx"] = "---\ntitle: Alpha FR\nsidebar:\n  order: 2\n---\n";
      files["fr/install/beta.mdx"] = "---\ntitle: Beta FR\nsidebar:\n  order: 1\n---\n";
      writeSyntheticFixture(tmp, files);

      const errors = validateJourneyParity(SYNTHETIC_JOURNEY_SIDEBAR, tmp);
      expect(errors.some((e) => e.includes('Section "Install"') && e.includes("EN/FR mismatch"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });

  it("fails when a section is reordered or an authored directory is orphaned", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-journey-orphan-"));
    try {
      const files = buildValidSyntheticFiles();
      files["tutorials/orphan.mdx"] = "---\ntitle: Orphan\n---\n";
      writeSyntheticFixture(tmp, files);

      const [first, second, ...rest] = SYNTHETIC_JOURNEY_SIDEBAR;
      if (!first || !second) {
        throw new Error("Expected at least two synthetic journey sections.");
      }
      const swapped = [second, first, ...rest];
      const errors = validateJourneyParity(swapped, tmp);
      expect(errors.some((e) => e.includes("expected journey order"))).toBe(true);
      expect(errors.some((e) => e.includes("Orphaned EN directory") && e.includes("tutorials/"))).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });
});
