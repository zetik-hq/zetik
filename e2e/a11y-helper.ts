import { expect, type Page } from "@playwright/test";

export type A11yRule =
  | "contrast"
  | "landmarks"
  | "headings"
  | "accessible-names"
  | "focus-ring"
  | "reduced-motion"
  | "horizontal-overflow"
  | "tap-targets";

export interface A11yViewport {
  name: string;
  width: number;
  height: number;
}

export interface A11yIssue {
  rule: A11yRule;
  message: string;
  viewport?: string;
  selector?: string;
  detail?: Record<string, string | number>;
}

export interface CheckContrastOptions {
  minNormalRatio?: number;
  minLargeRatio?: number;
  ignoreSelectors?: readonly string[];
}

export interface CheckFocusRingsOptions {
  sampleLimit?: number;
  minOutlineContrast?: number;
  ignoreSelectors?: readonly string[];
}

export interface CheckTapTargetsOptions {
  selector?: string;
  minWidth?: number;
  minHeight?: number;
  ignoreSelectors?: readonly string[];
}

export interface RunA11yAuditOptions {
  viewports?: readonly A11yViewport[];
  contrast?: CheckContrastOptions;
  focusRings?: CheckFocusRingsOptions;
  tapTargets?: CheckTapTargetsOptions;
  checkLandmarks?: boolean;
  checkHeadings?: boolean;
  checkAccessibleNames?: boolean;
  checkFocusRings?: boolean;
  checkReducedMotion?: boolean;
  checkOverflow?: boolean;
  checkTapTargets?: boolean;
  assert?: boolean;
}

export interface A11yAuditReport {
  issues: A11yIssue[];
  viewportsChecked: string[];
}

export const DEFAULT_A11Y_VIEWPORTS: readonly A11yViewport[] = [
  { name: "desktop", width: 1280, height: 800 },
  { name: "mobile", width: 390, height: 844 },
];

const DEFAULT_TAP_TARGET_SELECTOR =
  'button, a[href], [role="button"], input[type="submit"], input[type="button"], [role="switch"]';

/**
 * Waits for non-infinite Web/CSS Animations and transitions to finish so
 * subsequent reduced-motion and contrast checks inspect settled styles.
 */
export async function settleAnimations(page: Page): Promise<void> {
  await page.evaluate(async () => {
    await new Promise((resolve) => requestAnimationFrame(() => resolve(undefined)));
    await new Promise((resolve) => requestAnimationFrame(() => resolve(undefined)));
    const finite = document
      .getAnimations()
      .filter((anim) => anim.effect?.getComputedTiming().iterations !== Number.POSITIVE_INFINITY);
    await Promise.allSettled(finite.map((anim) => anim.finished));
  });
}

/**
 * Clicks a theme toggle button, waits for `data-theme` to match `expectedTheme`,
 * and settles any resulting CSS transitions before auditing contrast or motion.
 */
export async function toggleThemeAndSettle(
  page: Page,
  buttonName: string | RegExp,
  expectedTheme: "dark" | "light",
): Promise<void> {
  await page.getByRole("button", { name: buttonName }).click();
  await expect
    .poll(() => page.evaluate(() => document.documentElement.dataset.theme))
    .toBe(expectedTheme);
  await settleAnimations(page);
}

type ColorCheckRequest =
  | {
      mode: "contrast";
      normalMin: number;
      largeMin: number;
      ignored: string[];
    }
  | {
      mode: "focus";
      priorSnapshots: Array<{ index: number; boxShadow: string; borderColor: string }>;
      ignored: string[];
      minContrast: number;
    };

async function evaluateColorCheck(page: Page, request: ColorCheckRequest) {
  return page.evaluate((req) => {
    type Rgba = [number, number, number, number];
    const canvas = document.createElement("canvas");
    canvas.width = 1;
    canvas.height = 1;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });

    const parseColor = (raw: string): Rgba | null => {
      if (!ctx || !raw || raw === "transparent") {
        return raw === "transparent" ? [0, 0, 0, 0] : null;
      }
      ctx.clearRect(0, 0, 1, 1);
      ctx.fillStyle = "rgba(0, 0, 0, 0)";
      ctx.fillStyle = raw;
      ctx.fillRect(0, 0, 1, 1);
      const data = ctx.getImageData(0, 0, 1, 1).data;
      return [data[0] ?? 0, data[1] ?? 0, data[2] ?? 0, (data[3] ?? 0) / 255];
    };

    const composite = (fg: Rgba, bg: Rgba): Rgba => {
      const outA = fg[3] + bg[3] * (1 - fg[3]);
      if (outA <= 0) {
        return [0, 0, 0, 0];
      }
      return [
        (fg[0] * fg[3] + bg[0] * bg[3] * (1 - fg[3])) / outA,
        (fg[1] * fg[3] + bg[1] * bg[3] * (1 - fg[3])) / outA,
        (fg[2] * fg[3] + bg[2] * bg[3] * (1 - fg[3])) / outA,
        outA,
      ];
    };

    const luminance = (c: Rgba): number => {
      const [r, g, b] = [c[0], c[1], c[2]].map((channel) => {
        const v = channel / 255;
        return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
      });
      return 0.2126 * (r ?? 0) + 0.7152 * (g ?? 0) + 0.0722 * (b ?? 0);
    };

    const ratio = (a: Rgba, b: Rgba): number => {
      const l1 = luminance(a);
      const l2 = luminance(b);
      return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
    };

    const selectorOf = (el: Element): string => {
      const testId = el.getAttribute("data-testid");
      if (testId) return `[data-testid="${testId}"]`;
      if (el.id) return `#${el.id}`;
      const tag = el.tagName.toLowerCase();
      const cls =
        typeof el.className === "string"
          ? el.className
              .trim()
              .split(/\s+/)
              .filter(Boolean)
              .slice(0, 2)
              .join(".")
          : "";
      return cls ? `${tag}.${cls}` : tag;
    };

    const isIgnored = (el: Element, ignored: string[]): boolean =>
      ignored.some((sel) => {
        try {
          return Boolean(el.closest(sel));
        } catch {
          return false;
        }
      });

    const effectiveBackground = (start: Element | null): Rgba => {
      const layers: Rgba[] = [];
      let current: Element | null = start;
      while (current) {
        const parsed = parseColor(window.getComputedStyle(current).backgroundColor);
        if (parsed && parsed[3] > 0) {
          layers.push(parsed);
          if (parsed[3] >= 0.999) {
            break;
          }
        }
        current = current.parentElement;
      }
      let acc: Rgba = [255, 255, 255, 1];
      for (let i = layers.length - 1; i >= 0; i -= 1) {
        const layer = layers[i];
        if (layer) {
          acc = composite(layer, acc);
        }
      }
      return acc;
    };

    if (req.mode === "focus") {
      const active = document.activeElement;
      if (!active || active === document.body || active === document.documentElement) {
        return { kind: "none" as const };
      }
      if (isIgnored(active, req.ignored)) {
        return { kind: "skipped" as const };
      }

      const rawIdx = active.getAttribute("data-zetik-a11y-focus-idx");
      const idx = rawIdx !== null ? Number.parseInt(rawIdx, 10) : -1;
      const style = window.getComputedStyle(active);
      const parentBg = effectiveBackground(active.parentElement);

      const outlineWidth = Number.parseFloat(style.outlineWidth) || 0;
      const outlineColor = parseColor(style.outlineColor);
      const hasOutline =
        style.outlineStyle !== "none" &&
        outlineWidth >= 1 &&
        outlineColor !== null &&
        outlineColor[3] > 0.05;

      let outlineContrast = 0;
      if (hasOutline && outlineColor) {
        outlineContrast = ratio(composite(outlineColor, parentBg), parentBg);
      }

      const prior = req.priorSnapshots.find((entry) => entry.index === idx);
      const boxShadowChanged =
        style.boxShadow !== "none" && style.boxShadow !== (prior?.boxShadow ?? "none");
      const borderChanged = prior ? style.borderColor !== prior.borderColor : false;

      let deltaContrast = 0;
      if (boxShadowChanged) {
        const colorTokens =
          style.boxShadow.match(/(?:rgba?|hsla?|color|oklch)\([^)]*\)|#[0-9a-fA-F]{3,8}/g) ?? [];
        for (const token of colorTokens) {
          const parsed = parseColor(token);
          if (parsed && parsed[3] > 0.05) {
            deltaContrast = Math.max(deltaContrast, ratio(composite(parsed, parentBg), parentBg));
          }
        }
      }
      if (borderChanged) {
        const parsedBorder = parseColor(style.borderTopColor || style.borderColor);
        if (parsedBorder && parsedBorder[3] > 0.05) {
          deltaContrast = Math.max(
            deltaContrast,
            ratio(composite(parsedBorder, parentBg), parentBg),
          );
        }
      }

      const passesOutline = hasOutline && outlineContrast + 0.01 >= req.minContrast;
      const passesDelta =
        (boxShadowChanged || borderChanged) && deltaContrast + 0.01 >= req.minContrast;

      return {
        kind: "checked" as const,
        idx,
        selector: selectorOf(active),
        hasOutline,
        outlineContrast: Number(outlineContrast.toFixed(2)),
        outlineWidth,
        boxShadowChanged,
        borderChanged,
        deltaContrast: Number(deltaContrast.toFixed(2)),
        passesContrast: passesOutline || passesDelta,
      };
    }

    const isHiddenOrDisabled = (el: Element): boolean => {
      if (el.closest('[aria-hidden="true"], [hidden], script, style, noscript, svg, canvas')) {
        return true;
      }
      if (el.matches(':disabled, [aria-disabled="true"]')) {
        return true;
      }
      const style = window.getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") {
        return true;
      }
      const rect = el.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) {
        return true;
      }
      if (
        rect.width <= 2 &&
        rect.height <= 2 &&
        (style.overflow === "hidden" || style.overflowX === "hidden")
      ) {
        return true;
      }
      return false;
    };

    const effectiveOpacity = (el: Element): number => {
      let opacity = 1;
      let current: Element | null = el;
      while (current) {
        const value = Number.parseFloat(window.getComputedStyle(current).opacity);
        if (Number.isFinite(value)) {
          opacity *= value;
        }
        current = current.parentElement;
      }
      return opacity;
    };

    const hasDirectText = (el: Element): boolean => {
      for (const node of Array.from(el.childNodes)) {
        if (node.nodeType === Node.TEXT_NODE && (node.textContent ?? "").trim().length > 0) {
          return true;
        }
      }
      return false;
    };

    const isTextFormControl = (
      el: Element,
    ): el is HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement => {
      if (el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement) {
        return true;
      }
      if (el instanceof HTMLInputElement) {
        return !["hidden", "checkbox", "radio", "range", "file", "color"].includes(el.type);
      }
      return false;
    };

    const findings: A11yIssue[] = [];
    const seen = new Set<string>();
    const checkSample = (
      el: Element,
      rawColor: string,
      snippet: string,
      fontSize: number,
      fontWeight: number,
      opacity: number,
      labelSuffix = "",
    ) => {
      const fgRaw = parseColor(rawColor);
      if (!fgRaw) return;
      const bg = effectiveBackground(el);
      const fg = composite([fgRaw[0], fgRaw[1], fgRaw[2], fgRaw[3] * opacity], bg);
      const cr = ratio(fg, bg);
      const isLargeText = fontSize >= 24 || (fontSize >= 18.66 && fontWeight >= 700);
      const threshold = isLargeText ? req.largeMin : req.normalMin;
      if (cr + 0.01 < threshold) {
        const selector = `${selectorOf(el)}${labelSuffix}`;
        const key = `${selector}:${cr.toFixed(2)}:${snippet}`;
        if (seen.has(key)) return;
        seen.add(key);
        findings.push({
          rule: "contrast",
          selector,
          message: `Contrast ${cr.toFixed(2)}:1 is below ${threshold.toFixed(1)}:1 for "${snippet}"`,
          detail: {
            ratio: Number(cr.toFixed(2)),
            required: threshold,
            fontSize: Number(fontSize.toFixed(1)),
            fontWeight,
          },
        });
      }
    };

    for (const el of Array.from(document.querySelectorAll("*"))) {
      if (isHiddenOrDisabled(el) || isIgnored(el, req.ignored)) {
        continue;
      }
      const opacity = effectiveOpacity(el);
      if (opacity <= 0.01) {
        continue;
      }
      const style = window.getComputedStyle(el);
      const fontSize = Number.parseFloat(style.fontSize) || 16;
      const fontWeight = Number.parseInt(style.fontWeight, 10) || 400;

      if (isTextFormControl(el)) {
        if (el instanceof HTMLSelectElement) {
          const selected = el.selectedOptions[0]?.textContent?.trim() ?? "";
          if (selected) {
            checkSample(el, style.color, selected.slice(0, 40), fontSize, fontWeight, opacity);
          }
        } else if (el.value.trim().length > 0) {
          checkSample(
            el,
            style.color,
            el.value.trim().replace(/\s+/g, " ").slice(0, 40),
            fontSize,
            fontWeight,
            opacity,
          );
        } else if (el.placeholder.trim().length > 0) {
          const phStyle = window.getComputedStyle(el, "::placeholder");
          const phOpacity = Number.parseFloat(phStyle.opacity);
          const effectivePhOpacity =
            opacity * (Number.isFinite(phOpacity) ? phOpacity : 1);
          checkSample(
            el,
            phStyle.color,
            el.placeholder.trim().replace(/\s+/g, " ").slice(0, 40),
            Number.parseFloat(phStyle.fontSize) || fontSize,
            Number.parseInt(phStyle.fontWeight, 10) || fontWeight,
            effectivePhOpacity,
            "::placeholder",
          );
        }
        continue;
      }

      if (!hasDirectText(el)) {
        continue;
      }
      const snippet = (el.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 40);
      checkSample(el, style.color, snippet, fontSize, fontWeight, opacity);
    }
    return { kind: "contrast" as const, findings };
  }, request);
}

/**
 * Checks computed foreground/background luminance contrast for visible text elements
 * and form controls (including input/textarea values, select options, and placeholders).
 * Uses a 1x1 offscreen canvas so CSS Color Level 4 formats (oklch, color(srgb ...),
 * color-mix) are normalized identically to Chromium rendering.
 */
export async function checkColorContrast(
  page: Page,
  options: CheckContrastOptions = {},
): Promise<A11yIssue[]> {
  const result = await evaluateColorCheck(page, {
    mode: "contrast",
    normalMin: options.minNormalRatio ?? 4.5,
    largeMin: options.minLargeRatio ?? 3.0,
    ignored: [...(options.ignoreSelectors ?? [])],
  });
  return result.kind === "contrast" ? result.findings : [];
}

/**
 * Checks main landmark presence, heading order (h1 present, no skipped heading levels),
 * image alt attributes, and accessible names on visible interactive controls.
 */
export async function checkLandmarksAndHeadings(
  page: Page,
  options: {
    checkLandmarks?: boolean;
    checkHeadings?: boolean;
    checkAccessibleNames?: boolean;
  } = {},
): Promise<A11yIssue[]> {
  const flags = {
    landmarks: options.checkLandmarks ?? true,
    headings: options.checkHeadings ?? true,
    names: options.checkAccessibleNames ?? true,
  };

  return page.evaluate(({ landmarks, headings, names }) => {
    const issues: A11yIssue[] = [];

    const isVisible = (el: Element): boolean => {
      if (el.closest('[aria-hidden="true"], [hidden]')) {
        return false;
      }
      const style = window.getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") {
        return false;
      }
      const rect = el.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0;
    };

    const selectorOf = (el: Element): string => {
      const testId = el.getAttribute("data-testid");
      if (testId) return `[data-testid="${testId}"]`;
      if (el.id) return `#${el.id}`;
      return el.tagName.toLowerCase();
    };

    const textWithoutHidden = (node: Node): string => {
      if (node.nodeType === Node.TEXT_NODE) {
        return node.textContent ?? "";
      }
      if (!(node instanceof Element)) {
        return "";
      }
      if (node.getAttribute("aria-hidden") === "true") {
        return "";
      }
      if (node.tagName === "IMG") {
        return node.getAttribute("alt") ?? "";
      }
      return Array.from(node.childNodes).map(textWithoutHidden).join(" ");
    };

    const accessibleName = (el: Element): string => {
      const labelledBy = el.getAttribute("aria-labelledby");
      if (labelledBy) {
        const text = labelledBy
          .trim()
          .split(/\s+/)
          .map((id) => document.getElementById(id)?.textContent ?? "")
          .join(" ")
          .trim();
        if (text) return text;
      }
      const ariaLabel = el.getAttribute("aria-label")?.trim();
      if (ariaLabel) return ariaLabel;

      if (
        el instanceof HTMLInputElement ||
        el instanceof HTMLSelectElement ||
        el instanceof HTMLTextAreaElement
      ) {
        if (el.id) {
          const explicitLabel = document.querySelector(`label[for="${CSS.escape(el.id)}"]`);
          const labelText = explicitLabel?.textContent?.trim();
          if (labelText) return labelText;
        }
        const wrapping = el.closest("label");
        const wrapText = wrapping ? textWithoutHidden(wrapping).trim() : "";
        if (wrapText) return wrapText;
        if (el instanceof HTMLInputElement && (el.type === "submit" || el.type === "button")) {
          if (el.value.trim()) return el.value.trim();
        }
      }

      const content = textWithoutHidden(el).replace(/\s+/g, " ").trim();
      if (content) return content;

      const title = el.getAttribute("title")?.trim();
      return title ?? "";
    };

    if (landmarks) {
      const mains = Array.from(document.querySelectorAll('main, [role="main"]')).filter(isVisible);
      if (mains.length === 0) {
        issues.push({
          rule: "landmarks",
          message: "Page is missing a visible <main> landmark.",
        });
      }
    }

    if (headings) {
      const headingEls = Array.from(
        document.querySelectorAll('h1, h2, h3, h4, h5, h6, [role="heading"][aria-level]'),
      ).filter(isVisible);

      const levels = headingEls.map((el) => {
        const ariaLevel = el.getAttribute("aria-level");
        const parsed = ariaLevel
          ? Number.parseInt(ariaLevel, 10)
          : Number.parseInt(el.tagName.slice(1), 10);
        return { el, level: Number.isFinite(parsed) ? parsed : 1 };
      });

      if (!levels.some((entry) => entry.level === 1)) {
        issues.push({
          rule: "headings",
          message: "Page is missing a visible level-1 heading (<h1>).",
        });
      }

      let previous = 0;
      for (const entry of levels) {
        if (previous > 0 && entry.level > previous + 1) {
          issues.push({
            rule: "headings",
            selector: selectorOf(entry.el),
            message: `Heading level skipped from h${previous} to h${entry.level}.`,
            detail: { previousLevel: previous, level: entry.level },
          });
        }
        previous = entry.level;
      }
    }

    if (names) {
      const controls = Array.from(
        document.querySelectorAll(
          'button, a[href], input:not([type="hidden"]), select, textarea, [role="button"], [role="link"], [role="tab"], [role="switch"]',
        ),
      ).filter(isVisible);

      for (const el of controls) {
        if (!accessibleName(el)) {
          issues.push({
            rule: "accessible-names",
            selector: selectorOf(el),
            message: `Interactive <${el.tagName.toLowerCase()}> element lacks an accessible name.`,
          });
        }
      }

      const images = Array.from(document.querySelectorAll("img")).filter(isVisible);
      for (const img of images) {
        if (!img.hasAttribute("alt")) {
          issues.push({
            rule: "accessible-names",
            selector: selectorOf(img),
            message: "Visible <img> element is missing an alt attribute.",
          });
        }
      }
    }

    return issues;
  }, flags);
}

/**
 * Presses real Tab keys through the page and verifies sampled interactive elements
 * display a visible keyboard focus ring (outline or style delta).
 */
export async function checkKeyboardFocusRings(
  page: Page,
  options: CheckFocusRingsOptions = {},
): Promise<A11yIssue[]> {
  const sampleLimit = options.sampleLimit ?? 8;
  const minOutlineContrast = options.minOutlineContrast ?? 3.0;
  const ignoreSelectors = [...(options.ignoreSelectors ?? [])];

  const snapshots = await page.evaluate(() => {
    const map: Array<{
      index: number;
      boxShadow: string;
      borderColor: string;
    }> = [];
    const candidates = Array.from(
      document.querySelectorAll(
        'button, a[href], input:not([type="hidden"]), select, textarea, [tabindex="0"], [role="button"], [role="tab"], [role="switch"]',
      ),
    );
    candidates.forEach((el, index) => {
      el.setAttribute("data-zetik-a11y-focus-idx", String(index));
      const style = window.getComputedStyle(el);
      map.push({
        index,
        boxShadow: style.boxShadow,
        borderColor: style.borderColor,
      });
    });
    return map;
  });

  const issues: A11yIssue[] = [];
  const seenIndices = new Set<number>();

  try {
    await page.evaluate(() => {
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
      document.body.focus();
    });

    for (let step = 0; step < sampleLimit * 2 && seenIndices.size < sampleLimit; step += 1) {
      await page.keyboard.press("Tab");
      const result = await evaluateColorCheck(page, {
        mode: "focus",
        priorSnapshots: snapshots,
        ignored: ignoreSelectors,
        minContrast: minOutlineContrast,
      });

      if (result.kind === "none") {
        break;
      }
      if (result.kind === "skipped") {
        continue;
      }
      if (result.kind !== "checked") {
        continue;
      }
      if (result.idx >= 0) {
        if (seenIndices.has(result.idx)) {
          break;
        }
        seenIndices.add(result.idx);
      }

      if (!result.passesContrast) {
        issues.push({
          rule: "focus-ring",
          selector: result.selector,
          message:
            result.hasOutline
              ? `Focus outline contrast ${result.outlineContrast}:1 is below ${minOutlineContrast.toFixed(1)}:1.`
              : result.boxShadowChanged || result.borderChanged
                ? `Focus border/shadow contrast ${result.deltaContrast}:1 is below ${minOutlineContrast.toFixed(1)}:1.`
                : `Element ${result.selector} has no visible keyboard focus indicator.`,
          detail: {
            outlineWidth: result.outlineWidth,
            outlineContrast: result.outlineContrast,
            deltaContrast: result.deltaContrast,
          },
        });
      }
    }
  } finally {
    await page.evaluate(() => {
      for (const el of Array.from(document.querySelectorAll("[data-zetik-a11y-focus-idx]"))) {
        el.removeAttribute("data-zetik-a11y-focus-idx");
      }
      if (document.activeElement instanceof HTMLElement) {
        document.activeElement.blur();
      }
    });
  }

  return issues;
}

/**
 * Emulates `prefers-reduced-motion: reduce` and checks that animations and transitions
 * collapse below 50 ms and no infinite active animations remain running.
 */
export async function checkReducedMotion(page: Page): Promise<A11yIssue[]> {
  await page.emulateMedia({ reducedMotion: "reduce" });
  try {
    return await page.evaluate(async () => {
      await new Promise((resolve) => requestAnimationFrame(() => resolve(undefined)));

      const parseDurationMs = (raw: string): number => {
        const values = raw
          .split(",")
          .map((token) => token.trim())
          .filter(Boolean)
          .map((token) => {
            if (token.endsWith("ms")) return Number.parseFloat(token);
            if (token.endsWith("s")) return Number.parseFloat(token) * 1000;
            return Number.parseFloat(token);
          })
          .filter((value) => Number.isFinite(value));
        return values.length > 0 ? Math.max(...values) : 0;
      };

      const issues: A11yIssue[] = [];
      const MAX_REDUCED_MS = 50;

      for (const anim of document.getAnimations()) {
        if (anim.playState !== "running") {
          continue;
        }
        const timing = anim.effect?.getComputedTiming();
        const duration = typeof timing?.duration === "number" ? timing.duration : 0;
        const iterations = timing?.iterations ?? 1;
        if (iterations === Number.POSITIVE_INFINITY || duration > MAX_REDUCED_MS) {
          issues.push({
            rule: "reduced-motion",
            message: `Active Web Animation (${duration}ms, iterations=${String(iterations)}) ignores prefers-reduced-motion: reduce.`,
            detail: { durationMs: duration },
          });
        }
      }

      for (const el of Array.from(document.querySelectorAll("*"))) {
        const style = window.getComputedStyle(el);
        if (style.display === "none" || style.visibility === "hidden") {
          continue;
        }

        const animDurationMs = parseDurationMs(style.animationDuration);
        if (
          style.animationName !== "none" &&
          style.animationPlayState === "running" &&
          (animDurationMs > MAX_REDUCED_MS || style.animationIterationCount.includes("infinite"))
        ) {
          issues.push({
            rule: "reduced-motion",
            selector: el.tagName.toLowerCase(),
            message: `CSS animation "${style.animationName}" (${animDurationMs}ms, count=${style.animationIterationCount}) ignores prefers-reduced-motion: reduce.`,
            detail: { durationMs: animDurationMs },
          });
        }

        const transitionDurationMs = parseDurationMs(style.transitionDuration);
        if (style.transitionProperty !== "none" && transitionDurationMs > MAX_REDUCED_MS) {
          issues.push({
            rule: "reduced-motion",
            selector: el.tagName.toLowerCase(),
            message: `CSS transition (${transitionDurationMs}ms) ignores prefers-reduced-motion: reduce.`,
            detail: { durationMs: transitionDurationMs },
          });
        }
      }

      return issues;
    });
  } finally {
    await page.emulateMedia({ reducedMotion: null });
  }
}

/** Verifies the document does not overflow horizontally at the active viewport. */
export async function checkHorizontalOverflow(page: Page): Promise<A11yIssue[]> {
  return page.evaluate(() => {
    const innerWidth = window.innerWidth;
    const scrollWidth = document.documentElement.scrollWidth;
    if (scrollWidth <= innerWidth + 1) {
      return [];
    }
    const offenders = Array.from(document.querySelectorAll("*"))
      .filter((el) => {
        const style = window.getComputedStyle(el);
        if (style.display === "none" || style.visibility === "hidden") return false;
        const rect = el.getBoundingClientRect();
        return rect.width > 0 && rect.right > innerWidth + 1;
      })
      .slice(0, 5)
      .map((el) => {
        const id = el.getAttribute("data-testid") || el.id;
        return id ? `${el.tagName.toLowerCase()}#${id}` : el.tagName.toLowerCase();
      });

    return [
      {
        rule: "horizontal-overflow" as const,
        message: `Horizontal overflow detected: scrollWidth=${scrollWidth}px exceeds viewport=${innerWidth}px (offenders: ${offenders.join(", ") || "unknown"}).`,
        detail: { scrollWidth, innerWidth, overflowPx: scrollWidth - innerWidth },
      },
    ];
  });
}

/**
 * Verifies primary interactive targets meet minimum dimensions (WCAG 2.2 SC 2.5.8
 * defaults to 24x24 px; pass 44x44 px to enforce mobile touch target sizing).
 */
export async function checkTapTargets(
  page: Page,
  options: CheckTapTargetsOptions = {},
): Promise<A11yIssue[]> {
  const selector = options.selector ?? DEFAULT_TAP_TARGET_SELECTOR;
  const minWidth = options.minWidth ?? 24;
  const minHeight = options.minHeight ?? 24;
  const ignoreSelectors = [...(options.ignoreSelectors ?? [])];

  return page.evaluate(
    ({ targetSelector, minW, minH, ignored }) => {
      const issues: A11yIssue[] = [];
      for (const el of Array.from(document.querySelectorAll(targetSelector))) {
        if (el.closest('[aria-hidden="true"], [hidden]')) continue;
        if (el.matches(':disabled, [aria-disabled="true"]')) continue;
        if (
          ignored.some((sel) => {
            try {
              return Boolean(el.closest(sel));
            } catch {
              return false;
            }
          })
        ) {
          continue;
        }
        const style = window.getComputedStyle(el);
        if (style.display === "none" || style.visibility === "hidden") continue;

        // WCAG 2.2 SC 2.5.8 Inline exception for prose links inside text blocks.
        if (
          el.tagName === "A" &&
          style.display === "inline" &&
          el.closest("p, li, blockquote, dd, td")
        ) {
          continue;
        }

        const rect = el.getBoundingClientRect();
        if (rect.width <= 0 || rect.height <= 0) continue;

        if (rect.width < minW - 0.5 || rect.height < minH - 0.5) {
          const testId = el.getAttribute("data-testid");
          const sel = testId
            ? `[data-testid="${testId}"]`
            : el.id
              ? `#${el.id}`
              : el.tagName.toLowerCase();
          issues.push({
            rule: "tap-targets",
            selector: sel,
            message: `Interactive target ${sel} is ${rect.width.toFixed(1)}x${rect.height.toFixed(1)}px (minimum ${minW}x${minH}px).`,
            detail: {
              width: Number(rect.width.toFixed(1)),
              height: Number(rect.height.toFixed(1)),
              minWidth: minW,
              minHeight: minH,
            },
          });
        }
      }
      return issues;
    },
    {
      targetSelector: selector,
      minW: minWidth,
      minH: minHeight,
      ignored: ignoreSelectors,
    },
  );
}

/**
 * Runs the zero-dependency WCAG 2.2 AA audit across desktop (1280px) and mobile (390px)
 * viewports, restoring the caller's original viewport afterward.
 */
export async function runA11yAudit(
  page: Page,
  options: RunA11yAuditOptions = {},
): Promise<A11yAuditReport> {
  const viewports = options.viewports ?? DEFAULT_A11Y_VIEWPORTS;
  const originalViewport = page.viewportSize();
  const issues: A11yIssue[] = [];
  const viewportsChecked: string[] = [];

  try {
    for (const vp of viewports) {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      await settleAnimations(page);
      viewportsChecked.push(`${vp.name} (${vp.width}x${vp.height})`);

      const tag = (entries: A11yIssue[]) =>
        entries.map((entry) => ({ ...entry, viewport: vp.name }));

      issues.push(...tag(await checkColorContrast(page, options.contrast)));

      if (
        (options.checkLandmarks ?? true) ||
        (options.checkHeadings ?? true) ||
        (options.checkAccessibleNames ?? true)
      ) {
        issues.push(
          ...tag(
            await checkLandmarksAndHeadings(page, {
              checkLandmarks: options.checkLandmarks ?? true,
              checkHeadings: options.checkHeadings ?? true,
              checkAccessibleNames: options.checkAccessibleNames ?? true,
            }),
          ),
        );
      }

      // Check reduced motion before Tab focus traversal so transition-colors
      // animations started by keyboard focus do not trip reduced-motion assertions.
      if (options.checkReducedMotion ?? true) {
        issues.push(...tag(await checkReducedMotion(page)));
      }

      if (options.checkFocusRings ?? true) {
        issues.push(...tag(await checkKeyboardFocusRings(page, options.focusRings)));
      }

      if (options.checkOverflow ?? true) {
        issues.push(...tag(await checkHorizontalOverflow(page)));
      }

      if (options.checkTapTargets ?? true) {
        issues.push(...tag(await checkTapTargets(page, options.tapTargets)));
      }
    }
  } finally {
    if (originalViewport) {
      await page.setViewportSize(originalViewport);
    }
  }

  if (options.assert ?? true) {
    const formatted = issues
      .map(
        (issue) =>
          `[${issue.viewport ?? "viewport"}:${issue.rule}] ${issue.message}${issue.selector ? ` (${issue.selector})` : ""}`,
      )
      .join("\n");
    expect(issues, `WCAG 2.2 AA audit failed:\n${formatted}`).toEqual([]);
  }

  return { issues, viewportsChecked };
}
