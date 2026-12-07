import { useMemo, useState } from "react";
import { Search } from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import {
  filterTemplates,
  getTemplatesCatalog,
  type LoadedCatalogTemplate,
  type TemplateFamilyId,
} from "../../lib/templates-catalog.js";
import { useStudioStoreApi } from "../../store/StudioStoreProvider.js";

const FAMILY_FILTERS: readonly {
  id: "all" | TemplateFamilyId;
  labelKey:
    | "templatesFamilyAll"
    | "templatesFamilyLogistics"
    | "templatesFamilyAgrifood"
    | "templatesFamilyManufacturing"
    | "templatesFamilyChemicals";
}[] = [
  { id: "all", labelKey: "templatesFamilyAll" },
  { id: "logistics", labelKey: "templatesFamilyLogistics" },
  { id: "agrifood", labelKey: "templatesFamilyAgrifood" },
  { id: "manufacturing", labelKey: "templatesFamilyManufacturing" },
  { id: "chemicals-healthcare", labelKey: "templatesFamilyChemicals" },
];

/** 25 Pre-Certified Industrial Templates Gallery powered by build-time bundled catalog manifest. */
export function TemplatesGalleryTab() {
  const { locale, t } = useI18n(STUDIO_DICTIONARY);
  const storeApi = useStudioStoreApi();
  const catalog = useMemo(() => getTemplatesCatalog(), []);
  const [family, setFamily] = useState<"all" | TemplateFamilyId>("all");
  const [query, setQuery] = useState("");

  const filtered = useMemo(
    () => filterTemplates(catalog.templates, { family, query, locale }),
    [catalog.templates, family, query, locale],
  );

  const handleOpenTemplate = (entry: LoadedCatalogTemplate) => {
    const state = storeApi.getState();
    const localizedTitle = locale === "fr" ? entry.title.fr : entry.title.en;
    state.setDpi(entry.target_dpi);
    state.loadDocument(entry.document, entry.sample_data, localizedTitle);
  };

  return (
    <div className="flex flex-1 flex-col gap-2.5 overflow-y-auto p-3">
      {/* Search input */}
      <div className="relative">
        <Search
          className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]"
          strokeWidth={1.75}
        />
        <input
          type="search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          data-testid="template-search-input"
          placeholder={t("templatesSearchPlaceholder")}
          aria-label={t("templatesSearchPlaceholder")}
          className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] py-1.5 pl-8 pr-2.5 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--color-thermal-orange)] focus:outline-none"
        />
      </div>

      {/* Industrial family filter pills */}
      <div className="flex flex-wrap gap-1" role="group" aria-label={t("tabTemplates")}>
        {FAMILY_FILTERS.map((item) => {
          const active = family === item.id;
          return (
            <button
              key={item.id}
              type="button"
              data-testid={`template-family-${item.id}`}
              aria-pressed={active}
              onClick={() => setFamily(item.id)}
              className={`cursor-pointer rounded-[var(--radius-control)] border px-2 py-0.5 text-[11px] font-medium transition-colors ${
                active
                  ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/15 text-[var(--text-primary)]"
                  : "border-[var(--border-subtle)] bg-[var(--surface-2)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              {t(item.labelKey)}
            </button>
          );
        })}
      </div>

      <div className="flex items-center justify-between text-[11px] text-[var(--text-muted)]">
        <span className="font-mono">{t("templatesCount", { count: filtered.length })}</span>
        <Badge variant="optical">Grade A</Badge>
      </div>

      {/* Template cards */}
      {filtered.length === 0 ? (
        <p className="rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] p-3 text-center text-xs text-[var(--text-muted)]">
          {t("templatesNoResults")}
        </p>
      ) : (
        <ul className="flex flex-col gap-2" role="list">
          {filtered.map((entry) => {
            const title = locale === "fr" ? entry.title.fr : entry.title.en;
            const description = locale === "fr" ? entry.description.fr : entry.description.en;
            return (
              <li
                key={entry.id}
                data-testid={`template-card-${entry.id}`}
                className="flex flex-col gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5"
              >
                <div className="flex items-start justify-between gap-2">
                  <span className="text-xs font-semibold leading-snug text-[var(--text-primary)]">
                    {title}
                  </span>
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    data-testid={`template-open-${entry.id}`}
                    onClick={() => handleOpenTemplate(entry)}
                    className="h-6 shrink-0 px-2 text-[11px]"
                  >
                    {t("templatesOpen")}
                  </Button>
                </div>

                <p className="line-clamp-2 text-[11px] leading-snug text-[var(--text-muted)]">
                  {description}
                </p>

                <div className="flex flex-wrap items-center gap-1.5 font-mono text-[10px] text-[var(--text-secondary)]">
                  <span className="rounded bg-[var(--surface-1)] px-1.5 py-0.5">
                    {entry.width_mm} × {entry.height_mm} mm
                  </span>
                  <span className="rounded bg-[var(--surface-1)] px-1.5 py-0.5">
                    {entry.target_dpi} DPI
                  </span>
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
