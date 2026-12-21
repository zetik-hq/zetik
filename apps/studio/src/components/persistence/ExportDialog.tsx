import { useEffect, useState } from "react";
import { Download, Printer, X } from "lucide-react";
import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Switch,
  useI18n,
} from "@zetik/ui";
import type { CompileTarget, SupportedDpi, WasmClient } from "@zetik/wasm-client";
import { PERSISTENCE_DICTIONARY } from "../../i18n/persistence-dictionary.js";
import {
  PRINTER_TARGET_SPECS,
  compileAndDownload,
  createDefaultExportForm,
  triggerBrowserDownload,
  type BinaryDownloader,
  type ExportFormValues,
} from "../../lib/exporters.js";
import { rfidTargetWarnings, type RfidTargetWarning } from "../../lib/rfid-target-warnings.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";
import { isRfidEpcBlocking } from "../../store/studio-store.js";

const DPI_OPTIONS: readonly SupportedDpi[] = [203, 300, 600];

const RFID_WARNING_KEYS = {
  pdf_ignored: "exportRfidPdfIgnored",
  verify_unsupported: "exportRfidVerifyUnsupported",
  lock_unsupported: "exportRfidLockUnsupported",
} as const satisfies Record<RfidTargetWarning, string>;

export interface ExportDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  client: WasmClient;
  binaryDownloader?: BinaryDownloader;
}

/** Modal dialog for compiling and downloading ZPL II, TSPL2, SBPL, DPL, and PDF/A-2b outputs. */
export function ExportDialog({
  open,
  onOpenChange,
  client,
  binaryDownloader = triggerBrowserDownload,
}: ExportDialogProps) {
  const { t } = useI18n(PERSISTENCE_DICTIONARY);
  const document = useStudioStore((s) => s.document);
  const sampleData = useStudioStore((s) => s.sampleData);
  const documentName = useStudioStore((s) => s.documentName);
  const studioDpi = useStudioStore((s) => s.dpi);
  const exportTarget = useStudioStore((s) => s.exportTarget);
  const setExportTarget = useStudioStore((s) => s.setExportTarget);
  const rfidBlocking = useStudioStore(isRfidEpcBlocking);

  const [form, setForm] = useState<ExportFormValues>(() => ({
    ...createDefaultExportForm(studioDpi),
    target: exportTarget,
  }));
  const [isCompiling, setIsCompiling] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  useEffect(() => {
    if (open) {
      setForm((prev) => ({ ...prev, dpi: studioDpi, target: exportTarget }));
      setStatusMessage(null);
      setErrorMessage(null);
    }
  }, [open, studioDpi, exportTarget]);

  const handleCompile = async () => {
    setIsCompiling(true);
    setStatusMessage(null);
    setErrorMessage(null);
    try {
      const result = await compileAndDownload(
        client,
        document,
        sampleData,
        documentName,
        form,
        binaryDownloader,
      );
      setStatusMessage(
        t("exportSuccess", { filename: result.filename, bytes: result.byteLength }),
      );
    } catch (err) {
      setErrorMessage(err instanceof Error ? err.message : "Compilation failed.");
    } finally {
      setIsCompiling(false);
    }
  };

  const isPdf = form.target === "pdf_a2b";
  const rfidWarnings = rfidTargetWarnings(document.rfid, form.target);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        data-testid="studio-export-dialog"
        className="max-h-[90vh] max-w-xl overflow-y-auto"
      >
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)]">
              <Printer className="h-4 w-4" strokeWidth={1.75} />
            </div>
            <div>
              <DialogTitle className="text-base font-semibold text-[var(--text-primary)]">
                {t("exportTitle")}
              </DialogTitle>
              <DialogDescription className="text-xs text-[var(--text-muted)]">
                {t("exportDescription")}
              </DialogDescription>
            </div>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            aria-label={t("exportClose")}
            onClick={() => onOpenChange(false)}
          >
            <X className="h-4 w-4" strokeWidth={1.75} />
          </Button>
        </div>

        <div className="mt-4 space-y-4 text-xs">
          <div className="grid grid-cols-2 gap-3">
            <label className="flex flex-col gap-1">
              <span className="font-medium text-[var(--text-secondary)]">
                {t("exportTargetLabel")}
              </span>
              <select
                data-testid="export-target-select"
                value={form.target}
                onChange={(e) => {
                  const nextTarget = e.target.value as CompileTarget;
                  setExportTarget(nextTarget);
                  setForm((prev) => ({
                    ...prev,
                    target: nextTarget,
                  }));
                }}
                className="h-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 text-xs text-[var(--text-primary)]"
              >
                {PRINTER_TARGET_SPECS.map((spec) => (
                  <option key={spec.target} value={spec.target}>
                    {spec.label} ({spec.extension})
                  </option>
                ))}
              </select>
            </label>

            <label className="flex flex-col gap-1">
              <span className="font-medium text-[var(--text-secondary)]">
                {t("exportDpiLabel")}
              </span>
              <select
                data-testid="export-dpi-select"
                value={form.dpi}
                onChange={(e) =>
                  setForm((prev) => ({
                    ...prev,
                    dpi: Number(e.target.value) as SupportedDpi,
                  }))
                }
                className="h-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs text-[var(--text-primary)]"
              >
                {DPI_OPTIONS.map((option) => (
                  <option key={option} value={option}>
                    {option} DPI
                  </option>
                ))}
              </select>
            </label>
          </div>

          <div className="grid grid-cols-3 gap-3">
            <label className="flex flex-col gap-1">
              <span className="font-medium text-[var(--text-secondary)]">
                {t("exportCopiesLabel")}
              </span>
              <input
                type="number"
                min={1}
                step={1}
                data-testid="export-copies-input"
                value={form.copies}
                onChange={(e) =>
                  setForm((prev) => ({ ...prev, copies: Number(e.target.value) }))
                }
                className="h-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>

            <label className="flex flex-col gap-1">
              <span className="font-medium text-[var(--text-secondary)]">
                {t("exportSpeedLabel")}
              </span>
              <input
                type="number"
                min={1}
                max={14}
                step={1}
                data-testid="export-speed-input"
                value={form.speed}
                onChange={(e) =>
                  setForm((prev) => ({ ...prev, speed: Number(e.target.value) }))
                }
                className="h-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>

            <label className="flex flex-col gap-1">
              <span className="font-medium text-[var(--text-secondary)]">
                {t("exportDarknessLabel")}
              </span>
              <input
                type="number"
                min={-30}
                max={30}
                step={1}
                data-testid="export-darkness-input"
                value={form.darkness}
                onChange={(e) =>
                  setForm((prev) => ({ ...prev, darkness: Number(e.target.value) }))
                }
                className="h-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>
          </div>

          <div className="grid grid-cols-2 gap-3">
            <label className="flex flex-col gap-1">
              <span className="font-medium text-[var(--text-secondary)]">
                {t("exportOffsetXLabel")}
              </span>
              <input
                type="number"
                step={0.5}
                data-testid="export-offset-x-input"
                value={form.offsetXMm}
                onChange={(e) =>
                  setForm((prev) => ({ ...prev, offsetXMm: Number(e.target.value) }))
                }
                className="h-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>

            <label className="flex flex-col gap-1">
              <span className="font-medium text-[var(--text-secondary)]">
                {t("exportOffsetYLabel")}
              </span>
              <input
                type="number"
                step={0.5}
                data-testid="export-offset-y-input"
                value={form.offsetYMm}
                onChange={(e) =>
                  setForm((prev) => ({ ...prev, offsetYMm: Number(e.target.value) }))
                }
                className="h-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs text-[var(--text-primary)]"
              />
            </label>
          </div>

          <div className="flex items-center justify-between rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2">
            <span className="font-medium text-[var(--text-primary)]">
              {t("exportForceRasterLabel")}
            </span>
            <Switch
              data-testid="export-force-raster-switch"
              checked={form.forceFullRaster}
              onCheckedChange={(checked) =>
                setForm((prev) => ({ ...prev, forceFullRaster: checked }))
              }
            />
          </div>

          {isPdf && (
            <div className="space-y-3 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-3">
              <div className="font-medium text-[var(--text-primary)]">
                {t("exportPdfLayoutLabel")}
              </div>
              <div className="flex items-center gap-4">
                <label className="flex cursor-pointer items-center gap-1.5">
                  <input
                    type="radio"
                    name="pdfLayoutMode"
                    data-testid="export-pdf-single-radio"
                    checked={form.pdfLayoutMode === "single"}
                    onChange={() =>
                      setForm((prev) => ({ ...prev, pdfLayoutMode: "single" }))
                    }
                  />
                  <span>{t("exportPdfSingle")}</span>
                </label>
                <label className="flex cursor-pointer items-center gap-1.5">
                  <input
                    type="radio"
                    name="pdfLayoutMode"
                    data-testid="export-pdf-multiup-radio"
                    checked={form.pdfLayoutMode === "a4_multi_up"}
                    onChange={() =>
                      setForm((prev) => ({ ...prev, pdfLayoutMode: "a4_multi_up" }))
                    }
                  />
                  <span>{t("exportPdfMultiUp")}</span>
                </label>
              </div>

              {form.pdfLayoutMode === "a4_multi_up" && (
                <div className="grid grid-cols-3 gap-2 pt-1">
                  <label className="flex flex-col gap-1">
                    <span className="text-[11px] text-[var(--text-secondary)]">
                      {t("exportSheetColumns")}
                    </span>
                    <input
                      type="number"
                      min={1}
                      max={20}
                      data-testid="export-sheet-columns-input"
                      value={form.sheetColumns}
                      onChange={(e) =>
                        setForm((prev) => ({ ...prev, sheetColumns: Number(e.target.value) }))
                      }
                      className="h-7 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs"
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span className="text-[11px] text-[var(--text-secondary)]">
                      {t("exportSheetRows")}
                    </span>
                    <input
                      type="number"
                      min={1}
                      max={40}
                      data-testid="export-sheet-rows-input"
                      value={form.sheetRows}
                      onChange={(e) =>
                        setForm((prev) => ({ ...prev, sheetRows: Number(e.target.value) }))
                      }
                      className="h-7 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs"
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span className="text-[11px] text-[var(--text-secondary)]">
                      {t("exportSheetMarginLeft")}
                    </span>
                    <input
                      type="number"
                      min={0}
                      step={0.5}
                      value={form.sheetMarginLeftMm}
                      onChange={(e) =>
                        setForm((prev) => ({
                          ...prev,
                          sheetMarginLeftMm: Number(e.target.value),
                        }))
                      }
                      className="h-7 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs"
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span className="text-[11px] text-[var(--text-secondary)]">
                      {t("exportSheetMarginTop")}
                    </span>
                    <input
                      type="number"
                      min={0}
                      step={0.5}
                      value={form.sheetMarginTopMm}
                      onChange={(e) =>
                        setForm((prev) => ({
                          ...prev,
                          sheetMarginTopMm: Number(e.target.value),
                        }))
                      }
                      className="h-7 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs"
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span className="text-[11px] text-[var(--text-secondary)]">
                      {t("exportSheetPitchX")}
                    </span>
                    <input
                      type="number"
                      min={1}
                      step={0.5}
                      value={form.sheetPitchXMm}
                      onChange={(e) =>
                        setForm((prev) => ({ ...prev, sheetPitchXMm: Number(e.target.value) }))
                      }
                      className="h-7 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs"
                    />
                  </label>
                  <label className="flex flex-col gap-1">
                    <span className="text-[11px] text-[var(--text-secondary)]">
                      {t("exportSheetPitchY")}
                    </span>
                    <input
                      type="number"
                      min={1}
                      step={0.5}
                      value={form.sheetPitchYMm}
                      onChange={(e) =>
                        setForm((prev) => ({ ...prev, sheetPitchYMm: Number(e.target.value) }))
                      }
                      className="h-7 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2 font-mono text-xs"
                    />
                  </label>
                </div>
              )}
            </div>
          )}

          {rfidWarnings.map((warning) => (
            <div
              key={warning}
              data-testid="export-rfid-warning"
              data-warning={warning}
              role="status"
              className="rounded-[var(--radius-control)] border border-[var(--color-thermal-orange)] bg-[var(--surface-2)] px-3 py-2 text-xs text-[var(--text-primary)]"
            >
              {t(RFID_WARNING_KEYS[warning])}
            </div>
          ))}

          {statusMessage && (
            <div
              data-testid="export-status-message"
              className="rounded-[var(--radius-control)] border border-[var(--color-optical-green)] bg-[var(--surface-2)] px-3 py-2 text-xs text-[var(--text-primary)]"
            >
              {statusMessage}
            </div>
          )}

          {errorMessage && (
            <div
              data-testid="export-error-message"
              role="alert"
              className="rounded-[var(--radius-control)] border border-[var(--color-safety-red)] bg-[var(--surface-2)] px-3 py-2 text-xs text-[var(--color-safety-red)]"
            >
              {errorMessage}
            </div>
          )}

          <div className="flex items-center justify-end gap-2 pt-2">
            <Button type="button" variant="secondary" size="sm" onClick={() => onOpenChange(false)}>
              {t("exportClose")}
            </Button>
            <Button
              type="button"
              variant="primary"
              size="sm"
              data-testid="export-submit-button"
              disabled={isCompiling || rfidBlocking}
              onClick={() => void handleCompile()}
            >
              <Download className="h-3.5 w-3.5" strokeWidth={1.75} />
              {isCompiling ? t("exportCompiling") : t("exportSubmit")}
            </Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
