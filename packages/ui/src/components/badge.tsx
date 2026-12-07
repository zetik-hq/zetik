import { cva, type VariantProps } from "class-variance-authority";
import type { HTMLAttributes } from "react";
import { cn } from "../lib/cn.js";

const badgeVariants = cva(
  "font-mono inline-flex items-center gap-1.5 rounded-[var(--radius-control)] border px-2 py-0.5 text-xs font-semibold tracking-tight",
  {
    variants: {
      variant: {
        neutral:
          "border-[var(--border-subtle)] bg-[var(--surface-2)] text-[var(--text-secondary)]",
        optical:
          "border-[#10b981]/40 bg-[#10b981]/12 text-[#047857] dark:text-[#34d399]",
        amber:
          "border-[#f59e0b]/40 bg-[#f59e0b]/12 text-[#b45309] dark:text-[#fbbf24]",
        safety:
          "border-[#ef4444]/40 bg-[#ef4444]/12 text-[#b91c1c] dark:text-[#f87171]",
        thermal:
          "border-[#f97316]/40 bg-[#f97316]/12 text-[#c2410c] dark:text-[#fb923c]",
      },
    },
    defaultVariants: {
      variant: "neutral",
    },
  },
);

export interface BadgeProps
  extends HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

/** Semantic status badge supporting Optical Green (Grade A), Industrial Amber, and Safety Red. */
export function Badge({ className, variant, ...props }: BadgeProps) {
  return <span className={cn(badgeVariants({ variant }), className)} {...props} />;
}
