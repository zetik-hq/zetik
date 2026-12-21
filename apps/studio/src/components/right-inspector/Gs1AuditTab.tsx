import { AlertTriangle, CheckCircle2, Clock, ShieldAlert } from "lucide-react";
import { Badge, useI18n } from "@zetik/ui";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";
import { resolveComplianceSeverity } from "../StudioTopBar.js";

/**
 * Inline live normative diagnostics panel rendered inside the right-panel GS1 Audit tab.
 * Every status uses an explicit icon plus text badge so compliance never depends on color alone.
 */
export function Gs1AuditTab() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const audit = useStudioStore((s) => s.auditReport);
  const engineError = useStudioStore((s) => s.engineError);

  if (!audit) {
    return (
      <div
        data-testid="studio-gs1-audit-panel"
        className="flex flex-1 flex-col gap-3 overflow-y-auto p-3 text-xs"
      >
        {engineError ? (
          <div
            role="alert"
            className="flex items-start gap-2 rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-3 py-2 text-[var(--color-safety-red-text)]"
          >
            <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" strokeWidth={1.75} />
            <span className="font-mono">{engineError}</span>
          </div>
        ) : (
          <div className="flex items-center gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2.5 text-[var(--text-secondary)]">
            <Clock className="h-4 w-4 shrink-0" strokeWidth={1.75} />
            <span>{t("auditStatusPending")}</span>
          </div>
        )}
      </div>
    );
  }

  const severity = resolveComplianceSeverity(audit);
  const statusBadgeVariant =
    severity === "ok" ? "optical" : severity === "error" ? "safety" : "amber";
  const statusText =
    severity === "ok"
      ? t("auditStatusOk")
      : severity === "error"
        ? t("auditStatusError")
        : t("auditStatusWarning");

  const irDiagnostics = audit.ir_validation.diagnostics;
  const gs1Findings = audit.barcodes.flatMap((barcode) => {
    const items: Array<{
      key: string;
      severity: "error" | "warning";
      layerId: string;
      message: string;
    }> = [];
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
    for (const [idx, violation] of (
      barcode.gs1_report?.profile_result?.violations ?? []
    ).entries()) {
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
    Boolean(engineError) ||
    audit.barcodes.some((b) => !b.quiet_zone_valid || b.promoted_to_ceil);

  return (
    <div
      data-testid="studio-gs1-audit-panel"
      role="region"
      aria-label={t("diagnosticsTitle")}
      className="flex flex-1 flex-col gap-3 overflow-y-auto p-3 text-xs"
    >
      {/* Overall normative status header */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2">
        <Badge variant={statusBadgeVariant} data-testid="gs1-audit-status-badge">
          {severity === "ok" && <CheckCircle2 className="h-3.5 w-3.5" strokeWidth={1.75} />}
          {severity === "warning" && <AlertTriangle className="h-3.5 w-3.5" strokeWidth={1.75} />}
          {severity === "error" && <ShieldAlert className="h-3.5 w-3.5" strokeWidth={1.75} />}
          <span>{statusText}</span>
        </Badge>
        <span className="font-mono text-[11px] font-semibold text-[var(--text-secondary)]">
          {audit.dpi} DPI · Grade {audit.iso_grade}
        </span>
      </div>

      {!hasAnyIssue && (
        <div className="flex items-start gap-2 rounded-[var(--radius-inner)] border border-[#10b981]/40 bg-[#10b981]/10 px-3 py-2 text-[var(--color-optical-text)]">
          <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" strokeWidth={1.75} />
          <span>{t("diagnosticsAllClear")}</span>
        </div>
      )}

      {(audit.render_error || engineError) && (
        <div
          role="alert"
          className="flex items-start gap-2 rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-3 py-2 text-[var(--color-safety-red-text)]"
        >
          <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" strokeWidth={1.75} />
          <span className="font-mono">{audit.render_error ?? engineError}</span>
        </div>
      )}

      <section className="flex flex-col gap-1.5">
        <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
          {t("diagnosticsSectionIr")}
        </h3>
        {irDiagnostics.length === 0 ? (
          <p className="flex items-center gap-1.5 text-[var(--text-muted)]">
            <CheckCircle2
              className="h-3.5 w-3.5 shrink-0 text-[var(--color-optical-text)]"
              strokeWidth={1.75}
            />
            <span>{t("diagnosticsEmptySection")}</span>
          </p>
        ) : (
          <ul className="flex flex-col gap-1.5">
            {irDiagnostics.map((item, idx) => (
              <li
                key={`${item.code}-${idx}`}
                className="flex items-start gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2"
              >
                {item.severity === "error" ? (
                  <ShieldAlert
                    className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-safety-red-text)]"
                    strokeWidth={1.75}
                  />
                ) : (
                  <AlertTriangle
                    className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-amber-text)]"
                    strokeWidth={1.75}
                  />
                )}
                <div className="flex min-w-0 flex-col gap-0.5">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Badge variant={item.severity === "error" ? "safety" : "amber"} className="px-1.5 py-0 text-[10px]">
                      {item.severity === "error" ? t("auditStatusError") : t("auditStatusWarning")}
                    </Badge>
                    <span className="font-mono text-[11px] font-semibold text-[var(--text-primary)]">
                      {item.layer_id ? `${item.layer_id} · ` : ""}
                      {item.code}
                    </span>
                  </div>
                  <span className="text-[var(--text-secondary)]">{item.message}</span>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="flex flex-col gap-1.5">
        <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
          {t("diagnosticsSectionGs1")}
        </h3>
        {gs1Findings.length === 0 ? (
          <p className="flex items-center gap-1.5 text-[var(--text-muted)]">
            <CheckCircle2
              className="h-3.5 w-3.5 shrink-0 text-[var(--color-optical-text)]"
              strokeWidth={1.75}
            />
            <span>{t("diagnosticsEmptySection")}</span>
          </p>
        ) : (
          <ul className="flex flex-col gap-1.5">
            {gs1Findings.map((item) => (
              <li
                key={item.key}
                className="flex items-start gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2"
              >
                {item.severity === "error" ? (
                  <ShieldAlert
                    className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-safety-red-text)]"
                    strokeWidth={1.75}
                  />
                ) : (
                  <AlertTriangle
                    className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-amber-text)]"
                    strokeWidth={1.75}
                  />
                )}
                <div className="flex min-w-0 flex-col gap-0.5">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Badge variant={item.severity === "error" ? "safety" : "amber"} className="px-1.5 py-0 text-[10px]">
                      {item.severity === "error" ? t("auditStatusError") : t("auditStatusWarning")}
                    </Badge>
                    <span className="font-mono text-[11px] font-semibold text-[var(--text-primary)]">
                      {item.layerId}
                    </span>
                  </div>
                  <span className="text-[var(--text-secondary)]">{item.message}</span>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="flex flex-col gap-1.5">
        <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
          {t("diagnosticsSectionDotSnapping")}
        </h3>
        {audit.render_diagnostics.length === 0 && audit.barcodes.length === 0 ? (
          <p className="text-[var(--text-muted)]">{t("diagnosticsEmptySection")}</p>
        ) : (
          <ul className="flex flex-col gap-1.5">
            {audit.render_diagnostics.map((item, idx) => (
              <li
                key={`${item.layer_id}-${item.code}-${idx}`}
                className="flex items-start gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2"
              >
                <AlertTriangle
                  className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-amber-text)]"
                  strokeWidth={1.75}
                />
                <div className="flex min-w-0 flex-col gap-0.5">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Badge variant="amber" className="px-1.5 py-0 text-[10px]">
                      {t("auditStatusWarning")}
                    </Badge>
                    <span className="font-mono text-[11px] font-semibold text-[var(--text-primary)]">
                      {item.layer_id} · {item.code}
                    </span>
                  </div>
                  <span className="text-[var(--text-secondary)]">{item.message}</span>
                </div>
              </li>
            ))}
            {audit.barcodes.map((barcode) => (
              <li
                key={`dot-${barcode.layer_id}`}
                className="flex items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2 font-mono text-[11px]"
              >
                <span className="min-w-0 text-[var(--text-primary)]">
                  {barcode.layer_id}:{" "}
                  {t("barcodeModuleSummary", {
                    symbology: barcode.symbology,
                    dots: barcode.module_dots,
                    actualUm: Math.round(barcode.actual_module_nm / 1_000),
                    jitterUm: Math.round(barcode.jitter_nm / 1_000),
                  })}
                </span>
                <Badge
                  variant={barcode.promoted_to_ceil ? "amber" : "optical"}
                  className="shrink-0"
                >
                  {barcode.promoted_to_ceil ? (
                    <AlertTriangle className="h-3 w-3" strokeWidth={1.75} />
                  ) : (
                    <CheckCircle2 className="h-3 w-3" strokeWidth={1.75} />
                  )}
                  <span>{barcode.iso_grade}</span>
                </Badge>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="flex flex-col gap-1.5">
        <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
          {t("diagnosticsSectionQuietZones")}
        </h3>
        {audit.barcodes.length === 0 ? (
          <p className="text-[var(--text-muted)]">{t("diagnosticsEmptySection")}</p>
        ) : (
          <ul className="flex flex-col gap-1.5">
            {audit.barcodes.map((barcode) => (
              <li
                key={`qz-${barcode.layer_id}`}
                className="flex items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2"
              >
                <span className="font-mono text-[11px] font-semibold text-[var(--text-primary)]">
                  {barcode.layer_id}
                </span>
                <Badge
                  variant={barcode.quiet_zone_valid ? "optical" : "safety"}
                  className="shrink-0"
                >
                  {barcode.quiet_zone_valid ? (
                    <CheckCircle2 className="h-3 w-3" strokeWidth={1.75} />
                  ) : (
                    <ShieldAlert className="h-3 w-3" strokeWidth={1.75} />
                  )}
                  <span>
                    {barcode.quiet_zone_valid ? t("quietZoneValid") : t("quietZoneInvalid")}
                  </span>
                </Badge>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
