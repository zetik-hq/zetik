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
  ZETIK_LOGO_PATHS,
  ZetikLogo,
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

  it("defaults to dark theme when no initialTheme or localStorage value is set", () => {
    render(
      <ThemeProvider>
        <ThemeConsumer />
      </ThemeProvider>,
    );

    expect(screen.getByTestId("active-theme")).toHaveTextContent("dark");
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });

  it("honors explicit localStorage preference over the dark default and persists toggles", async () => {
    const user = userEvent.setup();
    window.localStorage.setItem("zetik.theme", "light");

    const { unmount } = render(
      <ThemeProvider>
        <ThemeConsumer />
      </ThemeProvider>,
    );

    expect(screen.getByTestId("active-theme")).toHaveTextContent("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(document.documentElement.classList.contains("dark")).toBe(false);

    await user.click(screen.getByRole("button", { name: /switch to dark theme/i }));

    expect(screen.getByTestId("active-theme")).toHaveTextContent("dark");
    expect(window.localStorage.getItem("zetik.theme")).toBe("dark");
    unmount();

    render(
      <ThemeProvider>
        <ThemeConsumer />
      </ThemeProvider>,
    );
    expect(screen.getByTestId("active-theme")).toHaveTextContent("dark");
  });

  it("lets initialTheme prop override a stored localStorage preference", () => {
    window.localStorage.setItem("zetik.theme", "dark");

    render(
      <ThemeProvider initialTheme="light">
        <ThemeConsumer />
      </ThemeProvider>,
    );

    expect(screen.getByTestId("active-theme")).toHaveTextContent("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(document.documentElement.classList.contains("dark")).toBe(false);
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
        <Button variant="danger">Revoke</Button>
      </SurfaceCard>,
    );

    expect(screen.getByText("GS1 Grade A")).toBeInTheDocument();
    const primary = screen.getByRole("button", { name: "Print Thermal" });
    expect(primary).toHaveClass("bg-[var(--color-thermal-orange)]");
    expect(primary).toHaveClass("text-[var(--color-thermal-orange-ink)]");
    expect(primary).toHaveClass("hover:bg-[var(--color-thermal-orange-hover)]");
    expect(primary).not.toHaveClass("text-white");

    const danger = screen.getByRole("button", { name: "Revoke" });
    expect(danger).toHaveClass("bg-[var(--color-danger)]");
    expect(danger).toHaveClass("text-white");
  });

  it("renders active LanguageSwitcher pill with carbon-dark ink on thermal orange", () => {
    render(
      <I18nProvider initialLocale="en">
        <LanguageSwitcher />
      </I18nProvider>,
    );

    const active = screen.getByRole("button", { name: "EN" });
    const inactive = screen.getByRole("button", { name: "FR" });
    expect(active).toHaveAttribute("aria-pressed", "true");
    expect(active).toHaveClass("bg-[var(--color-thermal-orange)]");
    expect(active).toHaveClass("text-[var(--color-thermal-orange-ink)]");
    expect(active).not.toHaveClass("text-white");
    expect(inactive).toHaveAttribute("aria-pressed", "false");
  });

  it("renders ZetikLogo variants with theme-adaptive fills and accessible markup", () => {
    const { container, rerender } = render(<ZetikLogo />);
    expect(screen.getByText("ZETIK")).toBeInTheDocument();
    const fullSvg = container.querySelector("svg");
    expect(fullSvg).toHaveAttribute("viewBox", ZETIK_LOGO_PATHS.viewBox);
    expect(fullSvg).toHaveAttribute("aria-hidden", "true");
    expect(fullSvg).not.toHaveAttribute("role", "img");

    const paths = Array.from(fullSvg?.querySelectorAll("path") ?? []);
    expect(paths).toHaveLength(3);
    expect(paths[0]).toHaveAttribute("fill", "currentColor");
    expect(paths[1]).toHaveAttribute("fill", "var(--color-thermal-orange, #f97316)");
    expect(paths[2]).toHaveAttribute("fill", "currentColor");

    rerender(<ZetikLogo variant="mark" size="sm" label="Zetik home" />);
    expect(screen.queryByText("ZETIK")).not.toBeInTheDocument();
    const markImg = screen.getByRole("img", { name: "Zetik home" });
    expect(markImg).toHaveClass("h-5", "w-5");

    rerender(<ZetikLogo variant="boxed" size="lg" />);
    const boxedImg = screen.getByRole("img", { name: "Zetik" });
    expect(boxedImg).toHaveClass("h-8", "w-8");
    expect(boxedImg.parentElement).toHaveClass("bg-[var(--surface-1)]", "border-[var(--border-subtle)]");

    rerender(<ZetikLogo variant="mark" decorative data-testid="decorative-logo" />);
    const wrapper = screen.getByTestId("decorative-logo");
    expect(wrapper).toHaveAttribute("aria-hidden", "true");
    expect(wrapper.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
  });
});
