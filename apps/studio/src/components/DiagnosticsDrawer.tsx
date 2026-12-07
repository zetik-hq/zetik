import { AlertTriangle, CheckCircle2, ShieldAlert, X } from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../i18n/studio-dictionary.js";
import { useStudioStore } from "../store/StudioStoreProvider.js";

/** Clickable normative diagnostics drawer listing IR, GS1, Dot-Snapping, and Quiet Zone findings. */
export function DiagnosticsDrawer() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const open = useStudioStore((s) => s.diagnosticsOpen);
  const setOpen = useStudioStore((s) => s.setDiagnosticsOpen);
  const audit = useStudioStore((s) => s.auditReport);

  if (!open || !audit) {
    return null;
  }

  const irDiagnostics = audit.ir_validation.diagnostics;
  const gs1Findings = audit.barcodes.flatMap((barcode) => {
    const items: Array<{ key: string; severity: "error" | "warning"; layerId: string; message: string }> =
      [];
    for (const [idx, err] of (barcode.gs1_report?.syntax_errors ?? []).entries()) {
      items.push({
        key: `${barcode.layer_id}-err-${idx}`,
        severity: "error",
        layerId: barcode.layer_id,
        message: err.message,
      });
    }
    for (const [idx, warn] of (barcode.gs1_report?.warnings ?? []).entries()) {
      items.push({
        key: `${barcode.layer_id}-warn-${idx}`,
        severity: "warning",
        layerId: barcode.layer_id,
        message: warn.message,
      });
    }
    for (const [idx, violation] of (barcode.gs1_report?.profile_result?.violations ?? []).entries()) {
      items.push({
        key: `${barcode.layer_id}-prof-${idx}`,
        severity: "error",
        layerId: barcode.layer_id,
        message: violation,
      });
    }
    return items;
  });

  const hasAnyIssue =
    irDiagnostics.length > 0 ||
    gs1Findings.length > 0 ||
    audit.render_diagnostics.length > 0 ||
    Boolean(audit.render_error) ||
    audit.barcodes.some((b) => !b.quiet_zone_valid || b.promoted_to_ceil);

  return (
    <aside
      data-testid="studio-diagnostics-drawer"
      role="region"
      aria-label={t("diagnosticsTitle")}
      className="antigravity-surface-2 fixed right-4 top-16 z-30 flex max-h-[calc(100vh-5rem)] w-[420px] max-w-[calc(100vw-2rem)] flex-col overflow-hidden"
    >
      <div className="flex items-center justify-between border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-4 py-3">
        <div className="flex items-center gap-2">
          <h2 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-primary)]">
            {t("diagnosticsTitle")}
          </h2>
          <Badge variant={audit.iso_grade === "A" ? "optical" : audit.iso_grade === "F" ? "safety" : "amber"}>
            {audit.dpi} DPI · Grade {audit.iso_grade}
          </Badge>
        </div>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          aria-label={t("diagnosticsClose")}
          onClick={() => setOpen(false)}
          className="h-7 w-7 p-0"
        >
          <X className="h-4 w-4" strokeWidth={1.75} />
        </Button>
      </div>

      <div className="flex flex-col gap-4 overflow-y-auto p-4 text-xs">
        {!hasAnyIssue && (
          <div className="flex items-center gap-2 rounded-[var(--radius-inner)] border border-[#10b981]/40 bg-[#10b981]/10 px-3 py-2 text-[#047857] dark:text-[#34d399]">
            <CheckCircle2 className="h-4 w-4 shrink-0" strokeWidth={1.75} />
            <span>{t("diagnosticsAllClear")}</span>
          </div>
        )}

        {audit.render_error && (
          <div className="flex items-start gap-2 rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-3 py-2 text-[var(--color-safety-red)]">
            <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" strokeWidth={1.75} />
            <span className="font-mono">{audit.render_error}</span>
          </div>
        )}

        <section className="flex flex-col gap-1.5">
          <h3 className="font-semibold text-[var(--text-secondary)]">
            {t("diagnosticsSectionIr")}
          </h3>
          {irDiagnostics.length === 0 ? (
            <p className="text-[var(--text-muted)]">{t("diagnosticsEmptySection")}</p>
          ) : (
            <ul className="flex flex-col gap-1.5">
              {irDiagnostics.map((item, idx) => (
                <li
                  key={`${item.code}-${idx}`}
                  className="flex items-start gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2"
                >
                  {item.severity === "error" ? (
                    <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-safety-red)]" />
                  ) : (
                    <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-industrial-amber)]" />
                  )}
                  <div className="flex flex-col gap-0.5">
                    <span className="font-mono text-[11px] font-semibold text-[var(--text-primary)]">
                      {item.layer_id ? `${item.layer_id} · ` : ""}
                      {item.code}
                    </span>
                    <span className="text-[var(--text-secondary)]">{item.message}</span>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="flex flex-col gap-1.5">
          <h3 className="font-semibold text-[var(--text-secondary)]">
            {t("diagnosticsSectionGs1")}
          </h3>
          {gs1Findings.length === 0 ? (
            <p className="text-[var(--text-muted)]">{t("diagnosticsEmptySection")}</p>
          ) : (
            <ul className="flex flex-col gap-1.5">
              {gs1Findings.map((item) => (
                <li
                  key={item.key}
                  className="flex items-start gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2"
                >
                  {item.severity === "error" ? (
                    <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-safety-red)]" />
                  ) : (
                    <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-industrial-amber)]" />
                  )}
                  <div className="flex flex-col gap-0.5">
                    <span className="font-mono text-[11px] font-semibold">{item.layerId}</span>
                    <span className="text-[var(--text-secondary)]">{item.message}</span>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="flex flex-col gap-1.5">
          <h3 className="font-semibold text-[var(--text-secondary)]">
            {t("diagnosticsSectionDotSnapping")}
          </h3>
          {audit.render_diagnostics.length === 0 && audit.barcodes.length === 0 ? (
            <p className="text-[var(--text-muted)]">{t("diagnosticsEmptySection")}</p>
          ) : (
            <ul className="flex flex-col gap-1.5">
              {audit.render_diagnostics.map((item, idx) => (
                <li
                  key={`${item.layer_id}-${item.code}-${idx}`}
                  className="flex items-start gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2"
                >
                  <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-industrial-amber)]" />
                  <div className="flex flex-col gap-0.5">
                    <span className="font-mono text-[11px] font-semibold">
                      {item.layer_id} · {item.code}
                    </span>
                    <span className="text-[var(--text-secondary)]">{item.message}</span>
                  </div>
                </li>
              ))}
              {audit.barcodes.map((barcode) => (
                <li
                  key={`dot-${barcode.layer_id}`}
                  className="flex items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2 font-mono text-[11px]"
                >
                  <span>
                    {barcode.layer_id}:{" "}
                    {t("barcodeModuleSummary", {
                      symbology: barcode.symbology,
                      dots: barcode.module_dots,
                      actualUm: Math.round(barcode.actual_module_nm / 1_000),
                      jitterUm: Math.round(barcode.jitter_nm / 1_000),
                    })}
                  </span>
                  <Badge variant={barcode.promoted_to_ceil ? "amber" : "optical"}>
                    {barcode.iso_grade}
                  </Badge>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="flex flex-col gap-1.5">
          <h3 className="font-semibold text-[var(--text-secondary)]">
            {t("diagnosticsSectionQuietZones")}
          </h3>
          {audit.barcodes.length === 0 ? (
            <p className="text-[var(--text-muted)]">{t("diagnosticsEmptySection")}</p>
          ) : (
            <ul className="flex flex-col gap-1.5">
              {audit.barcodes.map((barcode) => (
                <li
                  key={`qz-${barcode.layer_id}`}
                  className="flex items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2"
                >
                  <span className="font-mono text-[11px] font-semibold">{barcode.layer_id}</span>
                  <Badge variant={barcode.quiet_zone_valid ? "optical" : "safety"}>
                    {barcode.quiet_zone_valid ? t("quietZoneValid") : t("quietZoneInvalid")}
                  </Badge>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
    </aside>
  );
}
