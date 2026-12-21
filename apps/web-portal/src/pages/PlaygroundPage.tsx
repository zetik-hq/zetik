import { Download, ScanBarcode } from "lucide-react";
import { Badge, useI18n } from "@zetik/ui";
import { RouteHero } from "../components/RouteHero.js";
import {
  PortalLink,
  parsePlaygroundScenario,
  usePortalRouter,
  type PlaygroundScenarioId,
} from "../router.js";
import type { PortalPageProps } from "./types.js";
import { PLAYGROUND_DICTIONARY } from "../playground/i18n.js";
import {
  DEFAULT_PLAYGROUND_SCENARIOS,
  PLAYGROUND_SCENARIO_IDS,
} from "../playground/registry.js";
import type { PlaygroundScenarioRegistry } from "../playground/types.js";

export interface PlaygroundPageProps extends PortalPageProps {
  /** Optional scenario override registry for targeted unit tests or downstream extensions. */
  scenarios?: Partial<PlaygroundScenarioRegistry>;
}

const SCENARIO_TAB_COPY: Readonly<
  Record<
    PlaygroundScenarioId,
    {
      indexLabel: string;
      titleKey: "tab1Title" | "tab2Title" | "tab3Title" | "tab4Title";
      summaryKey: "tab1Summary" | "tab2Summary" | "tab3Summary" | "tab4Summary";
    }
  >
> = {
  1: { indexLabel: "01", titleKey: "tab1Title", summaryKey: "tab1Summary" },
  2: { indexLabel: "02", titleKey: "tab2Title", summaryKey: "tab2Summary" },
  3: { indexLabel: "03", titleKey: "tab3Title", summaryKey: "tab3Summary" },
  4: { indexLabel: "04", titleKey: "tab4Title", summaryKey: "tab4Summary" },
};

/**
 * Guided 4-scenario Zetik Playground (`/playground`, `/fr/playground`).
 * Frames the live WebAssembly scenarios inside unified matte graphite Studio chrome
 * synchronized with `?scenario=1..4` via the History API router.
 */
export function PlaygroundPage({ scenarios, ...pageProps }: PlaygroundPageProps) {
  const { t } = useI18n(PLAYGROUND_DICTIONARY);
  const { location, navigate } = usePortalRouter();

  const activeScenario = parsePlaygroundScenario(location.search);
  const mergedScenarios: PlaygroundScenarioRegistry = {
    ...DEFAULT_PLAYGROUND_SCENARIOS,
    ...scenarios,
  };
  const ActiveScenarioComponent = mergedScenarios[activeScenario];
  const activeCopy = SCENARIO_TAB_COPY[activeScenario];

  const handleSelectScenario = (scenarioId: PlaygroundScenarioId) => {
    navigate("playground", { search: `?scenario=${scenarioId}` });
  };

  return (
    <div data-testid="playground-page" className="flex flex-col gap-5">
      <RouteHero
        testId="playground-hero"
        eyebrow={t("pageEyebrow")}
        title={t("pageTitle")}
        subtitle={t("pageSubtitle")}
        meta={
          <Badge variant="neutral" data-testid="playground-active-scenario-badge">
            {t("scenarioBadge", { id: activeScenario })}
          </Badge>
        }
      />

      {/* Unified Studio Chrome Frame containing 4-Scenario Underline Tab Bar & Active Scenario */}
      <div
        data-testid="playground-studio-chrome"
        className="overflow-hidden rounded-[14px] border border-[var(--border-strong)] bg-[var(--surface-1)] shadow-[var(--elevation-2-shadow)]"
      >
        {/* Top Window Chrome Bar */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] bg-[var(--surface-2)] px-4 py-2.5">
          <div className="flex items-center gap-2">
            <div aria-hidden="true" className="flex items-center gap-1.5">
              <span className="h-2.5 w-2.5 rounded-full bg-[var(--color-safety-red)]/85" />
              <span className="h-2.5 w-2.5 rounded-full bg-[var(--color-industrial-amber)]/85" />
              <span className="h-2.5 w-2.5 rounded-full bg-[var(--color-optical-green)]/85" />
            </div>
            <span className="ml-1 font-mono text-xs font-semibold text-[var(--text-primary)]">
              {activeCopy.indexLabel} · {t(activeCopy.titleKey)}
            </span>
            <span className="hidden font-mono text-[11px] text-[var(--text-muted)] sm:inline">
              · i64 µm · zetik-wasm
            </span>
          </div>

          <Badge variant="optical" data-testid="playground-airgap-badge">
            {t("airGapBadge")}
          </Badge>
        </div>

        {/* 4-Scenario Underline Switcher */}
        <div
          role="tablist"
          aria-label={t("pageTitle")}
          className="grid border-b border-[var(--border-subtle)] bg-[var(--surface-0)] sm:grid-cols-2 xl:grid-cols-4"
        >
          {PLAYGROUND_SCENARIO_IDS.map((id) => {
            const active = id === activeScenario;
            const copy = SCENARIO_TAB_COPY[id];
            return (
              <button
                key={id}
                type="button"
                role="tab"
                id={`playground-tab-${id}`}
                aria-selected={active}
                aria-controls="playground-scenario-panel"
                data-testid={`playground-tab-${id}`}
                onClick={() => handleSelectScenario(id)}
                className={`zetik-transition-fast flex min-h-[44px] cursor-pointer flex-col gap-1 border-b-2 px-4 py-3 text-left sm:border-r sm:border-r-[var(--border-subtle)] sm:last:border-r-0 ${
                  active
                    ? "border-b-[var(--color-thermal-orange)] bg-[var(--surface-1)] text-[var(--text-primary)]"
                    : "border-b-transparent bg-[var(--surface-0)] text-[var(--text-secondary)] hover:bg-[var(--surface-1)]/60 hover:text-[var(--text-primary)]"
                }`}
              >
                <span className="font-mono text-[10px] font-semibold uppercase tracking-wide text-[var(--color-thermal-orange-text)]">
                  {copy.indexLabel} · {t("scenarioBadge", { id })}
                </span>
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t(copy.titleKey)}
                </span>
                <span className="text-[11px] leading-snug text-[var(--text-muted)]">
                  {t(copy.summaryKey)}
                </span>
              </button>
            );
          })}
        </div>

        {/* Active Scenario Content Panel */}
        <div
          id="playground-scenario-panel"
          role="tabpanel"
          aria-labelledby={`playground-tab-${activeScenario}`}
          data-testid="playground-scenario-panel"
          className="p-4 sm:p-5"
        >
          <ActiveScenarioComponent {...pageProps} scenarioId={activeScenario} />
        </div>
      </div>

      {/* Bottom Conversion Bar */}
      <section className="flex flex-wrap items-center justify-between gap-4 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] border-l-2 border-l-[var(--color-thermal-orange)] bg-[var(--surface-1)] px-5 py-4">
        <div>
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            {t("bottomCtaTitle")}
          </h2>
          <p className="text-xs text-[var(--text-secondary)]">{t("bottomCtaBody")}</p>
        </div>

        <div className="flex flex-wrap items-center gap-2.5">
          <PortalLink
            to="downloads"
            data-testid="playground-cta-downloads"
            className="zetik-transition-fast zetik-press inline-flex min-h-[44px] items-center justify-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-4 text-xs font-semibold text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
          >
            <Download aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
            {t("bottomCtaDownloads")}
          </PortalLink>

          <PortalLink
            to="checker"
            className="zetik-transition-fast inline-flex min-h-[44px] items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
          >
            <ScanBarcode aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
            {t("bottomCtaChecker")}
          </PortalLink>
        </div>
      </section>
    </div>
  );
}
