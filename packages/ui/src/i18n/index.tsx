import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { Languages } from "lucide-react";
import { cn } from "../lib/cn.js";

export type Locale = "en" | "fr";

export type TranslationDictionary<K extends string = string> = Readonly<
  Record<Locale, Readonly<Record<K, string>>>
>;

export type TranslationParams = Readonly<Record<string, string | number>>;

const LOCALE_STORAGE_KEY = "zetik.locale";

/** Resolves initial EN/FR locale from storage or navigator language (fallback "en"). */
export function resolveInitialLocale(
  navigatorLanguage?: string,
  storage?: Pick<Storage, "getItem"> | null,
): Locale {
  try {
    const stored = storage?.getItem(LOCALE_STORAGE_KEY);
    if (stored === "en" || stored === "fr") {
      return stored;
    }
  } catch {
    // Ignore restricted storage access in sandboxed contexts.
  }

  const normalized = (navigatorLanguage ?? "").trim().toLowerCase();
  if (normalized === "fr" || normalized.startsWith("fr-")) {
    return "fr";
  }
  return "en";
}

/** Creates a strictly typed translator function for a given dictionary and locale. */
export function createTranslator<K extends string>(
  dictionary: TranslationDictionary<K>,
  locale: Locale,
): (key: K, params?: TranslationParams) => string {
  return (key: K, params?: TranslationParams): string => {
    const template = dictionary[locale][key];
    if (!params) {
      return template;
    }
    return template.replace(/\{(\w+)\}/g, (_match, token: string) => {
      const replacement = params[token];
      return replacement !== undefined ? String(replacement) : `{${token}}`;
    });
  };
}

interface I18nContextValue {
  locale: Locale;
  setLocale: (locale: Locale) => void;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export interface I18nProviderProps {
  initialLocale?: Locale;
  children: ReactNode;
}

/** Provides active EN/FR locale state synchronized with document.documentElement.lang. */
export function I18nProvider({ initialLocale, children }: I18nProviderProps) {
  const [locale, setLocaleState] = useState<Locale>(() => {
    if (initialLocale) {
      return initialLocale;
    }
    const navLang = typeof navigator !== "undefined" ? navigator.language : undefined;
    const storage = typeof window !== "undefined" ? window.localStorage : null;
    return resolveInitialLocale(navLang, storage);
  });

  useEffect(() => {
    if (typeof document !== "undefined") {
      document.documentElement.lang = locale;
    }
  }, [locale]);

  const setLocale = useCallback((next: Locale) => {
    setLocaleState(next);
    try {
      if (typeof window !== "undefined") {
        window.localStorage.setItem(LOCALE_STORAGE_KEY, next);
      }
    } catch {
      // Ignore storage write errors in restricted contexts.
    }
  }, []);

  const value = useMemo<I18nContextValue>(
    () => ({ locale, setLocale }),
    [locale, setLocale],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

/** Reads the active locale and setter from I18nProvider. */
export function useLocale(): I18nContextValue {
  const context = useContext(I18nContext);
  if (!context) {
    throw new Error("useLocale must be used within an I18nProvider");
  }
  return context;
}

/**
 * Reads the active locale from I18nProvider, or returns `fallback` when no
 * provider is mounted. For shared components embedded in apps without i18n.
 */
export function useOptionalLocale(fallback: Locale = "en"): Locale {
  return useContext(I18nContext)?.locale ?? fallback;
}

/** Returns active locale, setter, and strictly typed translator for the provided dictionary. */
export function useI18n<K extends string>(dictionary: TranslationDictionary<K>) {
  const { locale, setLocale } = useLocale();
  const t = useMemo(() => createTranslator(dictionary, locale), [dictionary, locale]);
  return { locale, setLocale, t };
}

export interface LanguageSwitcherProps {
  className?: string;
}

/** Compact EN / FR segmented language switcher for application headers. */
export function LanguageSwitcher({ className }: LanguageSwitcherProps) {
  const { locale, setLocale } = useLocale();

  return (
    <div
      role="group"
      aria-label="Language"
      className={cn(
        "inline-flex items-center gap-0.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-0.5",
        className,
      )}
    >
      <span className="px-1.5 text-[var(--text-muted)]" aria-hidden="true">
        <Languages className="h-3.5 w-3.5" strokeWidth={1.75} />
      </span>
      {(["en", "fr"] as const).map((code) => {
        const active = locale === code;
        return (
          <button
            key={code}
            type="button"
            aria-pressed={active}
            onClick={() => setLocale(code)}
            className={cn(
              "font-mono cursor-pointer rounded-[var(--radius-control)] px-2 py-1 text-xs font-semibold uppercase tracking-wide transition-colors",
              active
                ? "bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
                : "text-[var(--text-secondary)] hover:bg-[var(--surface-1)] hover:text-[var(--text-primary)]",
            )}
          >
            {code.toUpperCase()}
          </button>
        );
      })}
    </div>
  );
}
