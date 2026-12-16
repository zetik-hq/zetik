import "@testing-library/jest-dom/vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import {
  Badge,
  Button,
  I18nProvider,
  LanguageSwitcher,
  SurfaceCard,
  ThemeProvider,
  ThemeToggle,
  createTranslator,
  resolveInitialLocale,
  useI18n,
  useOptionalLocale,
  useTheme,
} from "./index.js";

const DEMO_DICTIONARY = {
  en: {
    greeting: "Thermal preview at {dpi} DPI",
    gradeLabel: "GS1 Grade A",
  },
  fr: {
    greeting: "Apercu thermique a {dpi} DPI",
    gradeLabel: "GS1 Grade A",
  },
} as const;

function I18nConsumer() {
  const { locale, t } = useI18n(DEMO_DICTIONARY);
  return (
    <div>
      <span data-testid="active-locale">{locale}</span>
      <span data-testid="translated-text">{t("greeting", { dpi: 300 })}</span>
      <LanguageSwitcher />
    </div>
  );
}

function ThemeConsumer() {
  const { theme } = useTheme();
  return (
    <div>
      <span data-testid="active-theme">{theme}</span>
      <ThemeToggle />
    </div>
  );
}

describe("@zetik/ui i18n primitives", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });

  it("resolves initial locale from navigator language with en fallback", () => {
    expect(resolveInitialLocale("fr-FR")).toBe("fr");
    expect(resolveInitialLocale("fr-CA")).toBe("fr");
    expect(resolveInitialLocale("fr")).toBe("fr");
    expect(resolveInitialLocale("en-US")).toBe("en");
    expect(resolveInitialLocale("de-DE")).toBe("en");
    expect(resolveInitialLocale(undefined)).toBe("en");
  });

  it("translates typed keys with interpolation and switches EN/FR interactively", async () => {
    const user = userEvent.setup();
    const translateEn = createTranslator(DEMO_DICTIONARY, "en");
    const translateFr = createTranslator(DEMO_DICTIONARY, "fr");
    expect(translateEn("greeting", { dpi: 600 })).toBe("Thermal preview at 600 DPI");
    expect(translateFr("greeting", { dpi: 600 })).toBe("Apercu thermique a 600 DPI");

    render(
      <I18nProvider initialLocale="en">
        <I18nConsumer />
      </I18nProvider>,
    );

    expect(screen.getByTestId("active-locale")).toHaveTextContent("en");
    expect(screen.getByTestId("translated-text")).toHaveTextContent("Thermal preview at 300 DPI");
    expect(document.documentElement.lang).toBe("en");

    await user.click(screen.getByRole("button", { name: /FR/i }));
    expect(screen.getByTestId("active-locale")).toHaveTextContent("fr");
    expect(screen.getByTestId("translated-text")).toHaveTextContent("Apercu thermique a 300 DPI");
    expect(document.documentElement.lang).toBe("fr");
  });

  it("reads the provider locale when mounted and the fallback without a provider", () => {
    function LocaleProbe() {
      return <span data-testid="optional-locale">{useOptionalLocale("en")}</span>;
    }
    const { unmount } = render(<LocaleProbe />);
    expect(screen.getByTestId("optional-locale")).toHaveTextContent("en");
    unmount();

    render(
      <I18nProvider initialLocale="fr">
        <LocaleProbe />
      </I18nProvider>,
    );
    expect(screen.getByTestId("optional-locale")).toHaveTextContent("fr");
  });
});

describe("@zetik/ui theme & Antigravity primitives", () => {
  beforeEach(() => {
    window.localStorage.clear();
    document.documentElement.classList.remove("dark");
    delete document.documentElement.dataset.theme;
  });

  it("toggles Light/Dark theme and updates document root attributes", async () => {
    const user = userEvent.setup();

    render(
      <ThemeProvider initialTheme="light">
        <ThemeConsumer />
      </ThemeProvider>,
    );

    expect(screen.getByTestId("active-theme")).toHaveTextContent("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(document.documentElement.classList.contains("dark")).toBe(false);

    await user.click(screen.getByRole("button", { name: /dark|sombre|theme/i }));

    expect(screen.getByTestId("active-theme")).toHaveTextContent("dark");
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });

  it("renders semantic Antigravity Button, Badge, and SurfaceCard primitives", () => {
    render(
      <SurfaceCard elevation={2}>
        <Badge variant="optical">GS1 Grade A</Badge>
        <Button variant="primary">Print Thermal</Button>
      </SurfaceCard>,
    );

    expect(screen.getByText("GS1 Grade A")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Print Thermal" })).toBeInTheDocument();
  });
});
