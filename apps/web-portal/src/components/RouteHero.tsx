import type { ReactNode } from "react";

export interface RouteHeroProps {
  id?: string;
  testId: string;
  eyebrow: string;
  title: string;
  subtitle: string;
  /** Optional metadata strip (e.g. release date, manifest version, scenario badge). */
  meta?: ReactNode;
  /** Optional action/filter controls rendered inside the hero band (e.g. presets, chips). */
  children?: ReactNode;
}

/**
 * Shared editorial metrology header band for secondary web-portal routes.
 * Applies drafting grid and micrometer ruler framing strictly to the header,
 * never behind dense comparison tables, forms, or calculators.
 */
export function RouteHero({
  id,
  testId,
  eyebrow,
  title,
  subtitle,
  meta,
  children,
}: RouteHeroProps) {
  return (
    <section
      id={id}
      data-testid={testId}
      className="zetik-hero-grid relative overflow-hidden rounded-[14px] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-5 py-8 sm:px-8 sm:py-10"
    >
      <div
        aria-hidden="true"
        className="zetik-hero-rulers pointer-events-none absolute inset-x-1 inset-y-3 hidden sm:block"
      />

      <div className="relative mx-auto flex max-w-3xl flex-col items-center gap-3.5 text-center">
        <span className="inline-flex items-center gap-2 rounded-full border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-1 font-mono text-[11px] font-semibold uppercase tracking-wider text-[var(--text-secondary)]">
          <span
            aria-hidden="true"
            className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--color-optical-green)]"
          />
          {eyebrow}
        </span>

        <h1 className="text-balance text-2xl font-bold leading-[1.12] tracking-tight text-[var(--text-primary)] sm:text-4xl">
          {title}
        </h1>

        <p className="max-w-2xl text-xs leading-relaxed text-[var(--text-secondary)] sm:text-sm">
          {subtitle}
        </p>

        {meta && <div className="flex flex-wrap items-center justify-center gap-2">{meta}</div>}

        {children && (
          <div className="mt-1 flex w-full flex-wrap items-center justify-center gap-2">
            {children}
          </div>
        )}
      </div>
    </section>
  );
}
