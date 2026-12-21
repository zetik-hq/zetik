import { Check, Copy } from "lucide-react";

/** Writes text to the browser clipboard, returning `false` when unavailable or rejected. */
export async function copyTextToClipboard(text: string): Promise<boolean> {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      return false;
    }
  }
  return false;
}

export interface CopyButtonProps {
  testId: string;
  copied: boolean;
  label: string;
  copiedLabel: string;
  onCopy: () => void;
  size?: "sm" | "md";
  touchTarget?: "responsive" | "always";
  surface?: "0" | "1";
  className?: string;
}

/** Accessible copy button with mechanical `.zetik-icon-swap` confirmation state. */
export function CopyButton({
  testId,
  copied,
  label,
  copiedLabel,
  onCopy,
  size = "sm",
  touchTarget = "responsive",
  surface = "0",
  className = "",
}: CopyButtonProps) {
  const minHeightClass =
    touchTarget === "always"
      ? "min-h-[44px]"
      : size === "md"
        ? "min-h-[44px] sm:min-h-[34px]"
        : "min-h-[44px] sm:min-h-[28px]";
  const sizeClass =
    size === "md"
      ? `${minHeightClass} rounded-[var(--radius-inner)] px-3.5 py-1.5 text-xs font-semibold`
      : `${minHeightClass} w-fit rounded-[var(--radius-control)] px-2.5 py-1 text-[11px] font-medium`;
  const surfaceClass = surface === "1" ? "bg-[var(--surface-1)]" : "bg-[var(--surface-0)]";
  const iconClass = size === "md" ? "h-3.5 w-3.5" : "h-3 w-3";

  return (
    <button
      type="button"
      data-testid={testId}
      onClick={onCopy}
      className={`zetik-transition-fast zetik-press inline-flex cursor-pointer items-center justify-center gap-1.5 border border-[var(--border-strong)] text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)] ${sizeClass} ${surfaceClass} ${className}`}
    >
      {copied ? (
        <>
          <span key="copied" className="zetik-icon-swap inline-flex shrink-0">
            <Check
              aria-hidden="true"
              className={`${iconClass} text-[var(--color-optical-text)]`}
              strokeWidth={2}
            />
          </span>
          <span>{copiedLabel}</span>
        </>
      ) : (
        <>
          <span key="idle" className="inline-flex shrink-0">
            <Copy aria-hidden="true" className={iconClass} strokeWidth={1.75} />
          </span>
          <span>{label}</span>
        </>
      )}
    </button>
  );
}
