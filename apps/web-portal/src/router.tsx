import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type AnchorHTMLAttributes,
  type MouseEvent,
  type ReactNode,
} from "react";
import { trimEndChars, useLocale, type Locale } from "@zetik/ui";
import { PORTAL_ROUTE_IDS, PORTAL_SEO_ROUTES, type PortalRouteId } from "./seo-routes.js";

export { PORTAL_ROUTE_IDS, type PortalRouteId };

export type PlaygroundScenarioId = 1 | 2 | 3 | 4;

export interface PortalLocation {
  route: PortalRouteId;
  locale: Locale;
  search: string;
}

const ROUTE_SEGMENT_MAP: Readonly<Record<string, PortalRouteId>> = {
  "": "home",
  checker: "checker",
  playground: "playground",
  tco: "tco",
  pricing: "pricing",
  downloads: "downloads",
  privacy: "privacy",
  terms: "terms",
};

/** Parses a browser pathname + optional query string into a canonical PortalLocation. */
export function parsePortalLocation(pathname: string, search: string = ""): PortalLocation {
  const trimmed = pathname.trim();
  const normalized = trimEndChars(trimmed, "/") || "/";
  let locale: Locale = "en";
  let remainder = normalized;

  if (normalized === "/fr" || normalized.startsWith("/fr/")) {
    locale = "fr";
    remainder = normalized.slice(3) || "/";
  }

  const segment = remainder.replace(/^\/+/, "").split("/")[0] ?? "";
  const route = ROUTE_SEGMENT_MAP[segment] ?? "home";
  const normalizedSearch = search && !search.startsWith("?") ? `?${search}` : search;

  return {
    route,
    locale,
    search: normalizedSearch,
  };
}

/** Builds a localized root-absolute History API path for a portal route. */
export function buildPortalPath(
  route: PortalRouteId,
  locale: Locale,
  search: string = "",
  hash: string = "",
): string {
  const base = locale === "fr" ? PORTAL_SEO_ROUTES[route].frPath : PORTAL_SEO_ROUTES[route].enPath;
  const query = search ? (search.startsWith("?") ? search : `?${search}`) : "";
  const fragment = hash ? (hash.startsWith("#") ? hash : `#${hash}`) : "";
  return `${base}${query}${fragment}`;
}

/** Parses `?scenario=1..4` from a query string (defaults to 1). */
export function parsePlaygroundScenario(search: string): PlaygroundScenarioId {
  const params = new URLSearchParams(search.startsWith("?") ? search.slice(1) : search);
  const raw = params.get("scenario");
  if (raw === "1" || raw === "2" || raw === "3" || raw === "4") {
    return Number(raw) as PlaygroundScenarioId;
  }
  return 1;
}

/** Splits an initial URL path string (which may contain `?query`) into pathname + search. */
export function splitPathAndSearch(rawPath: string): { pathname: string; search: string } {
  const queryIdx = rawPath.indexOf("?");
  if (queryIdx === -1) {
    return { pathname: rawPath || "/", search: "" };
  }
  return {
    pathname: rawPath.slice(0, queryIdx) || "/",
    search: rawPath.slice(queryIdx),
  };
}

export interface NavigateOptions {
  search?: string;
  hash?: string;
  locale?: Locale;
  replace?: boolean;
  /** Skip calling `scrollIntoView` for preserved hash fragments during silent URL replacement. */
  skipHashScroll?: boolean;
}

export interface PortalRouterContextValue {
  location: PortalLocation;
  navigate: (route: PortalRouteId, options?: NavigateOptions) => void;
}

const PortalRouterContext = createContext<PortalRouterContextValue | null>(null);

export interface PortalRouterProviderProps {
  /** Optional initial path for deterministic testing (e.g. "/checker" or "/fr/playground?scenario=2"). */
  initialPath?: string;
  children: ReactNode;
}

/**
 * Zero-dependency History API router synchronized bidirectionally with
 * `@zetik/ui`'s `I18nProvider` EN <-> FR switcher.
 */
export function PortalRouterProvider({ initialPath, children }: PortalRouterProviderProps) {
  const { locale, setLocale } = useLocale();

  const [location, setLocation] = useState<PortalLocation>(() => {
    if (initialPath !== undefined) {
      const { pathname, search } = splitPathAndSearch(initialPath);
      const parsed = parsePortalLocation(pathname, search);
      return { ...parsed, locale };
    }
    if (typeof window !== "undefined") {
      const parsed = parsePortalLocation(window.location.pathname, window.location.search);
      return { ...parsed, locale };
    }
    return { route: "home", locale, search: "" };
  });

  const prevLocaleRef = useRef<Locale>(locale);
  const locationRef = useRef<PortalLocation>(location);
  locationRef.current = location;

  // Keep document.title synchronized with the active route and locale.
  useEffect(() => {
    if (typeof document !== "undefined") {
      document.title = PORTAL_SEO_ROUTES[location.route][locale].plainTitle;
    }
  }, [location.route, locale]);

  // Synchronize I18nProvider locale changes (e.g. clicking LanguageSwitcher) -> History API URL.
  useEffect(() => {
    if (locale === prevLocaleRef.current) {
      return;
    }
    prevLocaleRef.current = locale;
    const current = locationRef.current;
    if (current.locale === locale) {
      return;
    }
    const nextPath = buildPortalPath(current.route, locale, current.search);
    if (typeof window !== "undefined") {
      window.history.pushState(null, "", nextPath);
    }
    setLocation({ ...current, locale });
  }, [locale]);

  // Synchronize browser Back/Forward (popstate) -> router state and I18nProvider locale.
  useEffect(() => {
    if (typeof window === "undefined") {
      return;
    }
    const handlePopState = () => {
      const parsed = parsePortalLocation(window.location.pathname, window.location.search);
      setLocation(parsed);
      if (parsed.locale !== prevLocaleRef.current) {
        prevLocaleRef.current = parsed.locale;
        setLocale(parsed.locale);
      }
    };
    window.addEventListener("popstate", handlePopState);
    return () => window.removeEventListener("popstate", handlePopState);
  }, [setLocale]);

  const navigate = useCallback(
    (route: PortalRouteId, options?: NavigateOptions) => {
      const targetLocale = options?.locale ?? prevLocaleRef.current;
      const rawSearch = options?.search ?? "";
      const targetSearch = rawSearch && !rawSearch.startsWith("?") ? `?${rawSearch}` : rawSearch;
      const rawHash = options?.hash ?? "";
      const targetHash = rawHash && !rawHash.startsWith("#") ? `#${rawHash}` : rawHash;
      const nextPath = buildPortalPath(route, targetLocale, targetSearch, targetHash);

      if (typeof window !== "undefined") {
        if (options?.replace) {
          window.history.replaceState(null, "", nextPath);
        } else {
          window.history.pushState(null, "", nextPath);
        }
      }

      setLocation({ route, locale: targetLocale, search: targetSearch });

      if (targetHash && !options?.skipHashScroll && typeof document !== "undefined") {
        const targetId = targetHash.slice(1);
        requestAnimationFrame(() => {
          document.getElementById(targetId)?.scrollIntoView?.();
        });
      }

      if (targetLocale !== prevLocaleRef.current) {
        prevLocaleRef.current = targetLocale;
        setLocale(targetLocale);
      }
    },
    [setLocale],
  );

  const value = useMemo<PortalRouterContextValue>(
    () => ({ location, navigate }),
    [location, navigate],
  );

  return <PortalRouterContext.Provider value={value}>{children}</PortalRouterContext.Provider>;
}

/** Reads the active portal route location and programmatic `navigate` helper. */
export function usePortalRouter(): PortalRouterContextValue {
  const context = useContext(PortalRouterContext);
  if (!context) {
    throw new Error("usePortalRouter must be used within a PortalRouterProvider");
  }
  return context;
}

export interface PortalLinkProps
  extends Omit<AnchorHTMLAttributes<HTMLAnchorElement>, "href" | "onClick"> {
  to: PortalRouteId;
  search?: string;
  hash?: string;
  targetLocale?: Locale;
  onClick?: (event: MouseEvent<HTMLAnchorElement>) => void;
}

/** Client-side anchor that updates the History API path while preserving native modified clicks. */
export function PortalLink({
  to,
  search = "",
  hash = "",
  targetLocale,
  onClick,
  children,
  ...rest
}: PortalLinkProps) {
  const { location, navigate } = usePortalRouter();
  const effectiveLocale = targetLocale ?? location.locale;
  const href = buildPortalPath(to, effectiveLocale, search, hash);

  const handleClick = (event: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(event);
    if (
      event.defaultPrevented ||
      event.button !== 0 ||
      event.metaKey ||
      event.ctrlKey ||
      event.shiftKey ||
      event.altKey
    ) {
      return;
    }
    event.preventDefault();
    navigate(to, { search, hash, locale: effectiveLocale });
  };

  return (
    <a href={href} onClick={handleClick} {...rest}>
      {children}
    </a>
  );
}
