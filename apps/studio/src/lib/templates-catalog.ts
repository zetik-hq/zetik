import type { Locale } from "@zetik/ui";
import type { LabelDocument, SupportedDpi } from "@zetik/wasm-client";
import rawManifest from "../../../../templates-catalog/manifest.json";

export type TemplateFamilyId =
  | "logistics"
  | "agrifood"
  | "manufacturing"
  | "chemicals-healthcare";

export interface LocalizedText {
  en: string;
  fr: string;
}

export interface TemplateFamilyInfo {
  id: TemplateFamilyId;
  title: LocalizedText;
  description: LocalizedText;
}

export interface CatalogManifestEntry {
  id: string;
  family: TemplateFamilyId;
  path: string;
  title: LocalizedText;
  description: LocalizedText;
  width_mm: number;
  height_mm: number;
  target_dpi: SupportedDpi;
  regulatory_profile: string;
  audit_regulatory_profile: string | null;
  validation_profile: string;
  reference_date: string;
  holiday_country: string;
  tags: string[];
  sample_data: Record<string, unknown>;
}

interface RawCatalogManifest {
  schema_version: string;
  catalog_id: string;
  families: TemplateFamilyInfo[];
  templates: CatalogManifestEntry[];
}

export interface LoadedCatalogTemplate extends CatalogManifestEntry {
  document: LabelDocument;
}

export interface TemplatesCatalog {
  schemaVersion: string;
  catalogId: string;
  families: TemplateFamilyInfo[];
  templates: LoadedCatalogTemplate[];
}

export interface TemplateFilterOptions {
  family: "all" | TemplateFamilyId;
  query: string;
  locale: Locale;
}

// Build-time eager static bundle of all 25 pre-certified Zetik IR templates (zero runtime network calls).
const TEMPLATE_MODULES = import.meta.glob<LabelDocument>(
  "../../../../templates-catalog/**/*.zetik.json",
  {
    eager: true,
    import: "default",
  },
);

let cachedCatalog: TemplatesCatalog | null = null;

function resolveBundledDocument(relativePath: string): LabelDocument {
  const normalizedTarget = relativePath.replace(/^\.?\//, "");
  for (const [moduleKey, doc] of Object.entries(TEMPLATE_MODULES)) {
    if (moduleKey.endsWith(`/${normalizedTarget}`)) {
      return doc;
    }
  }
  throw new Error(`Bundled template document not found for manifest path: ${relativePath}`);
}

/** Returns the 25 pre-certified industrial templates catalog bundled at build time. */
export function getTemplatesCatalog(): TemplatesCatalog {
  if (cachedCatalog) {
    return cachedCatalog;
  }

  const manifest = rawManifest as unknown as RawCatalogManifest;
  const templates: LoadedCatalogTemplate[] = manifest.templates.map((entry) => ({
    ...entry,
    document: resolveBundledDocument(entry.path),
  }));

  cachedCatalog = {
    schemaVersion: manifest.schema_version,
    catalogId: manifest.catalog_id,
    families: manifest.families,
    templates,
  };
  return cachedCatalog;
}

/** Looks up a single pre-certified template by its manifest ID. */
export function getTemplateById(id: string): LoadedCatalogTemplate | undefined {
  return getTemplatesCatalog().templates.find((entry) => entry.id === id);
}

/** Filters templates by industrial family and case-insensitive search query. */
export function filterTemplates(
  templates: readonly LoadedCatalogTemplate[],
  options: TemplateFilterOptions,
): LoadedCatalogTemplate[] {
  const normalizedQuery = options.query.trim().toLowerCase();

  return templates.filter((entry) => {
    if (options.family !== "all" && entry.family !== options.family) {
      return false;
    }
    if (normalizedQuery === "") {
      return true;
    }

    const haystack = [
      entry.id,
      entry.title.en,
      entry.title.fr,
      entry.description.en,
      entry.description.fr,
      entry.regulatory_profile,
      `${entry.width_mm}x${entry.height_mm}`,
      `${entry.target_dpi}dpi`,
      ...entry.tags,
    ]
      .join(" ")
      .toLowerCase();

    return haystack.includes(normalizedQuery);
  });
}
