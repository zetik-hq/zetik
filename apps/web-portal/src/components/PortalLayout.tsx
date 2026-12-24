import type { ReactNode } from "react";
import { ArrowUpRight, ChevronDown, Globe, Lock } from "lucide-react";
import {
  Badge,
  LanguageSwitcher,
  ThemeToggle,
  ZetikLogo,
  buildLocalizedDocsUrl,
  useI18n,
  type Locale,
} from "@zetik/ui";
import { PORTAL_DICTIONARY } from "../portal-i18n.js";
import { PortalLink, usePortalRouter, type PortalRouteId } from "../router.js";

const GITHUB_REPO_URL = "https://github.com/zetik-hq/zetik";
const CONTACT_EMAIL_HREF = "mailto:sales@zetik.io";

const NAV_ITEMS: ReadonlyArray<{
  route: PortalRouteId;
  labelKey:
    | "navHome"
    | "navChecker"
    | "navPlayground"
    | "navTco"
    | "navPricing"
    | "navDownloads";
}> = [
  { route: "home", labelKey: "navHome" },
  { route: "checker", labelKey: "navChecker" },
  { route: "playground", labelKey: "navPlayground" },
  { route: "tco", labelKey: "navTco" },
  { route: "pricing", labelKey: "navPricing" },
  { route: "downloads", labelKey: "navDownloads" },
];

/** Compact zero-cloud air-gap assurance pill shared across all portal routes. */
export function ZeroCloudBanner() {
  const { t } = useI18n(PORTAL_DICTIONARY);

  return (
    <div className="flex justify-center">
      <div
        role="note"
        data-testid="zero-cloud-banner"
        title={t("privacyBannerBody")}
        className="inline-flex max-w-full flex-wrap items-center justify-center gap-2 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-xs shadow-[var(--elevation-1-shadow)]"
      >
        <span
          aria-hidden="true"
          className="h-2 w-2 shrink-0 rounded-full bg-[var(--color-optical-green)]"
        />
        <Lock
          aria-hidden="true"
          className="h-3.5 w-3.5 shrink-0 text-[var(--color-optical-text)]"
          strokeWidth={1.75}
        />
        <span className="font-medium text-[var(--text-secondary)]">
          {t("privacyBannerCompact")}
        </span>
        <Badge variant="optical" className="rounded-full px-2 py-0 text-[10px]">
          AIR-GAP SAFE
        </Badge>
      </div>
    </div>
  );
}

export interface PortalFooterProps {
  /** Optional localized documentation site origin from `VITE_DOCS_URL` (omitted when unset). */
  docsUrl?: string;
}

/** Shared 4-column industrial footer reused across all six EN/FR portal routes. */
export function PortalFooter({ docsUrl }: PortalFooterProps) {
  const { locale, setLocale, t } = useI18n(PORTAL_DICTIONARY);
  const docsHref = buildLocalizedDocsUrl(docsUrl, locale);

  const linkClass =
    "zetik-transition-fast inline-flex min-h-[44px] items-center text-xs text-[var(--text-secondary)] hover:text-[var(--text-primary)] sm:min-h-[24px]";

  return (
    <footer
      data-testid="portal-footer"
      className="border-t border-[var(--border-subtle)] bg-[var(--surface-1)]"
    >
      <div className="mx-auto max-w-6xl px-4 py-10 sm:px-6 sm:py-12">
        <div className="grid gap-8 md:grid-cols-[minmax(0,1.4fr)_repeat(4,minmax(0,1fr))]">
          <div className="flex flex-col items-start gap-2">
            <PortalLink
              to="home"
              className="zetik-transition-fast inline-flex min-h-[44px] items-center sm:min-h-[28px]"
            >
              <ZetikLogo size="sm" />
            </PortalLink>
            <a
              href={GITHUB_REPO_URL}
              target="_blank"
              rel="noopener noreferrer"
              className="zetik-transition-fast inline-flex min-h-[44px] items-center font-mono text-xs text-[var(--text-muted)] hover:text-[var(--text-primary)] sm:min-h-[24px]"
            >
              zetik-hq
            </a>
            <div className="space-y-0.5 text-xs text-[var(--text-muted)]">
              <p>{t("footerCopyright")}</p>
              <p>{t("footerOrigin")}</p>
            </div>
            <label className="relative mt-1 inline-flex items-center">
              <span className="sr-only">{t("footerLanguageLabel")}</span>
              <Globe
                aria-hidden="true"
                className="pointer-events-none absolute left-2.5 h-3.5 w-3.5 text-[var(--text-muted)]"
                strokeWidth={1.75}
              />
              <select
                data-testid="footer-language-select"
                aria-label={t("footerLanguageLabel")}
                value={locale}
                onChange={(event) => {
                  const next = event.target.value;
                  if (next === "en" || next === "fr") {
                    setLocale(next satisfies Locale);
                  }
                }}
                className="zetik-transition-fast min-h-[44px] cursor-pointer appearance-none rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] py-1.5 pl-8 pr-8 text-xs font-medium text-[var(--text-primary)] hover:border-[var(--border-strong)] sm:min-h-[34px]"
              >
                <option value="en">English (EN)</option>
                <option value="fr">Français (FR)</option>
              </select>
              <ChevronDown
                aria-hidden="true"
                className="pointer-events-none absolute right-2.5 h-3.5 w-3.5 text-[var(--text-muted)]"
                strokeWidth={1.75}
              />
            </label>
          </div>

          <div className="grid grid-cols-2 gap-8 sm:grid-cols-4 md:contents">
            <div data-testid="footer-col-products" className="flex flex-col gap-2">
              <h2 className="text-xs font-semibold tracking-wide text-[var(--text-primary)]">
                {t("footerProductsTitle")}
              </h2>
              <ul className="flex flex-col gap-0.5 sm:gap-1">
                <li>
                  <PortalLink to="home" className={linkClass}>
                    {t("footerLinkStudioLive")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="playground" className={linkClass}>
                    {t("navPlayground")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="tco" className={linkClass}>
                    {t("navTco")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="pricing" className={linkClass}>
                    {t("navPricing")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="downloads" className={linkClass}>
                    {t("navDownloads")}
                  </PortalLink>
                </li>
              </ul>
            </div>

            <div data-testid="footer-col-compliance" className="flex flex-col gap-2">
              <h2 className="text-xs font-semibold tracking-wide text-[var(--text-primary)]">
                {t("footerComplianceTitle")}
              </h2>
              <ul className="flex flex-col gap-0.5 sm:gap-1">
                <li>
                  <PortalLink to="checker" className={linkClass}>
                    {t("footerLinkGs1")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="playground" search="?scenario=1" className={linkClass}>
                    {t("footerLinkInco")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="playground" search="?scenario=2" className={linkClass}>
                    {t("footerLinkMigrate")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="playground" search="?scenario=4" className={linkClass}>
                    {t("footerLinkPart11")}
                  </PortalLink>
                </li>
              </ul>
            </div>

            <div data-testid="footer-col-resources" className="flex flex-col gap-2">
              <h2 className="text-xs font-semibold tracking-wide text-[var(--text-primary)]">
                {t("footerResourcesTitle")}
              </h2>
              <ul className="flex flex-col gap-0.5 sm:gap-1">
                {docsHref && (
                  <li>
                    <a
                      href={docsHref}
                      target="_blank"
                      rel="noopener noreferrer"
                      className={`${linkClass} gap-1`}
                    >
                      {t("footerLinkDocs")}
                      <ArrowUpRight aria-hidden="true" className="h-3 w-3 opacity-70" />
                    </a>
                  </li>
                )}
                <li>
                  <a
                    href={GITHUB_REPO_URL}
                    target="_blank"
                    rel="noopener noreferrer"
                    className={`${linkClass} gap-1`}
                  >
                    {t("footerLinkGithub")}
                    <ArrowUpRight aria-hidden="true" className="h-3 w-3 opacity-70" />
                  </a>
                </li>
                <li>
                  <PortalLink to="playground" search="?scenario=3" className={linkClass}>
                    {t("footerLinkStationSim")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="downloads" hash="release-manifest" className={linkClass}>
                    {t("footerLinkReleaseManifest")}
                  </PortalLink>
                </li>
              </ul>
            </div>

            <div data-testid="footer-col-security" className="flex flex-col gap-2">
              <h2 className="text-xs font-semibold tracking-wide text-[var(--text-primary)]">
                {t("footerSecurityTitle")}
              </h2>
              <ul className="flex flex-col gap-0.5 sm:gap-1">
                <li>
                  <PortalLink to="downloads" hash="appliances" className={linkClass}>
                    {t("footerLinkAirGap")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="downloads" hash="cold-root" className={linkClass}>
                    {t("footerLinkColdRoot")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="downloads" hash="nis2" className={linkClass}>
                    {t("footerLinkNis2")}
                  </PortalLink>
                </li>
                <li>
                  <a href={CONTACT_EMAIL_HREF} className={linkClass}>
                    {t("footerLinkContact")}
                  </a>
                </li>
                <li>
                  <PortalLink to="privacy" className={linkClass}>
                    {t("footerLinkPrivacy")}
                  </PortalLink>
                </li>
                <li>
                  <PortalLink to="terms" className={linkClass}>
                    {t("footerLinkTerms")}
                  </PortalLink>
                </li>
              </ul>
            </div>
          </div>
        </div>
      </div>
    </footer>
  );
}

export interface PortalLayoutProps {
  children: ReactNode;
  /** Optional documentation site origin from `VITE_DOCS_URL` (hidden when unset). */
  docsUrl?: string;
}

/** Shared header navigation shell, compact zero-cloud pill, and 4-column footer for the portal. */
export function PortalLayout({ children, docsUrl }: PortalLayoutProps) {
  const { locale, t } = useI18n(PORTAL_DICTIONARY);
  const { location } = usePortalRouter();
  const docsHref = buildLocalizedDocsUrl(docsUrl, locale);
  const isHome = location.route === "home";

  return (
    <div className="flex min-h-screen flex-col bg-[var(--surface-0)] text-[var(--text-primary)]">
      <header className="sticky top-0 z-30 border-b border-[var(--border-subtle)] bg-[var(--surface-0)]/95 backdrop-blur-sm">
        <div className="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-x-4 gap-y-2.5 px-4 py-2.5 sm:px-6 lg:flex-nowrap">
          <PortalLink
            to="home"
            data-testid="portal-brand-link"
            className="zetik-transition-fast inline-flex min-h-[44px] shrink-0 items-center sm:min-h-[36px]"
          >
            <ZetikLogo size="sm" />
          </PortalLink>

          <nav
            aria-label={t("navAriaLabel")}
            className="order-3 flex w-full flex-wrap items-center justify-center gap-x-1 gap-y-1 border-t border-[var(--border-subtle)] pt-2 lg:order-2 lg:w-auto lg:flex-nowrap lg:border-t-0 lg:pt-0"
          >
            {NAV_ITEMS.map((item) => {
              const isActive = location.route === item.route;
              return (
                <PortalLink
                  key={item.route}
                  to={item.route}
                  data-testid={`nav-${item.route}`}
                  aria-current={isActive ? "page" : undefined}
                  className={`zetik-transition-fast inline-flex min-h-[44px] items-center whitespace-nowrap rounded-[var(--radius-inner)] px-2.5 py-1.5 text-xs font-medium lg:min-h-[34px] ${
                    isActive
                      ? "bg-[var(--surface-2)] text-[var(--text-primary)] shadow-[inset_0_0_0_1px_var(--border-strong)]"
                      : "text-[var(--text-secondary)] hover:bg-[var(--surface-2)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  {t(item.labelKey)}
                </PortalLink>
              );
            })}
            {docsHref && (
              <a
                href={docsHref}
                target="_blank"
                rel="noopener noreferrer"
                data-testid="nav-docs"
                className="zetik-transition-fast inline-flex min-h-[44px] items-center gap-1 whitespace-nowrap rounded-[var(--radius-inner)] px-2.5 py-1.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-2)] hover:text-[var(--text-primary)] lg:min-h-[34px]"
              >
                {t("navDocs")}
                <ArrowUpRight aria-hidden="true" className="h-3 w-3 opacity-70" strokeWidth={1.75} />
              </a>
            )}
          </nav>

          <div className="order-2 flex flex-wrap items-center justify-end gap-2 lg:order-3 lg:shrink-0 lg:flex-nowrap">
            <LanguageSwitcher className="min-h-[44px] lg:min-h-0" />
            <ThemeToggle className="min-h-[44px] lg:min-h-[34px]" />
            <PortalLink
              to="playground"
              data-testid="header-cta-playground"
              className="zetik-transition-fast zetik-press inline-flex min-h-[44px] shrink-0 items-center justify-center whitespace-nowrap rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-3.5 text-xs font-semibold text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)] lg:min-h-[34px]"
            >
              {t("headerCtaPlayground")}
            </PortalLink>
          </div>
        </div>
      </header>

      <main
        className={
          isHome
            ? "flex w-full flex-1 flex-col"
            : "mx-auto flex w-full max-w-6xl flex-1 flex-col gap-5 px-4 py-5 sm:px-6"
        }
      >
        {isHome ? (
          <>
            <div className="w-full border-b border-[var(--border-subtle)] bg-[var(--surface-0)] px-4 py-2.5 sm:px-6">
              <div className="mx-auto max-w-6xl">
                <ZeroCloudBanner />
              </div>
            </div>
            {children}
          </>
        ) : (
          <>
            <ZeroCloudBanner />
            {children}
          </>
        )}
      </main>

      <PortalFooter {...(docsUrl !== undefined ? { docsUrl } : {})} />
    </div>
  );
}
