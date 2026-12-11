import { useEffect, useMemo, useRef, useState } from "react";
import { CheckCircle2, Play, ShieldAlert, Square } from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { FourEyesComparator } from "@zetik/compliance-ui";
import type { LabelDocument, WasmClient } from "@zetik/wasm-client";
import { GOVERNANCE_DICTIONARY } from "../../i18n/governance-dictionary.js";
import {
  PRECHECK_BLOCKERS,
  PRECHECK_MAX_SKUS,
  runBatchPrecheck,
  type BatchPrecheckResult,
  type PrecheckBlocker,
} from "../../lib/governance-precheck.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";

export interface GovernanceScreenProps {
  /** Client shared with Screen 1; used when `createClient` is absent. */
  client: WasmClient;
  /**
   * Factory for a worker client owned by this screen, so the comparator's
   * latest-wins preview renders and the batch audits never cancel Screen 1's.
   * Must be referentially stable.
   */
  createClient?: () => WasmClient;
  /** Approved reference revision, or null before the first capture. */
  baseline: LabelDocument | null;
  onCaptureBaseline: () => void;
}

type PrecheckState =
  | { state: "idle" }
  | { state: "running" }
  | { state: "done"; result: BatchPrecheckResult }
  | { state: "error"; reason: string };

const BLOCKER_LABEL: Record<PrecheckBlocker, keyof (typeof GOVERNANCE_DICTIONARY)["en"]> = {
  overflow: "blockerOverflow",
  inco_font: "blockerIncoFont",
  gs1: "blockerGs1",
  ghs: "blockerGhs",
};

/** Public-holiday calendar of date expressions, as in the Screen 1 preview. */
const HOLIDAY_COUNTRY = "FR";

/**
 * Studio Screen 2: hosts the Four-Eyes comparator (approved baseline versus
 * the current label) and the ERP batch pre-check. The clean pass stays
 * blocked until the pre-check audits every SKU without overflow, INCO text
 * under 1.2 mm, GS1 error or GHS error, and the comparator has resolved.
 */
export function GovernanceScreen({ client, createClient, baseline, onCaptureBaseline }: GovernanceScreenProps) {
  const { t } = useI18n(GOVERNANCE_DICTIONARY);
  const document = useStudioStore((s) => s.document);
  const sampleData = useStudioStore((s) => s.sampleData);
  const skuRows = useStudioStore((s) => s.skuRows);
  const dpi = useStudioStore((s) => s.dpi);
  const validationProfile = useStudioStore((s) => s.validationProfile);

  // Same calendar as the Screen 1 preview, fixed for the review session.
  const [referenceDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [ownClient, setOwnClient] = useState<WasmClient | null>(null);
  useEffect(() => {
    if (!createClient) {
      return;
    }
    const created = createClient();
    setOwnClient(created);
    return () => {
      created.dispose();
      setOwnClient(null);
    };
  }, [createClient]);
  const activeClient = createClient ? ownClient : client;

  const afterJson = useMemo(() => JSON.stringify(document), [document]);
  const beforeJson = useMemo(() => (baseline ? JSON.stringify(baseline) : null), [baseline]);
  const dataJson = useMemo(() => JSON.stringify(sampleData), [sampleData]);

  const [comparatorReady, setComparatorReady] = useState(false);
  const [precheck, setPrecheck] = useState<PrecheckState>({ state: "idle" });
  const [recorded, setRecorded] = useState(false);
  const abortRef = useRef<AbortController | null>(null);

  // Any change to what is reviewed invalidates the review.
  useEffect(() => {
    abortRef.current?.abort();
    setComparatorReady(false);
    setPrecheck({ state: "idle" });
    setRecorded(false);
  }, [afterJson, beforeJson, dataJson, skuRows, dpi, validationProfile]);

  useEffect(() => () => abortRef.current?.abort(), []);

  const runPrecheck = () => {
    if (!activeClient) {
      return;
    }
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    setRecorded(false);
    setPrecheck({ state: "running" });
    runBatchPrecheck(
      activeClient,
      document,
      skuRows,
      {
        dpi,
        validation_profile: validationProfile,
        reference_date: referenceDate,
        holiday_country: HOLIDAY_COUNTRY,
      },
      { sample: sampleData, signal: controller.signal },
    ).then(
      (result) => {
        if (!controller.signal.aborted) {
          setPrecheck({ state: "done", result });
        }
      },
      (err: unknown) => {
        if (!controller.signal.aborted) {
          setPrecheck({ state: "error", reason: err instanceof Error ? err.message : String(err) });
        }
      },
    );
  };

  const cancelPrecheck = () => {
    abortRef.current?.abort();
    setPrecheck({ state: "idle" });
  };

  const result = precheck.state === "done" ? precheck.result : null;
  const canApprove = comparatorReady && result?.cleanPass === true;
  const summaryState =
    precheck.state === "done" ? (precheck.result.cleanPass ? "clean" : "blocked") : precheck.state;

  return (
    <section
      data-testid="governance-screen"
      aria-labelledby="governance-title"
      className="flex min-h-0 flex-1 flex-col gap-4 overflow-auto p-4"
    >
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex flex-col gap-1">
          <h2 id="governance-title" className="text-base font-semibold tracking-tight">
            {t("title")}
          </h2>
          <p className="text-xs text-[var(--text-muted)]">{t("subtitle")}</p>
        </div>
        <div className="flex flex-col items-end gap-1">
          {recorded ? (
            <Badge data-testid="governance-clean-pass-recorded" variant="optical">
              <CheckCircle2 className="h-3.5 w-3.5" strokeWidth={1.75} />
              {t("cleanPassRecorded")}
            </Badge>
          ) : (
            <Button type="button" variant="primary" disabled={!canApprove} onClick={() => setRecorded(true)}>
              {t("cleanPass")}
            </Button>
          )}
          {!canApprove && !recorded && (
            <p className="max-w-xs text-right text-[11px] text-[var(--text-muted)]">{t("cleanPassBlocked")}</p>
          )}
        </div>
      </header>

      <div className="grid min-h-0 gap-4 xl:grid-cols-[minmax(0,1fr)_22rem]">
        <section
          aria-label={t("baselineTitle")}
          className="flex min-h-0 flex-col gap-3 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="text-sm font-semibold">{t("baselineTitle")}</h3>
            <Button type="button" size="sm" variant="secondary" onClick={onCaptureBaseline}>
              {baseline ? t("baselineRecapture") : t("baselineCapture")}
            </Button>
          </div>
          {beforeJson && activeClient ? (
            <FourEyesComparator
              client={activeClient}
              beforeDocJson={beforeJson}
              afterDocJson={afterJson}
              dataJson={dataJson}
              dpi={dpi}
              referenceDate={referenceDate}
              holidayCountry={HOLIDAY_COUNTRY}
              onResolved={() => setComparatorReady(true)}
            />
          ) : (
            <p data-testid="governance-baseline-missing" className="text-xs text-[var(--text-muted)]">
              {t("baselineMissing")}
            </p>
          )}
        </section>

        <section
          aria-label={t("precheckTitle")}
          className="flex min-h-0 flex-col gap-3 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3"
        >
          <h3 className="text-sm font-semibold">{t("precheckTitle")}</h3>
          <p className="text-[11px] text-[var(--text-muted)]">{t("precheckHint", { max: PRECHECK_MAX_SKUS })}</p>
          <div className="flex gap-2">
            <Button
              type="button"
              size="sm"
              variant="primary"
              disabled={!activeClient || precheck.state === "running"}
              onClick={runPrecheck}
            >
              <Play className="h-3.5 w-3.5" strokeWidth={1.75} />
              {t("precheckRun")}
            </Button>
            {precheck.state === "running" && (
              <Button type="button" size="sm" variant="ghost" onClick={cancelPrecheck}>
                <Square className="h-3.5 w-3.5" strokeWidth={1.75} />
                {t("precheckCancel")}
              </Button>
            )}
          </div>

          <p
            data-testid="precheck-summary"
            data-state={summaryState}
            role={precheck.state === "error" ? "alert" : "status"}
            className="text-xs"
          >
            {precheck.state === "idle" && t("precheckIdle")}
            {precheck.state === "running" && t("precheckRunning")}
            {precheck.state === "error" && t("precheckError", { reason: precheck.reason })}
            {result &&
              (result.blockedRows.length === 0
                ? t("precheckClean", { count: result.checkedCount })
                : t("precheckBlocked", { blocked: result.blockedRows.length, count: result.checkedCount }))}
          </p>
          {result && result.skippedCount > 0 && (
            <p data-testid="precheck-skipped" className="text-xs text-[var(--color-safety-red)]">
              {t("precheckSkipped", { count: result.skippedCount, max: PRECHECK_MAX_SKUS })}
            </p>
          )}

          {result && (
            <ul className="grid grid-cols-2 gap-2">
              {PRECHECK_BLOCKERS.map((blocker) => (
                <li
                  key={blocker}
                  className="flex items-center justify-between rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2 py-1.5 text-xs"
                >
                  <span>{t(BLOCKER_LABEL[blocker])}</span>
                  <span
                    data-testid={`precheck-count-${blocker}`}
                    className={
                      result.blockerCounts[blocker] > 0
                        ? "font-mono font-semibold text-[var(--color-safety-red)]"
                        : "font-mono text-[var(--text-muted)]"
                    }
                  >
                    {result.blockerCounts[blocker]}
                  </span>
                </li>
              ))}
            </ul>
          )}

          {result && result.blockedRows.length > 0 && (
            <ul className="flex max-h-72 flex-col gap-1.5 overflow-auto">
              {result.blockedRows.map((row) => (
                <li
                  key={row.rowIndex}
                  data-testid="precheck-blocked-row"
                  className="flex flex-col gap-1 rounded-[var(--radius-inner)] border border-[var(--color-safety-red)]/40 bg-[var(--surface-2)] p-2 text-xs"
                >
                  <span className="flex items-center gap-1.5 font-semibold">
                    <ShieldAlert className="h-3.5 w-3.5 text-[var(--color-safety-red)]" strokeWidth={1.75} />
                    {row.label}
                  </span>
                  <span className="text-[var(--text-secondary)]">{row.messages.join(" · ")}</span>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
    </section>
  );
}
