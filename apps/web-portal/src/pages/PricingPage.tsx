import { ArrowRight, ArrowUpRight, CheckCircle2, Download, Info, ShieldCheck } from "lucide-react";
import { Badge, SurfaceCard, useI18n } from "@zetik/ui";
import {
  PRICING_DICTIONARY,
  PRICING_MATRIX_ROWS,
  buildCommercialPortalUrl,
} from "../pricing/pricing-data.js";
import { PortalLink } from "../router.js";
import type { PortalPageProps } from "./types.js";

/**
 * Transparent Public Pricing (`/pricing`, `/fr/pricing`).
 * Renders Community (€0 AGPLv3), Pro (€190 HT/month/site), and Enterprise (€490–890 HT/month/site)
 * with configurable `VITE_PORTAL_URL` commercial CTAs and an honest Phase 0 notice when unset.
 */
export function PricingPage({ portalUrl }: PortalPageProps) {
  const { locale, t } = useI18n(PRICING_DICTIONARY);

  const proPortalHref = buildCommercialPortalUrl(portalUrl, "pro");
  const enterprisePortalHref = buildCommercialPortalUrl(portalUrl, "enterprise");
  const hasCommercialPortal = proPortalHref !== null && enterprisePortalHref !== null;

  return (
    <div data-testid="pricing-page" className="flex flex-col gap-5">
      {/* Header & 3 Core Pillars */}
      <section className="flex flex-col gap-3 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="flex flex-wrap items-center gap-2">
          <Badge variant="optical">{t("eyebrow")}</Badge>
        </div>
        <h1 className="text-xl font-semibold tracking-tight sm:text-2xl">{t("title")}</h1>
        <p className="max-w-3xl text-sm text-[var(--text-secondary)]">{t("subtitle")}</p>

        <div className="flex flex-wrap gap-2 pt-1">
          <Badge variant="neutral">
            <CheckCircle2 className="h-3.5 w-3.5 text-[#047857] dark:text-[#34d399]" />
            {t("pillarUnlimited")}
          </Badge>
          <Badge variant="neutral">
            <ShieldCheck className="h-3.5 w-3.5 text-[#047857] dark:text-[#34d399]" />
            {t("pillarLinux")}
          </Badge>
          <Badge variant="neutral">
            <CheckCircle2 className="h-3.5 w-3.5 text-[#047857] dark:text-[#34d399]" />
            {t("pillarZeroStop")}
          </Badge>
        </div>
      </section>

      {/* Phase 0 Honest Guidance Notice when VITE_PORTAL_URL is unset */}
      {!hasCommercialPortal && (
        <div
          data-testid="pricing-phase0-notice"
          role="note"
          className="flex flex-col gap-2 rounded-[var(--radius-outer)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 p-4 text-xs text-[var(--text-primary)]"
        >
          <div className="flex items-center gap-2 font-semibold text-[#b45309] dark:text-[#fbbf24]">
            <Info className="h-4 w-4 shrink-0" />
            <span>{t("phase0NoticeTitle")}</span>
          </div>
          <p className="text-[var(--text-secondary)]">{t("phase0NoticeBody")}</p>
          <div className="flex flex-wrap items-center gap-4 pt-1">
            <PortalLink
              to="downloads"
              className="inline-flex items-center gap-1 font-semibold text-[var(--color-thermal-orange)] hover:underline"
            >
              {t("phase0LinkDownloads")}
              <ArrowRight className="h-3.5 w-3.5" />
            </PortalLink>
            <PortalLink
              to="tco"
              className="inline-flex items-center gap-1 font-semibold text-[var(--color-thermal-orange)] hover:underline"
            >
              {t("phase0LinkTco")}
              <ArrowRight className="h-3.5 w-3.5" />
            </PortalLink>
          </div>
        </div>
      )}

      {/* 3-Tier Pricing Cards */}
      <div className="grid gap-4 lg:grid-cols-3">
        {/* Community */}
        <SurfaceCard elevation={1} data-testid="pricing-card-community" className="flex flex-col gap-4">
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-base font-semibold">{t("tierCommunityName")}</h2>
            <Badge variant="neutral">{t("tierCommunityBadge")}</Badge>
          </div>
          <div>
            <div className="font-mono text-2xl font-bold">{t("tierCommunityPrice")}</div>
            <div className="text-xs text-[var(--text-muted)]">{t("tierCommunityPeriod")}</div>
          </div>
          <p className="text-xs text-[var(--text-secondary)]">{t("tierCommunityDesc")}</p>
          <div className="mt-auto pt-2">
            <PortalLink
              to="downloads"
              data-testid="pricing-cta-community"
              className="inline-flex h-10 w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 text-xs font-semibold text-[var(--text-primary)] transition-colors hover:border-[var(--color-thermal-orange)]"
            >
              <Download className="h-4 w-4" strokeWidth={1.75} />
              {t("tierCommunityCta")}
            </PortalLink>
          </div>
        </SurfaceCard>

        {/* Pro */}
        <SurfaceCard
          elevation={1}
          data-testid="pricing-card-pro"
          className="flex flex-col gap-4 border-[var(--color-thermal-orange)]"
        >
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-base font-semibold">{t("tierProName")}</h2>
            <Badge variant="optical">{t("tierProBadge")}</Badge>
          </div>
          <div>
            <div className="font-mono text-2xl font-bold text-[var(--color-thermal-orange)]">
              {t("tierProPrice")}
            </div>
            <div className="text-xs text-[var(--text-muted)]">{t("tierProPeriod")}</div>
          </div>
          <p className="text-xs text-[var(--text-secondary)]">{t("tierProDesc")}</p>
          <div className="mt-auto pt-2">
            {proPortalHref ? (
              <a
                href={proPortalHref}
                target="_blank"
                rel="noopener noreferrer"
                data-testid="pricing-cta-pro"
                className="inline-flex h-10 w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-4 text-xs font-semibold text-white transition-opacity hover:opacity-95"
              >
                {t("tierProCtaPortal")}
                <ArrowUpRight className="h-4 w-4" strokeWidth={1.75} />
              </a>
            ) : (
              <PortalLink
                to="tco"
                data-testid="pricing-cta-pro-tco"
                className="inline-flex h-10 w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-4 text-xs font-semibold text-white transition-opacity hover:opacity-95"
              >
                {t("phase0LinkTco")}
                <ArrowRight className="h-4 w-4" strokeWidth={1.75} />
              </PortalLink>
            )}
          </div>
        </SurfaceCard>

        {/* Enterprise */}
        <SurfaceCard elevation={1} data-testid="pricing-card-enterprise" className="flex flex-col gap-4">
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-base font-semibold">{t("tierEnterpriseName")}</h2>
            <Badge variant="amber">{t("tierEnterpriseBadge")}</Badge>
          </div>
          <div>
            <div className="font-mono text-2xl font-bold">{t("tierEnterprisePrice")}</div>
            <div className="text-xs text-[var(--text-muted)]">{t("tierEnterprisePeriod")}</div>
          </div>
          <p className="text-xs text-[var(--text-secondary)]">{t("tierEnterpriseDesc")}</p>
          <div className="mt-auto pt-2">
            {enterprisePortalHref ? (
              <a
                href={enterprisePortalHref}
                target="_blank"
                rel="noopener noreferrer"
                data-testid="pricing-cta-enterprise"
                className="inline-flex h-10 w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-2)] px-4 text-xs font-semibold text-[var(--text-primary)] transition-colors hover:border-[var(--color-thermal-orange)]"
              >
                {t("tierEnterpriseCtaPortal")}
                <ArrowUpRight className="h-4 w-4" strokeWidth={1.75} />
              </a>
            ) : (
              <PortalLink
                to="tco"
                data-testid="pricing-cta-enterprise-tco"
                className="inline-flex h-10 w-full items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-2)] px-4 text-xs font-semibold text-[var(--text-primary)] transition-colors hover:border-[var(--color-thermal-orange)]"
              >
                {t("phase0LinkTco")}
                <ArrowRight className="h-4 w-4" strokeWidth={1.75} />
              </PortalLink>
            )}
          </div>
        </SurfaceCard>
      </div>

      {/* Full 12-Row PRD 07 Feature Comparison Matrix */}
      <SurfaceCard elevation={1} data-testid="pricing-matrix" className="flex flex-col gap-3">
        <h2 className="text-sm font-semibold">{t("matrixTitle")}</h2>
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-left text-xs">
            <thead>
              <tr className="border-b border-[var(--border-strong)] text-[11px] uppercase text-[var(--text-muted)]">
                <th className="py-2 pr-3 font-semibold">{t("colCapability")}</th>
                <th className="py-2 pr-3 font-semibold">{t("colCommunity")}</th>
                <th className="py-2 pr-3 font-semibold">{t("colPro")}</th>
                <th className="py-2 font-semibold">{t("colEnterprise")}</th>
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
                  <td className="py-2.5 pr-3 text-[var(--text-primary)]">
                    {locale === "fr" ? row.proFr : row.proEn}
                  </td>
                  <td className="py-2.5 font-medium text-[var(--text-primary)]">
                    {locale === "fr" ? row.enterpriseFr : row.enterpriseEn}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </SurfaceCard>
    </div>
  );
}
