import { ArrowRight, Download } from "lucide-react";
import { ZetikLogo, useI18n } from "@zetik/ui";
import { RELEASE_MANIFEST } from "../downloads/release-manifest.js";
import { PORTAL_DICTIONARY } from "../portal-i18n.js";
import { PortalLink } from "../router.js";

const CONTACT_EMAIL_HREF = "mailto:sales@zetik.io";

/** 4-metric strip summarizing real Zetik thermal metrology and licensing properties. */
export function HomeMetricsStrip() {
  const { t } = useI18n(PORTAL_DICTIONARY);

  const metrics = [
    { value: t("metricsLatencyValue"), label: t("metricsLatencyLabel") },
    { value: t("metricsCloudValue"), label: t("metricsCloudLabel") },
    { value: t("metricsGradeValue"), label: t("metricsGradeLabel") },
    { value: t("metricsPrintersValue"), label: t("metricsPrintersLabel") },
  ];

  return (
    <section
      data-testid="home-metrics-strip"
      className="w-full border-b border-[var(--border-subtle)] bg-[var(--surface-1)]"
    >
      <dl className="mx-auto grid max-w-6xl grid-cols-2 divide-y divide-[var(--border-subtle)] sm:grid-cols-4 sm:divide-x sm:divide-y-0">
        {metrics.map((item) => (
          <div
            key={item.value}
            className="flex flex-col items-center justify-center gap-1 px-4 py-6 text-center"
          >
            <dt className="order-2 text-xs text-[var(--text-muted)]">{item.label}</dt>
            <dd className="order-1 font-mono text-lg font-semibold tracking-tight text-[var(--text-primary)] sm:text-xl">
              {item.value}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

/** 2x2 capability bento grid pairing concise copy with crisp non-interactive technical schematics. */
export function HomeBentoGrid() {
  const { t } = useI18n(PORTAL_DICTIONARY);

  const cardClass =
    "zetik-transition-fast group flex flex-col justify-between gap-5 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-6 hover:border-[var(--border-strong)] sm:flex-row sm:items-center";

  return (
    <section className="mx-auto w-full max-w-6xl px-4 py-12 sm:px-6 sm:py-14">
      <h2 className="mb-6 text-center text-lg font-semibold tracking-tight text-[var(--text-primary)] sm:text-xl">
        {t("bentoSectionTitle")}
      </h2>

      <div data-testid="home-bento-grid" className="grid gap-4 md:grid-cols-2">
        <PortalLink
          to="playground"
          search="?scenario=1"
          data-testid="bento-card-studio"
          className={cardClass}
        >
          <div className="flex max-w-xs flex-col gap-2">
            <h3 className="flex items-center gap-1.5 text-base font-semibold text-[var(--text-primary)]">
              {t("bentoStudioTitle")}
              <ArrowRight
                aria-hidden="true"
                className="zetik-transition-fast h-4 w-4 text-[var(--text-muted)] group-hover:translate-x-0.5 group-hover:text-[var(--color-thermal-orange-text)]"
                strokeWidth={1.75}
              />
            </h3>
            <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
              {t("bentoStudioBody")}
            </p>
            <span className="mt-1 font-mono text-[10px] uppercase tracking-wider text-[var(--text-muted)]">
              {t("bentoStudioTag")}
            </span>
          </div>

          <div
            aria-hidden="true"
            className="flex h-28 w-full shrink-0 flex-col overflow-hidden rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] sm:w-44"
          >
            <div className="flex items-center gap-1 border-b border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1">
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-safety-red)]/80" />
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-industrial-amber)]/80" />
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-optical-green)]/80" />
            </div>
            <div className="relative flex flex-1 items-center justify-center p-2.5">
              <div className="relative h-16 w-20 rounded-[2px] border border-dashed border-[var(--color-thermal-orange)] bg-[var(--surface-1)]">
                <span className="absolute -left-1 -top-1 h-2 w-2 border border-[var(--color-thermal-orange)] bg-[var(--surface-0)]" />
                <span className="absolute -right-1 -top-1 h-2 w-2 border border-[var(--color-thermal-orange)] bg-[var(--surface-0)]" />
                <span className="absolute -bottom-1 -left-1 h-2 w-2 border border-[var(--color-thermal-orange)] bg-[var(--surface-0)]" />
                <span className="absolute -bottom-1 -right-1 h-2 w-2 border border-[var(--color-thermal-orange)] bg-[var(--surface-0)]" />
                <div className="absolute inset-2 flex flex-col justify-between">
                  <span className="h-1.5 w-3/4 rounded-full bg-[var(--border-strong)]" />
                  <span className="h-5 w-full rounded-[1px] bg-[var(--text-primary)]/15" />
                </div>
              </div>
            </div>
          </div>
        </PortalLink>

        <PortalLink to="downloads" data-testid="bento-card-hub-edge" className={cardClass}>
          <div className="flex max-w-xs flex-col gap-2">
            <h3 className="flex items-center gap-1.5 text-base font-semibold text-[var(--text-primary)]">
              {t("bentoHubTitle")}
              <ArrowRight
                aria-hidden="true"
                className="zetik-transition-fast h-4 w-4 text-[var(--text-muted)] group-hover:translate-x-0.5 group-hover:text-[var(--color-thermal-orange-text)]"
                strokeWidth={1.75}
              />
            </h3>
            <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
              {t("bentoHubBody")}
            </p>
          </div>

          <div
            aria-hidden="true"
            className="flex h-28 w-full shrink-0 flex-col items-center justify-center gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3 font-mono text-[10px] text-[var(--text-secondary)] sm:w-44"
          >
            <div className="rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1 text-[var(--text-primary)]">
              Zetik Hub
            </div>
            <div className="h-2.5 w-px bg-[var(--border-strong)]" />
            <div className="rounded-full border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-0.5 text-[9px] text-[var(--text-muted)]">
              Failover &lt; 500 ms
            </div>
            <div className="grid w-full grid-cols-2 gap-1.5">
              <div className="flex items-center justify-center gap-1 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-1.5 py-1">
                <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-optical-green)]" />
                <span>Edge 01</span>
              </div>
              <div className="flex items-center justify-center gap-1 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-1.5 py-1">
                <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-optical-green)]" />
                <span>Edge 02</span>
              </div>
            </div>
          </div>
        </PortalLink>

        <PortalLink
          to="playground"
          search="?scenario=4"
          data-testid="bento-card-governance"
          className={cardClass}
        >
          <div className="flex max-w-xs flex-col gap-2">
            <h3 className="flex items-center gap-1.5 text-base font-semibold text-[var(--text-primary)]">
              {t("bentoGovernanceTitle")}
              <ArrowRight
                aria-hidden="true"
                className="zetik-transition-fast h-4 w-4 text-[var(--text-muted)] group-hover:translate-x-0.5 group-hover:text-[var(--color-thermal-orange-text)]"
                strokeWidth={1.75}
              />
            </h3>
            <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
              {t("bentoGovernanceBody")}
            </p>
            <span className="mt-1 inline-flex w-fit rounded-[var(--radius-control)] border border-[#10b981]/40 bg-[#10b981]/12 px-2 py-0.5 font-mono text-[10px] font-semibold text-[var(--color-optical-text)]">
              21 CFR Part 11 · ML-DSA
            </span>
          </div>

          <div
            aria-hidden="true"
            className="grid h-28 w-full shrink-0 grid-cols-2 gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5 sm:w-44"
          >
            <div className="flex flex-col gap-1.5 rounded-[var(--radius-control)] border border-[#ef4444]/60 bg-white p-1.5">
              <div className="h-6 w-6 rounded-[1px] bg-black/80" />
              <span className="h-1.5 w-full rounded-[1px] bg-[#ef4444]/40" />
              <span className="h-1.5 w-3/4 rounded-[1px] bg-black/20" />
              <span className="mt-auto h-4 w-full rounded-[1px] bg-black/75" />
            </div>
            <div className="flex flex-col gap-1.5 rounded-[var(--radius-control)] border border-[#10b981]/70 bg-white p-1.5">
              <div className="h-6 w-6 rounded-[1px] bg-black/80" />
              <span className="h-1.5 w-full rounded-[1px] bg-[#10b981]/45" />
              <span className="h-1.5 w-3/4 rounded-[1px] bg-black/20" />
              <span className="mt-auto h-4 w-full rounded-[1px] bg-black/75" />
            </div>
          </div>
        </PortalLink>

        <PortalLink
          to="playground"
          search="?scenario=3"
          data-testid="bento-card-station"
          className={cardClass}
        >
          <div className="flex max-w-xs flex-col gap-2">
            <h3 className="flex items-center gap-1.5 text-base font-semibold text-[var(--text-primary)]">
              {t("bentoStationTitle")}
              <ArrowRight
                aria-hidden="true"
                className="zetik-transition-fast h-4 w-4 text-[var(--text-muted)] group-hover:translate-x-0.5 group-hover:text-[var(--color-thermal-orange-text)]"
                strokeWidth={1.75}
              />
            </h3>
            <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
              {t("bentoStationBody")}
            </p>
          </div>

          <div
            aria-hidden="true"
            className="flex h-28 w-full shrink-0 flex-col justify-between rounded-[var(--radius-inner)] border border-[#363b42] bg-[#0c0d0e] p-3 text-[#f4f5f6] sm:w-44"
          >
            <div className="flex items-center justify-end gap-1 font-mono text-[9px] font-semibold text-[#34d399]">
              <span className="h-1.5 w-1.5 rounded-full bg-[#10b981]" />
              STABLE
            </div>
            <div className="font-mono text-2xl font-semibold tracking-tight tabular-nums">
              12.480 <span className="text-xs font-normal text-[#9ca3af]">kg</span>
            </div>
            <div className="flex flex-col gap-1">
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#25282d]">
                <div className="h-full w-1/3 rounded-full bg-[#f97316]" />
              </div>
              <div className="flex justify-between font-mono text-[9px] text-[#9ca3af]">
                <span>203 DPI</span>
                <span>F10</span>
              </div>
            </div>
          </div>
        </PortalLink>
      </div>
    </section>
  );
}

/** Bottom conversion card directing visitors to sealed release downloads or engineering contact. */
export function HomeBottomCta() {
  const { t } = useI18n(PORTAL_DICTIONARY);

  return (
    <section className="mx-auto w-full max-w-6xl px-4 pb-14 sm:px-6 sm:pb-16">
      <div
        data-testid="home-bottom-cta"
        className="flex flex-col items-center gap-4 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-6 py-10 text-center sm:px-10 sm:py-12"
      >
        <ZetikLogo variant="boxed" size="lg" decorative />
        <h2 className="max-w-xl text-xl font-semibold tracking-tight text-[var(--text-primary)] sm:text-2xl">
          {t("bottomCtaTitle")}
        </h2>
        <p className="max-w-lg text-sm text-[var(--text-secondary)]">
          {t("bottomCtaSubtitle", { version: `v${RELEASE_MANIFEST.releaseVersion}` })}
        </p>
        <div className="mt-2 flex flex-wrap items-center justify-center gap-3">
          <PortalLink
            to="downloads"
            data-testid="home-bottom-cta-download"
            className="zetik-transition-fast zetik-press inline-flex min-h-[44px] items-center justify-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-5 text-xs font-semibold text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
          >
            <Download aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
            {t("bottomCtaDownload")}
          </PortalLink>
          <a
            href={CONTACT_EMAIL_HREF}
            data-testid="home-bottom-cta-contact"
            className="zetik-transition-fast inline-flex min-h-[44px] items-center justify-center rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-5 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
          >
            {t("bottomCtaContact")}
          </a>
        </div>
      </div>
    </section>
  );
}
