import type { ReactNode } from "react";
import {
  AlertTriangle,
  BookOpen,
  CheckCircle2,
  Redo2,
  ShieldAlert,
  Undo2,
} from "lucide-react";
import {
  Badge,
  Button,
  LanguageSwitcher,
  ThemeToggle,
  ZetikLogo,
  buildLocalizedDocsUrl,
  useI18n,
} from "@zetik/ui";
import type { LabelAuditReport, SupportedDpi } from "@zetik/wasm-client";
import { STUDIO_DICTIONARY } from "../i18n/studio-dictionary.js";
import { useStudioStore } from "../store/StudioStoreProvider.js";

const DPI_OPTIONS: readonly SupportedDpi[] = [203, 300, 600];

export type ComplianceSeverity = "ok" | "warning" | "error" | "pending";

/** Derives the top-bar normative severity from a LabelAuditReport. */
export function resolveComplianceSeverity(audit: LabelAuditReport | null): ComplianceSeverity {
  if (!audit) {
    return "pending";
  }
  const hasIrError = audit.ir_validation.diagnostics.some((d) => d.severity === "error");
  const hasGs1Error = audit.barcodes.some(
    (b) =>
      !b.quiet_zone_valid ||
      (b.gs1_report?.syntax_errors.length ?? 0) > 0 ||
      b.gs1_report?.profile_result?.compliant === false,
  );
  if (!audit.is_valid || audit.iso_grade === "F" || Boolean(audit.render_error) || hasIrError || hasGs1Error) {
    return "error";
  }

  const hasIrWarning = audit.ir_validation.diagnostics.some((d) => d.severity === "warning");
  const hasRenderWarning = audit.render_diagnostics.length > 0;
  const hasBarcodeWarning = audit.barcodes.some(
    (b) => b.promoted_to_ceil || (b.gs1_report?.warnings.length ?? 0) > 0,
  );
  if (audit.iso_grade !== "A" || hasIrWarning || hasRenderWarning || hasBarcodeWarning) {
    return "warning";
  }

  return "ok";
}

export interface StudioTopBarProps {
  /** Optional slot for custom top-bar actions passed by embedding hosts. */
  extraActions?: ReactNode;
  /** Optional documentation site origin from `VITE_DOCS_URL` (hidden when unset). */
  docsUrl?: string;
  /** When true (Four-Eyes governance view), Undo/Redo buttons are disabled. */
  isGovernance?: boolean;
  /** Optional handler when clicking the GS1 grade badge (switches to Design and opens GS1 Audit tab). */
  onOpenAudit?: () => void;
}

/** Sticky industrial Studio top bar with ZetikLogo, DPI switcher, GS1 Grade badge, Undo/Redo, Theme & i18n. */
export function StudioTopBar({
  extraActions,
  docsUrl,
  isGovernance = false,
  onOpenAudit,
}: StudioTopBarProps) {
  const { locale, t } = useI18n(STUDIO_DICTIONARY);
  const docsHref = buildLocalizedDocsUrl(docsUrl, locale);
  const dpi = useStudioStore((s) => s.dpi);
  const setDpi = useStudioStore((s) => s.setDpi);
  const auditReport = useStudioStore((s) => s.auditReport);
  const rightPanelTab = useStudioStore((s) => s.rightPanelTab);
  const setRightPanelTab = useStudioStore((s) => s.setRightPanelTab);
  const canUndo = useStudioStore((s) => s.past.length > 0);
  const canRedo = useStudioStore((s) => s.future.length > 0);
  const undo = useStudioStore((s) => s.undo);
  const redo = useStudioStore((s) => s.redo);

  const severity = resolveComplianceSeverity(auditReport);
  const badgeVariant =
    severity === "ok"
      ? "optical"
      : severity === "error"
        ? "safety"
        : severity === "warning"
          ? "amber"
          : "neutral";

  return (
    <header className="sticky top-0 z-20 flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-4 py-2">
      <div className="flex items-center gap-2.5">
        <h1 className="flex items-center text-sm font-semibold tracking-tight">
          <ZetikLogo size="sm" decorative />
          <span className="sr-only">{t("appTitle")}</span>
        </h1>
        <Badge
          data-testid="studio-app-badge"
          variant="neutral"
          className="text-[10px] uppercase tracking-[0.1em]"
        >
          {t("studioBadge")}
        </Badge>
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <div className="inline-flex items-center gap-0.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-0.5">
          <Button
            type="button"
            size="sm"
            variant="ghost"
            aria-label={t("undo")}
            title={t("undo")}
            disabled={isGovernance || !canUndo}
            onClick={undo}
            className="zetik-transition-fast zetik-press h-7 w-7 p-0"
          >
            <Undo2 className="h-3.5 w-3.5" strokeWidth={1.75} />
          </Button>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            aria-label={t("redo")}
            title={t("redo")}
            disabled={isGovernance || !canRedo}
            onClick={redo}
            className="zetik-transition-fast zetik-press h-7 w-7 p-0"
          >
            <Redo2 className="h-3.5 w-3.5" strokeWidth={1.75} />
          </Button>
        </div>

        <div
          className="inline-flex items-center gap-0.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-0.5"
          role="group"
          aria-label={t("dpiGroupLabel")}
        >
          {DPI_OPTIONS.map((option) => (
            <Button
              key={option}
              type="button"
              size="sm"
              variant={dpi === option ? "primary" : "ghost"}
              aria-pressed={dpi === option}
              onClick={() => setDpi(option)}
              className="zetik-transition-fast zetik-press h-7 px-2.5"
            >
              <span className="font-mono">{option} DPI</span>
            </Button>
          ))}
        </div>

        <button
          type="button"
          data-testid="studio-grade-badge"
          data-severity={severity}
          aria-pressed={!isGovernance && rightPanelTab === "audit"}
          onClick={() => {
            if (onOpenAudit) {
              onOpenAudit();
            } else {
              setRightPanelTab("audit");
            }
          }}
          className="zetik-transition-fast inline-flex h-7 cursor-pointer items-center rounded-[var(--radius-control)] focus-visible:outline-2"
        >
          <Badge variant={badgeVariant} className="h-7">
            {severity === "ok" && <CheckCircle2 className="h-3.5 w-3.5" strokeWidth={1.75} />}
            {severity === "warning" && (
              <AlertTriangle className="h-3.5 w-3.5" strokeWidth={1.75} />
            )}
            {severity === "error" && <ShieldAlert className="h-3.5 w-3.5" strokeWidth={1.75} />}
            {auditReport
              ? t("gradeBadgeLabel", { grade: auditReport.iso_grade })
              : t("gradePending")}
          </Badge>
        </button>

        {extraActions}

        {docsHref && (
          <a
            href={docsHref}
            target="_blank"
            rel="noopener noreferrer"
            data-testid="studio-docs-link"
            className="zetik-transition-fast inline-flex h-7 items-center gap-1 rounded-[var(--radius-inner)] px-2 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--surface-2)] hover:text-[var(--text-primary)]"
          >
            <BookOpen className="h-3.5 w-3.5" strokeWidth={1.75} />
            <span>{t("docsLink")}</span>
          </a>
        )}

        <LanguageSwitcher />
        <ThemeToggle />
      </div>
    </header>
  );
}
