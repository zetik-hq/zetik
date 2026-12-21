import {
  ArrowRight,
  ArrowUpRight,
  Calculator,
  Check,
  CheckCircle2,
  Download,
  Info,
  ShieldCheck,
} from "lucide-react";
import { Badge, SurfaceCard, useI18n } from "@zetik/ui";
import { RouteHero } from "../components/RouteHero.js";
import { RELEASE_MANIFEST } from "../downloads/release-manifest.js";
import {
  PRICING_DICTIONARY,
  PRICING_MATRIX_ROWS,
  buildCommercialPortalUrl,
} from "../pricing/pricing-data.js";
import { PortalLink } from "../router.js";
import type { PortalPageProps } from "./types.js";

function splitHighlights(pipeList: string): string[] {
  return pipeList
    .split("|")
    .map((item) => item.trim())
    .filter((item) => item.length > 0);
}

/**
 * Transparent Public Pricing (`/pricing`, `/fr/pricing`).
 * Renders authoritative PRD 07/09 pricing: Community (€0 AGPL-3.0-only),
 * Pro (€190 HT/month/site, highlighted), Enterprise (€490–890 HT/month/site,
 * €590 standard), and the optional 15% annual billing discount.
 */
export function PricingPage({ portalUrl }: PortalPageProps) {
  const { locale, t } = useI18n(PRICING_DICTIONARY);

  const proPortalHref = buildCommercialPortalUrl(portalUrl, "pro");
  const enterprisePortalHref = buildCommercialPortalUrl(portalUrl, "enterprise");
  const hasCommercialPortal = proPortalHref !== null && enterprisePortalHref !== null;

  const communityHighlights = splitHighlights(t("tierCommunityHighlights"));
  const proHighlights = splitHighlights(t("tierProHighlights"));
  const enterpriseHighlights = splitHighlights(t("tierEnterpriseHighlights"));

  return (
    <div data-testid="pricing-page" className="flex flex-col gap-5">
      <RouteHero
        testId="pricing-hero"
        eyebrow={t("eyebrow")}
        title={t("title")}
        subtitle={t("subtitle")}
      >
        <Badge variant="neutral">
          <CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5 text-[var(--color-optical-text)]" />
          {t("pillarUnlimited")}
        </Badge>
        <Badge variant="neutral">
          <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5 text-[var(--color-optical-text)]" />
          {t("pillarLinux")}
        </Badge>
        <Badge variant="neutral">
          <CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5 text-[var(--color-optical-text)]" />
          {t("pillarZeroStop")}
        </Badge>
      </RouteHero>

      {/* Annual Billing Discount Note (PRD 07/09) */}
      <p
        data-testid="pricing-annual-discount-note"
        className="text-center font-mono text-xs text-[var(--text-secondary)]"
      >
        {t("annualDiscountNote")}
      </p>

      {/* Phase 0 Honest Guidance Notice when VITE_PORTAL_URL is unset */}
      {!hasCommercialPortal && (
        <div
          data-testid="pricing-phase0-notice"
          role="note"
          className="flex flex-col gap-2 rounded-[var(--radius-outer)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 p-4 text-xs text-[var(--text-primary)]"
        >
          <div className="flex items-center gap-2 font-semibold text-[var(--color-amber-text)]">
            <Info aria-hidden="true" className="h-4 w-4 shrink-0" />
            <span>{t("phase0NoticeTitle")}</span>
          </div>
          <p className="text-[var(--text-secondary)]">{t("phase0NoticeBody")}</p>
          <div className="flex flex-wrap items-center gap-4 pt-1">
            <PortalLink
              to="downloads"
              className="inline-flex min-h-[44px] items-center gap-1 font-semibold text-[#9a3412] hover:underline dark:text-[var(--color-thermal-orange-text)] sm:min-h-[24px]"
            >
              {t("phase0LinkDownloads")}
              <ArrowRight aria-hidden="true" className="h-3.5 w-3.5" />
            </PortalLink>
            <PortalLink
              to="tco"
              className="inline-flex min-h-[44px] items-center gap-1 font-semibold text-[#9a3412] hover:underline dark:text-[var(--color-thermal-orange-text)] sm:min-h-[24px]"
            >
              {t("phase0LinkTco")}
              <ArrowRight aria-hidden="true" className="h-3.5 w-3.5" />
            </PortalLink>
          </div>
        </div>
      )}

      {/* 3-Tier Edition Cards */}
      <div className="grid gap-4 lg:grid-cols-3">
        {/* Community */}
        <SurfaceCard
          elevation={1}
          data-testid="pricing-card-community"
          className="flex flex-col gap-4"
        >
          <div className="flex items-center justify-between gap-2">
            <Badge variant="neutral">{t("tierCommunityBadge")}</Badge>
          </div>
          <div className="flex flex-col gap-1">
            <h2 className="text-base font-semibold text-[var(--text-primary)]">
              {t("tierCommunityName")}
            </h2>
            <div className="font-mono text-3xl font-bold tracking-tight text-[var(--text-primary)]">
              {t("tierCommunityPrice")}
            </div>
            <div className="text-xs text-[var(--text-muted)]">{t("tierCommunityPeriod")}</div>
          </div>
          <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
            {t("tierCommunityDesc")}
          </p>
          <ul className="flex flex-col gap-2 border-t border-[var(--border-subtle)] pt-3 text-xs text-[var(--text-secondary)]">
            {communityHighlights.map((item) => (
              <li key={item} className="flex items-start gap-2">
                <Check
                  aria-hidden="true"
                  className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-optical-text)]"
                  strokeWidth={2}
                />
                <span>{item}</span>
              </li>
            ))}
          </ul>
          <div className="mt-auto pt-2">
            <PortalLink
              to="downloads"
              data-testid="pricing-cta-community"
              className="zetik-transition-fast inline-flex min-h-[44px] w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)] sm:min-h-[40px]"
            >
              <Download aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
              {t("tierCommunityCta")}
            </PortalLink>
          </div>
        </SurfaceCard>

        {/* Pro (highlighted with thermal-orange top rule and carbon-dark ink CTA) */}
        <SurfaceCard
          elevation={2}
          data-testid="pricing-card-pro"
          className="flex flex-col gap-4 border-[var(--color-thermal-orange)]/70 border-t-2 border-t-[var(--color-thermal-orange)]"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="inline-flex items-center rounded-[var(--radius-control)] bg-[var(--color-thermal-orange)] px-2 py-0.5 font-mono text-[10px] font-semibold uppercase tracking-wide text-[var(--color-thermal-orange-ink)]">
              {t("tierProBadge")}
            </span>
          </div>
          <div className="flex flex-col gap-1">
            <h2 className="text-base font-semibold text-[var(--text-primary)]">
              {t("tierProName")}
            </h2>
            <div className="font-mono text-3xl font-bold tracking-tight text-[var(--color-thermal-orange-text)]">
              {t("tierProPrice")}
            </div>
            <div className="text-xs text-[var(--text-muted)]">{t("tierProPeriod")}</div>
          </div>
          <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
            {t("tierProDesc")}
          </p>
          <ul className="flex flex-col gap-2 border-t border-[var(--border-subtle)] pt-3 text-xs text-[var(--text-primary)]">
            {proHighlights.map((item) => (
              <li key={item} className="flex items-start gap-2">
                <Check
                  aria-hidden="true"
                  className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-optical-text)]"
                  strokeWidth={2}
                />
                <span>{item}</span>
              </li>
            ))}
          </ul>
          <div className="mt-auto pt-2">
            {proPortalHref ? (
              <a
                href={proPortalHref}
                target="_blank"
                rel="noopener noreferrer"
                data-testid="pricing-cta-pro"
                className="zetik-transition-fast zetik-press inline-flex min-h-[44px] w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-4 text-xs font-semibold text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)] sm:min-h-[40px]"
              >
                {t("tierProCtaPortal")}
                <ArrowUpRight aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
              </a>
            ) : (
              <PortalLink
                to="tco"
                data-testid="pricing-cta-pro-tco"
                className="zetik-transition-fast zetik-press inline-flex min-h-[44px] w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-4 text-xs font-semibold text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)] sm:min-h-[40px]"
              >
                {t("phase0LinkTco")}
                <ArrowRight aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
              </PortalLink>
            )}
          </div>
        </SurfaceCard>

        {/* Enterprise */}
        <SurfaceCard
          elevation={1}
          data-testid="pricing-card-enterprise"
          className="flex flex-col gap-4"
        >
          <div className="flex items-center justify-between gap-2">
            <Badge variant="amber">{t("tierEnterpriseBadge")}</Badge>
          </div>
          <div className="flex flex-col gap-1">
            <h2 className="text-base font-semibold text-[var(--text-primary)]">
              {t("tierEnterpriseName")}
            </h2>
            <div className="font-mono text-3xl font-bold tracking-tight text-[var(--text-primary)]">
              {t("tierEnterprisePrice")}
            </div>
            <div className="text-xs text-[var(--text-muted)]">{t("tierEnterprisePeriod")}</div>
          </div>
          <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
            {t("tierEnterpriseDesc")}
          </p>
          <ul className="flex flex-col gap-2 border-t border-[var(--border-subtle)] pt-3 text-xs text-[var(--text-secondary)]">
            {enterpriseHighlights.map((item) => (
              <li key={item} className="flex items-start gap-2">
                <Check
                  aria-hidden="true"
                  className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-optical-text)]"
                  strokeWidth={2}
                />
                <span>{item}</span>
              </li>
            ))}
          </ul>
          <div className="mt-auto pt-2">
            {enterprisePortalHref ? (
              <a
                href={enterprisePortalHref}
                target="_blank"
                rel="noopener noreferrer"
                data-testid="pricing-cta-enterprise"
                className="zetik-transition-fast inline-flex min-h-[44px] w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-2)] px-4 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)] sm:min-h-[40px]"
              >
                {t("tierEnterpriseCtaPortal")}
                <ArrowUpRight aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
              </a>
            ) : (
              <PortalLink
                to="tco"
                data-testid="pricing-cta-enterprise-tco"
                className="zetik-transition-fast inline-flex min-h-[44px] w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-2)] px-4 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)] sm:min-h-[40px]"
              >
                {t("phase0LinkTco")}
                <ArrowRight aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
              </PortalLink>
            )}
          </div>
        </SurfaceCard>
      </div>

      {/* Full 12-Row PRD 07 Feature Comparison Matrix (plain matte surface, zero drafting grid) */}
      <SurfaceCard elevation={1} data-testid="pricing-matrix" className="flex flex-col gap-3">
        <h2 className="text-sm font-semibold text-[var(--text-primary)]">{t("matrixTitle")}</h2>
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-left text-xs">
            <thead>
              <tr className="border-b border-[var(--border-strong)] text-[11px] uppercase text-[var(--text-muted)]">
                <th className="py-2.5 pr-3 font-semibold">{t("colCapability")}</th>
                <th className="py-2.5 pr-3 font-semibold">{t("colCommunity")}</th>
                <th className="bg-[var(--color-thermal-orange)]/[0.06] px-3 py-2.5 font-semibold text-[var(--color-thermal-orange-text)]">
                  {t("colPro")}
                </th>
                <th className="py-2.5 pl-3 font-semibold">{t("colEnterprise")}</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              {PRICING_MATRIX_ROWS.map((row) => (
                <tr key={row.id} data-testid={`pricing-row-${row.id}`}>
                  <td className="py-2.5 pr-3 font-medium text-[var(--text-primary)]">
                    {locale === "fr" ? row.capabilityFr : row.capabilityEn}
                  </td>
                  <td className="py-2.5 pr-3 text-[var(--text-secondary)]">
                    {locale === "fr" ? row.communityFr : row.communityEn}
                  </td>
                  <td className="bg-[var(--color-thermal-orange)]/[0.06] px-3 py-2.5 font-medium text-[var(--text-primary)]">
                    {locale === "fr" ? row.proFr : row.proEn}
                  </td>
                  <td className="py-2.5 pl-3 font-medium text-[var(--text-primary)]">
                    {locale === "fr" ? row.enterpriseFr : row.enterpriseEn}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </SurfaceCard>

      {/* Bottom 2-Column Conversion Cards (TCO Simulator & Real Downloads) */}
      <div className="grid gap-4 md:grid-cols-2">
        <SurfaceCard
          elevation={1}
          className="flex flex-col items-start justify-between gap-3 border-l-2 border-l-[var(--color-thermal-orange)]"
        >
          <div className="flex flex-col gap-1">
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              {t("bottomTcoTitle")}
            </h2>
            <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
              {t("bottomTcoBody")}
            </p>
          </div>
          <PortalLink
            to="tco"
            className="zetik-transition-fast zetik-press inline-flex min-h-[44px] items-center justify-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-4 text-xs font-semibold text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)] sm:min-h-[38px]"
          >
            <Calculator aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
            {t("bottomTcoCta")}
          </PortalLink>
        </SurfaceCard>

        <SurfaceCard elevation={1} className="flex flex-col items-start justify-between gap-3">
          <div className="flex flex-col gap-1">
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              {t("bottomDownloadsTitle")}
            </h2>
            <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
              {t("bottomDownloadsBody", { version: `v${RELEASE_MANIFEST.releaseVersion}` })}
            </p>
          </div>
          <PortalLink
            to="downloads"
            className="zetik-transition-fast inline-flex min-h-[44px] items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)] sm:min-h-[38px]"
          >
            <Download aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
            {t("bottomDownloadsCta")}
          </PortalLink>
        </SurfaceCard>
      </div>
    </div>
  );
}
