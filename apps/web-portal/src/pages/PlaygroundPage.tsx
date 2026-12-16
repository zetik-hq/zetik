import { Badge, useI18n } from "@zetik/ui";
import {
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
      titleKey: "tab1Title" | "tab2Title" | "tab3Title" | "tab4Title";
      summaryKey: "tab1Summary" | "tab2Summary" | "tab3Summary" | "tab4Summary";
    }
  >
> = {
  1: { titleKey: "tab1Title", summaryKey: "tab1Summary" },
  2: { titleKey: "tab2Title", summaryKey: "tab2Summary" },
  3: { titleKey: "tab3Title", summaryKey: "tab3Summary" },
  4: { titleKey: "tab4Title", summaryKey: "tab4Summary" },
};

/**
 * Guided 4-scenario Zetik Playground (`/playground`, `/fr/playground`).
 * Synchronizes active scenario selection with `?scenario=1..4` via the History API router.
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

  const handleSelectScenario = (scenarioId: PlaygroundScenarioId) => {
    navigate("playground", { search: `?scenario=${scenarioId}` });
  };

  return (
    <div data-testid="playground-page" className="flex flex-col gap-5">
      {/* Header + 4-Scenario Switcher */}
      <section className="flex flex-col gap-4 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Badge variant="optical">{t("pageEyebrow")}</Badge>
          <Badge variant="neutral" data-testid="playground-active-scenario-badge">
            {t("scenarioBadge", { id: activeScenario })}
          </Badge>
        </div>

        <div className="flex flex-col gap-1.5">
          <h1 className="text-xl font-semibold tracking-tight sm:text-2xl">{t("pageTitle")}</h1>
          <p className="max-w-3xl text-xs leading-relaxed text-[var(--text-secondary)] sm:text-sm">
            {t("pageSubtitle")}
          </p>
        </div>

        <div
          role="tablist"
          aria-label={t("pageTitle")}
          className="grid gap-2.5 sm:grid-cols-2 xl:grid-cols-4"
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
                className={`flex cursor-pointer flex-col gap-1 rounded-[var(--radius-inner)] border p-3 text-left transition-colors ${
                  active
                    ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/10 text-[var(--text-primary)]"
                    : "border-[var(--border-subtle)] bg-[var(--surface-0)] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
                }`}
              >
                <span className="font-mono text-[10px] font-semibold uppercase tracking-wide text-[var(--color-thermal-orange)]">
                  {t("scenarioBadge", { id })}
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
      </section>

      {/* Active Scenario Content Panel */}
      <div
        id="playground-scenario-panel"
        role="tabpanel"
        aria-labelledby={`playground-tab-${activeScenario}`}
        data-testid="playground-scenario-panel"
      >
        <ActiveScenarioComponent {...pageProps} scenarioId={activeScenario} />
      </div>
    </div>
  );
}
