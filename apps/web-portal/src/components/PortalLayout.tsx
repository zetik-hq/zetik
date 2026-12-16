import type { ReactNode } from "react";
import { Lock, ShieldCheck } from "lucide-react";
import { Badge, LanguageSwitcher, ThemeToggle, useI18n } from "@zetik/ui";
import { PORTAL_DICTIONARY } from "../portal-i18n.js";
import { PortalLink, usePortalRouter, type PortalRouteId } from "../router.js";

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

/** Persistent zero-cloud air-gap privacy banner shared across all portal routes. */
export function ZeroCloudBanner() {
  const { t } = useI18n(PORTAL_DICTIONARY);

  return (
    <section
      data-testid="zero-cloud-banner"
      className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-outer)] border border-[#10b981]/35 bg-[#10b981]/8 px-4 py-3"
    >
      <div className="flex items-start gap-3">
        <Lock
          className="mt-0.5 h-4 w-4 shrink-0 text-[#047857] dark:text-[#34d399]"
          strokeWidth={1.75}
        />
        <div>
          <p className="text-xs font-semibold text-[#047857] dark:text-[#34d399]">
            {t("privacyBannerTitle")}
          </p>
          <p className="text-xs text-[var(--text-secondary)]">{t("privacyBannerBody")}</p>
        </div>
      </div>
      <Badge variant="optical">AIR-GAP SAFE</Badge>
    </section>
  );
}

export interface PortalLayoutProps {
  children: ReactNode;
}

/** Shared top navigation shell and privacy banner for the 6-route bilingual Web Portal. */
export function PortalLayout({ children }: PortalLayoutProps) {
  const { t } = useI18n(PORTAL_DICTIONARY);
  const { location } = usePortalRouter();

  return (
    <div className="min-h-screen bg-[var(--surface-0)] text-[var(--text-primary)]">
      <header className="border-b border-[var(--border-subtle)] bg-[var(--surface-1)]">
        <div className="mx-auto flex max-w-6xl flex-wrap items-center justify-between gap-3 px-5 py-3">
          <div className="flex items-center gap-4">
            <PortalLink
              to="home"
              data-testid="portal-brand-link"
              className="flex items-center gap-2.5 text-left"
            >
              <div className="flex h-8 w-8 items-center justify-center rounded-[var(--radius-inner)] bg-[var(--color-optical-green)] text-white">
                <ShieldCheck className="h-4 w-4" strokeWidth={1.75} />
              </div>
              <div>
                <p className="text-sm font-semibold tracking-tight">{t("brandName")}</p>
                <p className="text-[11px] text-[var(--text-muted)]">{t("brandTagline")}</p>
              </div>
            </PortalLink>

            <nav aria-label="Primary" className="flex flex-wrap items-center gap-1">
              {NAV_ITEMS.map((item) => {
                const isActive = location.route === item.route;
                return (
                  <PortalLink
                    key={item.route}
                    to={item.route}
                    data-testid={`nav-${item.route}`}
                    aria-current={isActive ? "page" : undefined}
                    className={`rounded-[var(--radius-inner)] px-2.5 py-1.5 text-xs font-medium transition-colors ${
                      isActive
                        ? "bg-[var(--surface-2)] text-[var(--text-primary)] shadow-[inset_0_0_0_1px_var(--border-strong)]"
                        : "text-[var(--text-secondary)] hover:bg-[var(--surface-2)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {t(item.labelKey)}
                  </PortalLink>
                );
              })}
            </nav>
          </div>

          <div className="flex items-center gap-2">
            <LanguageSwitcher />
            <ThemeToggle />
          </div>
        </div>
      </header>

      <main className="mx-auto flex max-w-6xl flex-col gap-5 p-5">
        <ZeroCloudBanner />
        {children}
      </main>
    </div>
  );
}
