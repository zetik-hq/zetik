import type { HTMLAttributes } from "react";
import { cn } from "../lib/cn.js";

export interface SurfaceCardProps extends HTMLAttributes<HTMLDivElement> {
  /** 3-level chamfered elevation hierarchy (0 = base recessed, 1 = elevated panel, 2 = raised control group). */
  elevation?: 0 | 1 | 2;
}

/** Antigravity elevated surface container with concentric chamfered radii. */
export function SurfaceCard({
  elevation = 1,
  className,
  ...props
}: SurfaceCardProps) {
  const elevationClass =
    elevation === 0
      ? "antigravity-surface-0"
      : elevation === 2
        ? "antigravity-surface-2"
        : "antigravity-surface-1";

  return <div className={cn(elevationClass, "p-4", className)} {...props} />;
}
