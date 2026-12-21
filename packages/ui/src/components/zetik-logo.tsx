import type { HTMLAttributes } from "react";
import { cn } from "../lib/cn.js";

export type ZetikLogoVariant = "full" | "mark" | "boxed";
export type ZetikLogoSize = "sm" | "md" | "lg";

const MARK_SIZE_CLASSES: Record<ZetikLogoSize, string> = {
  sm: "h-5 w-5",
  md: "h-6 w-6",
  lg: "h-8 w-8",
};

const BOX_SIZE_CLASSES: Record<ZetikLogoSize, string> = {
  sm: "h-8 w-8 rounded-[var(--radius-control)]",
  md: "h-10 w-10 rounded-[var(--radius-inner)]",
  lg: "h-14 w-14 rounded-[var(--radius-outer)]",
};

const WORDMARK_SIZE_CLASSES: Record<ZetikLogoSize, string> = {
  sm: "text-sm",
  md: "text-base",
  lg: "text-xl",
};

export const ZETIK_LOGO_PATHS = {
  viewBox: "0 0 32 32",
  topBar: "M4 5H28L23 10.5H4V5Z",
  diagonalSlash: "M21 12.25H28L11 19.75H4L21 12.25Z",
  bottomBar: "M9 21.5H28V27H4L9 21.5Z",
} as const;

export interface ZetikLogoProps extends HTMLAttributes<HTMLSpanElement> {
  /** Layout variant: monogram + wordmark ("full"), monogram only ("mark"), or framed square ("boxed"). */
  variant?: ZetikLogoVariant;
  /** Size preset controlling the monogram and wordmark scale. */
  size?: ZetikLogoSize;
  /** Accessible name applied when the mark renders without a visible wordmark. */
  label?: string;
  /** Hide the entire mark and wordmark from assistive technologies when adjacent text names the link or heading. */
  decorative?: boolean;
  /** Optional class override for the inline SVG element. */
  markClassName?: string;
  /** Optional class override for the visible wordmark text. */
  wordmarkClassName?: string;
}

/**
 * Shared inline geometric Zetik brand mark and wordmark.
 * Uses `currentColor` for top/bottom bars and thermal orange (`#f97316`) for the center slash
 * so it adapts automatically across matte graphite dark and technical-paper light themes.
 */
export function ZetikLogo({
  variant = "full",
  size = "md",
  label = "Zetik",
  decorative = false,
  className,
  markClassName,
  wordmarkClassName,
  ...props
}: ZetikLogoProps) {
  const showWordmark = variant === "full";
  const svgIsDecorative = decorative || showWordmark;

  const mark = (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox={ZETIK_LOGO_PATHS.viewBox}
      fill="none"
      focusable="false"
      className={cn(MARK_SIZE_CLASSES[size], "shrink-0", markClassName)}
      {...(svgIsDecorative
        ? { "aria-hidden": true }
        : { role: "img", "aria-label": label })}
    >
      <path d={ZETIK_LOGO_PATHS.topBar} fill="currentColor" />
      <path d={ZETIK_LOGO_PATHS.diagonalSlash} fill="var(--color-thermal-orange, #f97316)" />
      <path d={ZETIK_LOGO_PATHS.bottomBar} fill="currentColor" />
    </svg>
  );

  if (variant === "boxed") {
    return (
      <span
        className={cn(
          "inline-flex shrink-0 items-center justify-center border border-[var(--border-subtle)] bg-[var(--surface-1)] text-[var(--text-primary)]",
          BOX_SIZE_CLASSES[size],
          className,
        )}
        {...(decorative ? { "aria-hidden": true } : {})}
        {...props}
      >
        {mark}
      </span>
    );
  }

  return (
    <span
      className={cn(
        "inline-flex shrink-0 items-center gap-2 text-[var(--text-primary)]",
        className,
      )}
      {...(decorative ? { "aria-hidden": true } : {})}
      {...props}
    >
      {mark}
      {showWordmark ? (
        <span
          className={cn(
            "font-sans font-bold uppercase tracking-[0.08em] leading-none",
            WORDMARK_SIZE_CLASSES[size],
            wordmarkClassName,
          )}
        >
          ZETIK
        </span>
      ) : null}
    </span>
  );
}
