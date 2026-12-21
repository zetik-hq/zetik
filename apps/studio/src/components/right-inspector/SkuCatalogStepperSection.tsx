import { useId, useMemo, useRef, useState, type ChangeEvent } from "react";
import {
  AlertTriangle,
  ChevronLeft,
  ChevronRight,
  Database,
  FileUp,
  Play,
  ShieldAlert,
} from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import type { WasmClient } from "@zetik/wasm-client";
import { RIGHT_INSPECTOR_DICTIONARY } from "../../i18n/right-inspector-dictionary.js";
import type { DatasetRecord } from "../../lib/indexeddb.js";
import {
  SAMPLE_ERP_CSV,
  auditSkuDataset,
  parseSkuCatalogText,
  type SkuRowAuditResult,
} from "../../lib/sku-dataset.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";

export interface SkuCatalogStepperSectionProps {
  client?: WasmClient;
}

const VISIBLE_WINDOW_SIZE = 25;

function generateDatasetId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `ds-${crypto.randomUUID()}`;
  }
  return `ds-${Date.now()}-${Math.floor(Math.random() * 100_000)}`;
}

/**
 * CSV / JSON ERP product catalog importer, live SKU preview stepper, and batch auditor
 * supporting 200+ SKUs with direct jumping to blocking errors & INCO 1.2 mm overflows.
 */
export function SkuCatalogStepperSection({ client }: SkuCatalogStepperSectionProps) {
  const { t } = useI18n(RIGHT_INSPECTOR_DICTIONARY);
  const document = useStudioStore((s) => s.document);
  const dpi = useStudioStore((s) => s.dpi);
  const validationProfile = useStudioStore((s) => s.validationProfile);
  const rows = useStudioStore((s) => s.skuRows);
  const activeIndex = useStudioStore((s) => s.activeSkuIndex);
  const upsertDataset = useStudioStore((s) => s.upsertDataset);
  const loadDatasetIntoStepper = useStudioStore((s) => s.loadDatasetIntoStepper);
  const setActiveSkuIndex = useStudioStore((s) => s.setActiveSkuIndex);

  const [pasteText, setPasteText] = useState("");
  const [parseError, setParseError] = useState<string | null>(null);
  const [auditResults, setAuditResults] = useState<Map<number, SkuRowAuditResult>>(new Map());
  const [isAuditing, setIsAuditing] = useState(false);
  const [errorsOnly, setErrorsOnly] = useState(false);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const auditAbortRef = useRef<AbortController | null>(null);

  const pasteId = useId();
  const jumpRowId = useId();
  const errorsOnlyId = useId();

  const applyRowAt = (index: number) => {
    setActiveSkuIndex(index);
  };

  const importCatalogText = (rawText: string, fileName?: string) => {
    try {
      const parsed = parseSkuCatalogText(rawText, fileName);
      const record: DatasetRecord = {
        id: generateDatasetId(),
        name: fileName?.trim() || `Imported ${parsed.format.toUpperCase()} (${parsed.rows.length} rows)`,
        format: parsed.format,
        rows: parsed.rows.map((r) => structuredClone(r.data)),
        updatedAt: Date.now(),
      };
      setParseError(null);
      setAuditResults(new Map());
      setErrorsOnly(false);
      upsertDataset(record);
      loadDatasetIntoStepper(record);
    } catch (error: unknown) {
      setParseError(error instanceof Error ? error.message : String(error));
    }
  };

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (!file) {
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const text = typeof reader.result === "string" ? reader.result : "";
      importCatalogText(text, file.name);
    };
    reader.readAsText(file);
    event.target.value = "";
  };

  const handleBatchAudit = async () => {
    if (!client || rows.length === 0) {
      return;
    }
    auditAbortRef.current?.abort();
    const controller = new AbortController();
    auditAbortRef.current = controller;
    setIsAuditing(true);

    try {
      const results = await auditSkuDataset(
        client,
        document,
        rows,
        {
          dpi,
          validation_profile: validationProfile,
          reference_date: new Date().toISOString().slice(0, 10),
          holiday_country: "FR",
        },
        controller.signal,
      );
      if (controller.signal.aborted) {
        return;
      }
      const nextMap = new Map<number, SkuRowAuditResult>();
      for (const item of results) {
        nextMap.set(item.rowIndex, item);
      }
      setAuditResults(nextMap);
    } finally {
      if (!controller.signal.aborted) {
        setIsAuditing(false);
      }
    }
  };

  const errorIndices = useMemo(() => {
    const indices: number[] = [];
    for (const row of rows) {
      if (auditResults.get(row.index)?.status === "error") {
        indices.push(row.index);
      }
    }
    return indices;
  }, [rows, auditResults]);

  const warningCount = useMemo(() => {
    let count = 0;
    for (const res of auditResults.values()) {
      if (res.status === "warning") count += 1;
    }
    return count;
  }, [auditResults]);

  const handleJumpNextError = () => {
    if (errorIndices.length === 0) {
      return;
    }
    const nextAfterCurrent = errorIndices.find((idx) => idx > activeIndex);
    const target = nextAfterCurrent ?? errorIndices[0];
    if (target !== undefined) {
      applyRowAt(target);
    }
  };

  const visibleRows = useMemo(() => {
    const filtered = errorsOnly
      ? rows.filter((row) => auditResults.get(row.index)?.status === "error")
      : rows;
    if (filtered.length <= VISIBLE_WINDOW_SIZE) {
      return filtered;
    }
    const activePos = filtered.findIndex((row) => row.index === activeIndex);
    const center = activePos === -1 ? 0 : activePos;
    const start = Math.max(
      0,
      Math.min(center - Math.floor(VISIBLE_WINDOW_SIZE / 2), filtered.length - VISIBLE_WINDOW_SIZE),
    );
    return filtered.slice(start, start + VISIBLE_WINDOW_SIZE);
  }, [rows, errorsOnly, auditResults, activeIndex]);

  return (
    <section className="flex flex-col gap-3">
      <div className="flex items-center justify-between">
        <div className="flex items-center gap-1.5">
          <Database className="h-3.5 w-3.5 text-[var(--text-muted)]" strokeWidth={1.75} />
          <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
            {t("sectionSkuCatalog")}
          </h3>
        </div>
        {rows.length > 0 && (
          <Badge variant="thermal" data-testid="sku-position-readout">
            {activeIndex + 1} / {rows.length}
          </Badge>
        )}
      </div>

      {/* File Upload + Paste Import */}
      <div className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
        <div className="flex gap-1.5">
          <input
            ref={fileInputRef}
            type="file"
            accept=".csv,.json,text/csv,application/json"
            onChange={handleFileChange}
            className="hidden"
          />
          <Button
            type="button"
            size="sm"
            variant="secondary"
            onClick={() => fileInputRef.current?.click()}
            className="flex-1"
          >
            <FileUp className="h-3.5 w-3.5" strokeWidth={1.75} />
            {t("uploadCatalogFile")}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() => importCatalogText(SAMPLE_ERP_CSV, "sample-erp.csv")}
          >
            {t("loadSampleBatch")}
          </Button>
        </div>

        <label htmlFor={pasteId} className="flex flex-col gap-1">
          <span className="text-[11px] text-[var(--text-muted)]">{t("labelPasteCatalog")}</span>
          <textarea
            id={pasteId}
            rows={3}
            value={pasteText}
            onChange={(e) => setPasteText(e.target.value)}
            placeholder={t("pasteCatalogPlaceholder")}
            className="font-mono w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-1.5 text-[11px] text-[var(--text-primary)]"
          />
        </label>

        <Button
          type="button"
          size="sm"
          variant="primary"
          disabled={pasteText.trim() === ""}
          onClick={() => importCatalogText(pasteText)}
        >
          {t("importCatalog")}
        </Button>

        {parseError && (
          <p role="alert" className="text-[11px] text-[var(--color-safety-red-text)]">
            {parseError}
          </p>
        )}
      </div>

      {rows.length === 0 ? (
        <p className="rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5 text-[11px] text-[var(--text-muted)]">
          {t("skuNoRowsImported")}
        </p>
      ) : (
        <div className="flex flex-col gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
          {/* Stepping & Row Jump Controls */}
          <div className="flex items-center gap-1.5">
            <Button
              type="button"
              size="sm"
              variant="secondary"
              aria-label={t("prevSku")}
              disabled={activeIndex <= 0}
              onClick={() => applyRowAt(activeIndex - 1)}
            >
              <ChevronLeft className="h-3.5 w-3.5" strokeWidth={2} />
            </Button>

            <label htmlFor={jumpRowId} className="sr-only">
              {t("labelJumpRow")}
            </label>
            <input
              id={jumpRowId}
              type="number"
              min={1}
              max={rows.length}
              value={activeIndex + 1}
              onChange={(e) => {
                const parsed = Number.parseInt(e.target.value, 10);
                if (!Number.isNaN(parsed)) {
                  applyRowAt(parsed - 1);
                }
              }}
              className="font-mono h-7 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-center text-xs text-[var(--text-primary)]"
            />

            <Button
              type="button"
              size="sm"
              variant="secondary"
              aria-label={t("nextSku")}
              disabled={activeIndex >= rows.length - 1}
              onClick={() => applyRowAt(activeIndex + 1)}
            >
              <ChevronRight className="h-3.5 w-3.5" strokeWidth={2} />
            </Button>
          </div>

          {/* Batch Audit Controls */}
          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              type="button"
              size="sm"
              variant="secondary"
              disabled={!client || isAuditing}
              onClick={() => void handleBatchAudit()}
              className="flex-1"
            >
              <Play className="h-3 w-3" strokeWidth={2} />
              {isAuditing ? t("auditingSkus") : t("auditAllSkus")}
            </Button>

            {errorIndices.length > 0 && (
              <Button
                type="button"
                size="sm"
                variant="danger"
                onClick={handleJumpNextError}
              >
                <ShieldAlert className="h-3.5 w-3.5" strokeWidth={2} />
                {t("nextErrorRow")}
              </Button>
            )}
          </div>

          {auditResults.size > 0 && (
            <div
              data-testid="sku-audit-summary"
              className="flex flex-wrap items-center justify-between gap-1.5 border-y border-[var(--border-subtle)] py-1.5 text-[11px]"
            >
              <div className="flex items-center gap-1.5">
                {errorIndices.length > 0 ? (
                  <Badge variant="safety">
                    {t("skuErrorsCount", { count: errorIndices.length })}
                  </Badge>
                ) : (
                  <Badge variant="optical">{t("skuAllPass", { count: auditResults.size })}</Badge>
                )}
                {warningCount > 0 && (
                  <Badge variant="amber">
                    {t("skuWarningsCount", { count: warningCount })}
                  </Badge>
                )}
              </div>

              {errorIndices.length > 0 && (
                <label htmlFor={errorsOnlyId} className="flex items-center gap-1 text-[11px]">
                  <input
                    id={errorsOnlyId}
                    type="checkbox"
                    checked={errorsOnly}
                    onChange={(e) => setErrorsOnly(e.target.checked)}
                  />
                  <span>{t("skuFilterErrorsOnly")}</span>
                </label>
              )}
            </div>
          )}

          {/* Windowed SKU Row List */}
          <ul
            data-testid="sku-row-list"
            className="flex max-h-56 flex-col gap-1 overflow-y-auto pr-0.5"
          >
            {visibleRows.map((row) => {
              const isActive = row.index === activeIndex;
              const audit = auditResults.get(row.index);
              const isError = audit?.status === "error";
              const isWarning = audit?.status === "warning";

              return (
                <li key={row.index}>
                  <button
                    type="button"
                    data-testid={`sku-row-${row.index}`}
                    data-audit-status={audit?.status ?? "pending"}
                    onClick={() => applyRowAt(row.index)}
                    className={`flex w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-control)] border px-2 py-1 text-left font-mono text-[11px] transition-colors ${
                      isError
                        ? "border-[var(--color-safety-red)] bg-[var(--color-safety-red)]/10 text-[var(--color-safety-red-text)]"
                        : isActive
                          ? "border-[var(--color-thermal-orange)] bg-[var(--surface-1)] text-[var(--text-primary)]"
                          : "border-transparent bg-[var(--surface-1)]/60 text-[var(--text-secondary)] hover:border-[var(--border-subtle)]"
                    }`}
                  >
                    <span className="truncate">
                      #{row.index + 1} · {row.label}
                    </span>
                    <span className="flex shrink-0 items-center gap-1">
                      {isError && <ShieldAlert className="h-3 w-3" strokeWidth={2} />}
                      {isWarning && (
                        <AlertTriangle
                          className="h-3 w-3 text-[var(--color-amber-text)]"
                          strokeWidth={2}
                        />
                      )}
                      {audit && <span>{audit.isoGrade}</span>}
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </section>
  );
}
