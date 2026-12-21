import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const CSS_PATH = resolve(import.meta.dirname, "styles/antigravity.css");

function relativeLuminance(hex: string): number {
  const clean = hex.replace("#", "");
  if (clean.length !== 6) {
    throw new Error(`Expected 6-digit hex color, got ${hex}`);
  }
  const channels = [0, 2, 4].map((offset) => {
    const normalized = Number.parseInt(clean.slice(offset, offset + 2), 16) / 255;
    return normalized <= 0.04045
      ? normalized / 12.92
      : ((normalized + 0.055) / 1.055) ** 2.4;
  });
  const [r = 0, g = 0, b = 0] = channels;
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrastRatio(fg: string, bg: string): number {
  const l1 = relativeLuminance(fg);
  const l2 = relativeLuminance(bg);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

function extractBlock(css: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = css.match(new RegExp(`${escaped}\\s*\\{([^}]*)\\}`));
  if (!match || !match[1]) {
    throw new Error(`CSS block not found for selector: ${selector}`);
  }
  return match[1];
}

function extractTokens(block: string): Record<string, string> {
  const tokens: Record<string, string> = {};
  for (const match of block.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) {
    const name = match[1];
    const value = match[2];
    if (name && value) {
      tokens[name] = value.trim();
    }
  }
  return tokens;
}

describe("@zetik/ui industrial graphite design tokens & CSS motion", () => {
  const css = readFileSync(CSS_PATH, "utf8");
  const themeTokens = extractTokens(extractBlock(css, "@theme"));
  const darkTokens = extractTokens(
    extractBlock(css, ':root,\n:root.dark,\n[data-theme="dark"]'),
  );
  const lightTokens = extractTokens(extractBlock(css, '[data-theme="light"]'));

  it("declares class and data-theme dark custom variant for Tailwind v4", () => {
    expect(css).toContain(
      '@custom-variant dark (&:where(.dark, .dark *, [data-theme="dark"], [data-theme="dark"] *));',
    );
  });

  it("defines matte industrial graphite dark tokens as :root default", () => {
    expect(darkTokens["--surface-0"]).toBe("#0c0d0e");
    expect(darkTokens["--surface-1"]).toBe("#141517");
    expect(darkTokens["--surface-2"]).toBe("#1b1d20");
    expect(darkTokens["--surface-canvas"]).toBe("#ffffff");
    expect(darkTokens["--surface-canvas-ink"]).toBe("#000000");
    expect(darkTokens["--focus-ring"]).toBe("#f97316");
  });

  it("defines neutral-warm technical-paper light tokens with pinned thermal canvas", () => {
    expect(lightTokens["--surface-0"]).toBe("#f6f6f4");
    expect(lightTokens["--surface-1"]).toBe("#ffffff");
    expect(lightTokens["--surface-2"]).toBe("#efefec");
    expect(lightTokens["--border-subtle"]).toBe("#e2e2de");
    expect(lightTokens["--surface-canvas"]).toBe("#ffffff");
    expect(lightTokens["--surface-canvas-ink"]).toBe("#000000");
  });

  it("meets WCAG 2.2 AA contrast ratios across primary CTA, text, and focus tokens", () => {
    const orange = themeTokens["--color-thermal-orange"] ?? "";
    const orangeHover = themeTokens["--color-thermal-orange-hover"] ?? "";
    const orangeInk = themeTokens["--color-thermal-orange-ink"] ?? "";

    expect(orange).toBe("#f97316");
    expect(orangeHover).toBe("#fb923c");
    expect(orangeInk).toBe("#0b0c0d");
    expect(contrastRatio(orangeInk, orange)).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio(orangeInk, orangeHover)).toBeGreaterThanOrEqual(4.5);

    for (const surfaceKey of ["--surface-0", "--surface-1", "--surface-2"] as const) {
      const darkBg = darkTokens[surfaceKey] ?? "";
      expect(contrastRatio(darkTokens["--text-primary"] ?? "", darkBg)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(darkTokens["--text-secondary"] ?? "", darkBg)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(darkTokens["--text-muted"] ?? "", darkBg)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(darkTokens["--focus-ring"] ?? "", darkBg)).toBeGreaterThanOrEqual(3.0);

      const lightBg = lightTokens[surfaceKey] ?? "";
      expect(contrastRatio(lightTokens["--text-primary"] ?? "", lightBg)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(lightTokens["--text-secondary"] ?? "", lightBg)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(lightTokens["--text-muted"] ?? "", lightBg)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(lightTokens["--focus-ring"] ?? "", lightBg)).toBeGreaterThanOrEqual(3.0);
    }

    expect(contrastRatio(darkTokens["--color-thermal-orange-text"] ?? "", darkTokens["--surface-1"] ?? "")).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio(lightTokens["--color-thermal-orange-text"] ?? "", lightTokens["--surface-0"] ?? "")).toBeGreaterThanOrEqual(4.5);

    const danger = themeTokens["--color-danger"] ?? "";
    const dangerHover = themeTokens["--color-danger-hover"] ?? "";
    expect(danger).toBe("#dc2626");
    expect(dangerHover).toBe("#b91c1c");
    expect(contrastRatio("#ffffff", danger)).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio("#ffffff", dangerHover)).toBeGreaterThanOrEqual(4.5);

    for (const semanticKey of [
      "--color-optical-text",
      "--color-amber-text",
      "--color-safety-red-text",
    ] as const) {
      for (const surfaceKey of ["--surface-0", "--surface-1", "--surface-2"] as const) {
        expect(
          contrastRatio(darkTokens[semanticKey] ?? "", darkTokens[surfaceKey] ?? ""),
          `${semanticKey} on dark ${surfaceKey}`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(lightTokens[semanticKey] ?? "", lightTokens[surfaceKey] ?? ""),
          `${semanticKey} on light ${surfaceKey}`,
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("provides restrained CSS-only mechanical motion, scan-line, and hero grid/ruler utilities", () => {
    expect(themeTokens["--motion-duration-fast"]).toBe("120ms");
    expect(themeTokens["--motion-duration-base"]).toBe("150ms");
    expect(themeTokens["--motion-duration-slow"]).toBe("180ms");
    expect(themeTokens["--motion-ease-mechanical"]).toBe("cubic-bezier(0.2, 0, 0, 1)");

    expect(css).toContain(".zetik-transition-fast");
    expect(css).toContain(".zetik-transition");
    expect(css).toContain(".zetik-transition-slow");
    expect(css).toContain(".zetik-press");
    expect(css).toContain(".zetik-crossfade");
    expect(css).toContain(".zetik-icon-swap");
    expect(css).toContain(".zetik-scan-line");
    expect(css).toContain(".zetik-scan-line--idle");
    expect(css).toContain("@keyframes zetik-scan-sweep");
    expect(css).toContain("outline-color: var(--focus-ring);");
    expect(css).toContain(".zetik-hero-grid");
    expect(css).toContain(".zetik-hero-rulers");

    // Zero infinite idle animation loops in shared CSS.
    expect(css).not.toMatch(/animation[^;]*\binfinite\b/i);
    expect(css).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)/);
  });
});
