import { useCallback, useEffect, useRef, useState, type ChangeEvent, type DragEvent } from "react";
import {
  AlertTriangle,
  ArrowUpRight,
  BatteryCharging,
  CheckCircle2,
  Download,
  FileDown,
  FileText,
  Lock,
  QrCode,
  ScanBarcode,
  ShieldAlert,
  ShieldCheck,
  ShieldX,
  Upload,
} from "lucide-react";
import {
  Badge,
  Button,
  I18nProvider,
  LanguageSwitcher,
  SurfaceCard,
  ThemeProvider,
  ThemeToggle,
  useI18n,
  type Locale,
  type ThemeMode,
} from "@zetik/ui";
import {
  MAX_HANDOFF_FRAGMENT_LENGTH,
  buildStudioHandoffUrl,
  createWorkerWasmClient,
  encodeIrHandoffFragment,
  isWasmCancelledError,
  type IsoOpticalGrade,
  type SupportedDpi,
  type WasmClient,
} from "@zetik/wasm-client";
import { ThermalCanvas } from "./checker/ThermalCanvas.js";
import { runReadinessAudit, type ReadinessAuditResult } from "./checker/audit-engine.js";
import { CHECKER_DICTIONARY } from "./checker/i18n.js";
import { parseCheckerInput } from "./checker/input-parser.js";
import { generateAuditReportPdf } from "./checker/pdf-report.js";
import { CHECKER_SAMPLE_PRESETS, DEFAULT_CHECKER_INPUT } from "./checker/samples.js";

const DEFAULT_STUDIO_URL =
  (import.meta as unknown as { env?: Record<string, string | undefined> }).env?.[
    "VITE_STUDIO_URL"
  ] ?? "/studio/";
const ZETIK_COMMUNITY_URL = "https://github.com/zetik-hq/zetik/releases";

export interface WebPortalAppProps {
  wasmClient?: WasmClient;
  initialLocale?: Locale;
  initialTheme?: ThemeMode;
  studioUrl?: string;
  maxHandoffFragmentLength?: number;
  /** Injectable download hook for deterministic testing of .pdf and .zetik.json downloads. */
  onDownloadFile?: (fileName: string, blob: Blob) => void;
  /** Injectable navigation hook for deterministic testing of #ir= Studio handoff URLs. */
  onOpenStudioUrl?: (url: string) => void;
}

function triggerBrowserDownload(fileName: string, blob: Blob): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  URL.revokeObjectURL(url);
}

function gradeBadgeVariant(grade: IsoOpticalGrade): "optical" | "amber" | "safety" {
  if (grade === "A") {
    return "optical";
  }
  if (grade === "B" || grade === "C") {
    return "amber";
  }
  return "safety";
}

interface WebPortalShellProps {
  client: WasmClient;
  studioUrl: string;
  maxHandoffFragmentLength: number;
  onDownloadFile: (fileName: string, blob: Blob) => void;
  onOpenStudioUrl: (url: string) => void;
}

function WebPortalShell({
  client,
  studioUrl,
  maxHandoffFragmentLength,
  onDownloadFile,
  onOpenStudioUrl,
}: WebPortalShellProps) {
  const { locale, t } = useI18n(CHECKER_DICTIONARY);

  const [inputText, setInputText] = useState<string>(DEFAULT_CHECKER_INPUT);
  const [sourceName, setSourceName] = useState<string | undefined>(undefined);
  const [activeDpi, setActiveDpi] = useState<SupportedDpi>(300);
  const [auditResult, setAuditResult] = useState<ReadinessAuditResult | null>(null);
  const [isAuditing, setIsAuditing] = useState<boolean>(false);
  const [auditError, setAuditError] = useState<string | null>(null);
  const [isGeneratingPdf, setIsGeneratingPdf] = useState<boolean>(false);
  const [handoffFallbackActive, setHandoffFallbackActive] = useState<boolean>(false);
  const [isDragging, setIsDragging] = useState<boolean>(false);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const runCounterRef = useRef<number>(0);

  const executeAudit = useCallback(
    async (rawText: string, fileName?: string) => {
      const runId = ++runCounterRef.current;
      setIsAuditing(true);
      setAuditError(null);
      setHandoffFallbackActive(false);

      try {
        const parsed = parseCheckerInput(rawText, fileName);
        const result = await runReadinessAudit(
          client,
          parsed,
          undefined,
          () => runCounterRef.current !== runId,
        );
        if (runCounterRef.current !== runId) {
          return;
        }
        setAuditResult(result);
      } catch (error: unknown) {
        if (runCounterRef.current !== runId || isWasmCancelledError(error)) {
          return;
        }
        const message = error instanceof Error ? error.message : String(error);
        setAuditError(message);
      } finally {
        if (runCounterRef.current === runId) {
          setIsAuditing(false);
        }
      }
    },
    [client],
  );

  // Run initial audit on mount with the default sample GS1 payload.
  useEffect(() => {
    void executeAudit(DEFAULT_CHECKER_INPUT);
  }, [executeAudit]);

  const handleFileLoad = useCallback(
    async (file: File) => {
      const text = await file.text();
      setInputText(text);
      setSourceName(file.name);
      void executeAudit(text, file.name);
    },
    [executeAudit],
  );

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (file) {
      void handleFileLoad(file);
    }
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setIsDragging(false);
    const file = event.dataTransfer.files?.[0];
    if (file) {
      void handleFileLoad(file);
    }
  };

  const handleDownloadPdf = async () => {
    if (!auditResult || isGeneratingPdf) {
      return;
    }
    setIsGeneratingPdf(true);
    try {
      const pdfBytes = await generateAuditReportPdf(auditResult, locale);
      const blob = new Blob([new Uint8Array(pdfBytes)], { type: "application/pdf" });
      onDownloadFile("zetik-gs1-readiness-audit.pdf", blob);
    } finally {
      setIsGeneratingPdf(false);
    }
  };

  const handleStudioHandoff = async () => {
    if (!auditResult) {
      return;
    }
    const envelopeJson = JSON.stringify({
      document: auditResult.document,
      sampleData: auditResult.data,
      ...(auditResult.parsed.sourceName ? { name: auditResult.parsed.sourceName } : {}),
    });
    const encoded = await encodeIrHandoffFragment(envelopeJson, {
      maxFragmentLength: maxHandoffFragmentLength,
    });
    if (encoded.exceedsLimit) {
      const jsonBlob = new Blob([JSON.stringify(auditResult.document, null, 2)], {
        type: "application/json",
      });
      onDownloadFile("zetik-audited-label.zetik.json", jsonBlob);
      setHandoffFallbackActive(true);
      return;
    }
    setHandoffFallbackActive(false);
    const targetUrl = buildStudioHandoffUrl(studioUrl, encoded.fragment);
    onOpenStudioUrl(targetUrl);
  };

  const gs1Report = auditResult?.gs1Report ?? null;
  const gs1Compliant =
    gs1Report !== null &&
    gs1Report.syntax_errors.length === 0 &&
    (gs1Report.profile_result?.compliant ?? true);

  const activeDpiSnapshot =
    auditResult?.multiDpi.find((s) => s.dpi === activeDpi) ?? auditResult?.multiDpi[1] ?? null;

  return (
    <div className="min-h-screen bg-[var(--surface-0)] text-[var(--text-primary)]">
      {/* Top Navigation Bar */}
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-5 py-3">
        <div className="flex items-center gap-3">
          <div className="flex h-8 w-8 items-center justify-center rounded-[var(--radius-inner)] bg-[var(--color-optical-green)] text-white">
            <ShieldCheck className="h-4 w-4" strokeWidth={1.75} />
          </div>
          <div>
            <h1 className="text-sm font-semibold tracking-tight">{t("brandTitle")}</h1>
            <p className="text-xs text-[var(--text-muted)]">{t("brandSubtitle")}</p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          <a
            href={ZETIK_COMMUNITY_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex h-8 items-center gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-2.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--border-strong)]"
          >
            <Download className="h-3.5 w-3.5" strokeWidth={1.75} />
            {t("downloadCommunity")}
          </a>
          <LanguageSwitcher />
          <ThemeToggle />
        </div>
      </header>

      <main className="mx-auto flex max-w-6xl flex-col gap-5 p-5">
        {/* Zero-Cloud Privacy Banner */}
        <section
          data-testid="zero-cloud-banner"
          className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-outer)] border border-[#10b981]/35 bg-[#10b981]/8 px-4 py-3"
        >
          <div className="flex items-start gap-3">
            <Lock className="mt-0.5 h-4 w-4 shrink-0 text-[#047857] dark:text-[#34d399]" strokeWidth={1.75} />
            <div>
              <p className="text-xs font-semibold text-[#047857] dark:text-[#34d399]">
                {t("privacyBannerTitle")}
              </p>
              <p className="text-xs text-[var(--text-secondary)]">{t("privacyBannerBody")}</p>
            </div>
          </div>
          <Badge variant="optical">AIR-GAP SAFE</Badge>
        </section>

        {/* Universal Paste & Drag-and-Drop Input Surface */}
        <SurfaceCard elevation={1} className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-sm font-semibold">{t("inputSectionTitle")}</h2>
              <p className="text-xs text-[var(--text-muted)]">{t("inputSectionHint")}</p>
            </div>
            {auditResult && (
              <Badge variant="neutral" data-testid="detected-format-badge">
                {t("detectedFormat")}: {auditResult.parsed.kind.toUpperCase()}
              </Badge>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <span className="mr-1 text-xs text-[var(--text-muted)]">{t("samplePresets")}:</span>
            {CHECKER_SAMPLE_PRESETS.map((preset) => (
              <Button
                key={preset.id}
                type="button"
                size="sm"
                variant="secondary"
                data-testid={`preset-${preset.id}`}
                onClick={() => {
                  setInputText(preset.content);
                  setSourceName(preset.fileName);
                  void executeAudit(preset.content, preset.fileName);
                }}
              >
                {preset.label}
              </Button>
            ))}
          </div>

          <div
            onDragOver={(e) => {
              e.preventDefault();
              setIsDragging(true);
            }}
            onDragLeave={() => setIsDragging(false)}
            onDrop={handleDrop}
            className={`rounded-[var(--radius-inner)] border border-dashed p-3 transition-colors ${
              isDragging
                ? "border-[var(--color-thermal-orange)] bg-[#f97316]/10"
                : "border-[var(--border-strong)] bg-[var(--surface-0)]"
            }`}
          >
            <textarea
              data-testid="checker-input-textarea"
              value={inputText}
              onChange={(e) => {
                setInputText(e.target.value);
                setSourceName(undefined);
              }}
              rows={4}
              spellCheck={false}
              className="w-full resize-y bg-transparent font-mono text-xs text-[var(--text-primary)] outline-none"
            />
            <div className="mt-2 flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border-subtle)] pt-2">
              <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-[var(--text-secondary)] hover:text-[var(--text-primary)]">
                <Upload className="h-3.5 w-3.5" strokeWidth={1.75} />
                <span>{t("dropzoneLabel")}</span>
                <input
                  ref={fileInputRef}
                  data-testid="checker-file-input"
                  type="file"
                  accept=".zpl,.tspl,.json,.txt,.zetik.json"
                  onChange={handleFileChange}
                  className="sr-only"
                />
              </label>

              <Button
                type="button"
                variant="primary"
                size="sm"
                data-testid="checker-run-button"
                disabled={inputText.trim().length === 0}
                onClick={() => void executeAudit(inputText, sourceName)}
              >
                <ScanBarcode className="h-3.5 w-3.5" strokeWidth={1.75} />
                {isAuditing ? t("auditing") : t("runAudit")}
              </Button>
            </div>
          </div>

          {auditError && (
            <div
              role="alert"
              className="rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-3 py-2 text-xs text-[#b91c1c] dark:text-[#f87171]"
            >
              {t("auditError", { message: auditError })}
            </div>
          )}

          {auditResult?.parsed.isPartialExtraction && (
            <div
              data-testid="partial-extraction-notice"
              className="flex items-start gap-2.5 rounded-[var(--radius-inner)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 px-3 py-2.5 text-xs"
            >
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-[#b45309] dark:text-[#fbbf24]" strokeWidth={1.75} />
              <div>
                <p className="font-semibold text-[#b45309] dark:text-[#fbbf24]">
                  {t("partialNoticeTitle")}
                </p>
                <p className="text-[var(--text-secondary)]">
                  {t("partialNoticeBody", {
                    count: auditResult.parsed.extractedBarcodes.length,
                  })}
                </p>
              </div>
            </div>
          )}
        </SurfaceCard>

        {/* 5-Point Instant Normative Diagnostic Grid */}
        {auditResult && (
          <div className="grid gap-4 lg:grid-cols-2">
            {/* Point 1: GS1 Syntax, Modulo-10 & FNC1 */}
            <SurfaceCard elevation={1} className="flex flex-col gap-3">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <ScanBarcode className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
                  <h2 className="text-sm font-semibold">{t("section1Title")}</h2>
                </div>
                {gs1Report && (
                  <Badge
                    data-testid="portal-gs1-status"
                    variant={gs1Compliant ? "optical" : "safety"}
                  >
                    {gs1Compliant ? (
                      <CheckCircle2 className="h-3.5 w-3.5" strokeWidth={1.75} />
                    ) : (
                      <ShieldX className="h-3.5 w-3.5" strokeWidth={1.75} />
                    )}
                    {gs1Compliant ? t("compliant") : t("nonCompliant")}
                  </Badge>
                )}
              </div>

              {gs1Report ? (
                <>
                  <p className="font-mono text-xs text-[var(--text-secondary)]">
                    {auditResult.fnc1Status.hasFnc1Separator
                      ? t("fnc1Detected", { count: auditResult.fnc1Status.fnc1Count })
                      : t("fnc1NotRequired")}
                  </p>

                  {gs1Report.elements.length > 0 && (
                    <div className="overflow-x-auto rounded-[var(--radius-inner)] border border-[var(--border-subtle)]">
                      <table className="w-full text-left font-mono text-xs">
                        <thead className="bg-[var(--surface-2)] text-[var(--text-muted)]">
                          <tr>
                            <th className="px-2.5 py-1.5">{t("aiColumn")}</th>
                            <th className="px-2.5 py-1.5">{t("valueColumn")}</th>
                          </tr>
                        </thead>
                        <tbody>
                          {gs1Report.elements.map((el, idx) => (
                            <tr
                              key={`${el.ai}-${idx}`}
                              className="border-t border-[var(--border-subtle)]"
                            >
                              <td className="px-2.5 py-1.5 font-semibold">({el.ai})</td>
                              <td className="px-2.5 py-1.5 break-all">{el.value}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  )}

                  {gs1Report.syntax_errors.length > 0 ? (
                    <ul className="flex flex-col gap-1.5">
                      {gs1Report.syntax_errors.map((err, idx) => (
                        <li
                          key={idx}
                          className="rounded-[var(--radius-control)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-2.5 py-1.5 font-mono text-xs text-[#b91c1c] dark:text-[#f87171]"
                        >
                          {err.message}
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <p className="text-xs text-[#047857] dark:text-[#34d399]">{t("syntaxPass")}</p>
                  )}
                </>
              ) : (
                <p className="text-xs text-[var(--text-muted)]">{t("noGs1Found")}</p>
              )}
            </SurfaceCard>

            {/* Point 2: Multi-DPI (203 / 300 / 600 DPI) Dot-Snapping & Quiet Zone */}
            <SurfaceCard elevation={1} className="flex flex-col gap-3">
              <h2 className="text-sm font-semibold">{t("section2Title")}</h2>

              <div className="grid grid-cols-3 gap-2">
                {auditResult.multiDpi.map((snap) => {
                  const firstBar = snap.audit.barcodes[0];
                  const hasFailure =
                    snap.audit.iso_grade === "F" || (firstBar && !firstBar.quiet_zone_valid);
                  const isSelected = activeDpi === snap.dpi;

                  return (
                    <button
                      key={snap.dpi}
                      type="button"
                      data-testid={`dpi-card-${snap.dpi}`}
                      onClick={() => setActiveDpi(snap.dpi)}
                      className={`flex cursor-pointer flex-col gap-1 rounded-[var(--radius-inner)] border p-2.5 text-left transition-colors ${
                        hasFailure
                          ? "border-[#ef4444]/60 bg-[#ef4444]/8"
                          : isSelected
                            ? "border-[var(--color-thermal-orange)] bg-[var(--surface-2)]"
                            : "border-[var(--border-subtle)] bg-[var(--surface-0)] hover:border-[var(--border-strong)]"
                      }`}
                    >
                      <div className="flex items-center justify-between">
                        <span className="font-mono text-xs font-semibold">{snap.dpi} DPI</span>
                        <Badge variant={gradeBadgeVariant(snap.audit.iso_grade)}>
                          {snap.audit.iso_grade}
                        </Badge>
                      </div>
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {t("dotPitch")}: {(snap.audit.dot_pitch_nm / 1000).toFixed(1)} µm
                      </span>
                      {firstBar && (
                        <>
                          <span className="font-mono text-[11px] text-[var(--text-secondary)]">
                            {t("moduleDots")}: {firstBar.module_dots} dots
                          </span>
                          <span className="font-mono text-[11px] text-[var(--text-secondary)]">
                            {t("jitter")}: {(firstBar.jitter_nm / 1000).toFixed(1)} µm
                          </span>
                          <span
                            className={`font-mono text-[11px] font-medium ${
                              firstBar.quiet_zone_valid
                                ? "text-[#047857] dark:text-[#34d399]"
                                : "text-[#b91c1c] dark:text-[#f87171]"
                            }`}
                          >
                            {firstBar.quiet_zone_valid ? t("quietZoneOk") : t("quietZoneFail")}
                          </span>
                          {firstBar.promoted_to_ceil && (
                            <span className="font-mono text-[10px] text-[#b45309] dark:text-[#fbbf24]">
                              {t("promotedWarning")}
                            </span>
                          )}
                        </>
                      )}
                    </button>
                  );
                })}
              </div>

              {activeDpiSnapshot && (
                <div className="flex flex-col gap-1.5">
                  <div className="flex items-center justify-between text-xs text-[var(--text-muted)]">
                    <span>{t("thermalPreviewTitle")}</span>
                    <span data-testid="portal-frame-meta" className="font-mono">
                      {activeDpiSnapshot.preview
                        ? `${activeDpiSnapshot.preview.widthDots} × ${activeDpiSnapshot.preview.heightDots} dots @ ${activeDpiSnapshot.dpi} DPI`
                        : `${activeDpiSnapshot.dpi} DPI`}
                    </span>
                  </div>
                  <div className="antigravity-surface-0 flex min-h-40 items-center justify-center p-3">
                    {activeDpiSnapshot.preview ? (
                      <ThermalCanvas
                        frame={activeDpiSnapshot.preview}
                        testId="portal-preview-canvas"
                      />
                    ) : (
                      <p className="font-mono text-xs text-[#b91c1c] dark:text-[#f87171]">
                        {activeDpiSnapshot.audit.render_error ?? "Render overflow at this DPI"}
                      </p>
                    )}
                  </div>
                </div>
              )}
            </SurfaceCard>

            {/* Point 3: GS1 Sunrise 2027 Conversion */}
            <SurfaceCard elevation={1} className="flex flex-col gap-3">
              <div className="flex items-center gap-2">
                <QrCode className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
                <h2 className="text-sm font-semibold">{t("section3Title")}</h2>
              </div>

              {auditResult.sunrise2027.digitalLinkUri ? (
                <>
                  <div className="flex flex-col gap-1">
                    <span className="text-xs text-[var(--text-muted)]">
                      {t("digitalLinkUriLabel")}
                    </span>
                    <code
                      data-testid="sunrise-digital-link"
                      className="antigravity-surface-2 block break-all px-3 py-2 font-mono text-xs"
                    >
                      {auditResult.sunrise2027.digitalLinkUri}
                    </code>
                  </div>

                  {auditResult.sunrise2027.canonicalRawWithFnc1 && (
                    <div className="flex flex-col gap-1">
                      <span className="text-xs text-[var(--text-muted)]">
                        {t("canonicalFnc1Label")}
                      </span>
                      <code className="antigravity-surface-2 block break-all px-3 py-1.5 font-mono text-xs">
                        {auditResult.sunrise2027.canonicalRawWithFnc1}
                      </code>
                    </div>
                  )}

                  <div className="grid grid-cols-2 gap-3">
                    <div className="antigravity-surface-0 flex flex-col items-center gap-2 p-3">
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {t("dataMatrixLabel")}
                      </span>
                      {auditResult.sunrise2027.dataMatrixPreview ? (
                        <ThermalCanvas
                          frame={auditResult.sunrise2027.dataMatrixPreview}
                          testId="sunrise-datamatrix-canvas"
                          className="antigravity-canvas-paper h-28 w-28 rounded-[var(--radius-control)] border border-[var(--border-strong)]"
                        />
                      ) : (
                        <span className="font-mono text-xs text-[var(--text-muted)]">—</span>
                      )}
                    </div>
                    <div className="antigravity-surface-0 flex flex-col items-center gap-2 p-3">
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {t("digitalLinkQrLabel")}
                      </span>
                      {auditResult.sunrise2027.digitalLinkQrPreview ? (
                        <ThermalCanvas
                          frame={auditResult.sunrise2027.digitalLinkQrPreview}
                          testId="sunrise-qr-canvas"
                          className="antigravity-canvas-paper h-28 w-28 rounded-[var(--radius-control)] border border-[var(--border-strong)]"
                        />
                      ) : (
                        <span className="font-mono text-xs text-[var(--text-muted)]">—</span>
                      )}
                    </div>
                  </div>
                </>
              ) : (
                <p className="text-xs text-[var(--text-muted)]">{t("sunriseUnavailable")}</p>
              )}
            </SurfaceCard>

            {/* Point 4: Regulatory Pre-Checks (EU Battery DPP & EU INCO 1169/2011) */}
            <SurfaceCard elevation={1} className="flex flex-col gap-3">
              <div className="flex items-center gap-2">
                <ShieldAlert className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
                <h2 className="text-sm font-semibold">{t("section4Title")}</h2>
              </div>

              {/* EU Battery Passport */}
              <div
                data-testid="regulatory-battery"
                className="flex flex-col gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <BatteryCharging className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
                    <span className="text-xs font-semibold">{t("batteryTitle")}</span>
                  </div>
                  <Badge
                    variant={auditResult.regulatory.batteryPassport.compliant ? "optical" : "amber"}
                  >
                    {auditResult.regulatory.batteryPassport.compliant
                      ? t("batteryReady")
                      : t("batteryIncomplete")}
                  </Badge>
                </div>
                <p className="text-xs text-[var(--text-muted)]">{t("batteryHint")}</p>
                {auditResult.regulatory.batteryPassport.violations.length > 0 && (
                  <ul className="mt-1 flex flex-col gap-1 font-mono text-xs text-[#b45309] dark:text-[#fbbf24]">
                    {auditResult.regulatory.batteryPassport.violations.map((v, idx) => (
                      <li key={idx}>• {v}</li>
                    ))}
                  </ul>
                )}
              </div>

              {/* EU INCO 1169/2011 */}
              <div
                data-testid="regulatory-inco"
                className="flex flex-col gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <FileText className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
                    <span className="text-xs font-semibold">{t("incoTitle")}</span>
                  </div>
                  {auditResult.regulatory.inco1169.hasIncoLayers ? (
                    <Badge
                      variant={auditResult.regulatory.inco1169.compliant ? "optical" : "safety"}
                    >
                      {auditResult.regulatory.inco1169.compliant
                        ? t("incoCompliant")
                        : t("incoViolation")}
                    </Badge>
                  ) : (
                    <Badge variant="neutral">N/A</Badge>
                  )}
                </div>

                {!auditResult.regulatory.inco1169.hasIncoLayers ? (
                  <p className="text-xs text-[var(--text-muted)]">{t("incoNotPresent")}</p>
                ) : auditResult.regulatory.inco1169.violations.length > 0 ? (
                  <ul className="mt-1 flex flex-col gap-1 font-mono text-xs text-[#b91c1c] dark:text-[#f87171]">
                    {auditResult.regulatory.inco1169.violations.map((v, idx) => (
                      <li key={idx}>• {v}</li>
                    ))}
                  </ul>
                ) : null}
              </div>

              {/* Point 5: Lazy-loaded Client-Side PDF Audit Report */}
              <div className="mt-auto flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-3">
                <div className="max-w-sm">
                  <p className="text-xs font-semibold">{t("section5Title")}</p>
                  <p className="text-xs text-[var(--text-muted)]">{t("section5Body")}</p>
                </div>
                <Button
                  type="button"
                  variant="secondary"
                  size="sm"
                  data-testid="download-pdf-button"
                  disabled={isGeneratingPdf}
                  onClick={() => void handleDownloadPdf()}
                >
                  <FileDown className="h-3.5 w-3.5" strokeWidth={1.75} />
                  {isGeneratingPdf ? t("generatingPdf") : t("downloadPdf")}
                </Button>
              </div>
            </SurfaceCard>
          </div>
        )}

        {/* Zero-Cloud Thermal Orange Studio Handoff CTA */}
        {auditResult && (
          <SurfaceCard
            elevation={2}
            className="flex flex-col gap-3 border-[var(--color-thermal-orange)]/40"
          >
            <div className="flex flex-wrap items-center justify-between gap-4">
              <div>
                <h2 className="text-sm font-semibold">{t("handoffTitle")}</h2>
                <p className="text-xs text-[var(--text-secondary)]">{t("handoffBody")}</p>
              </div>

              <Button
                type="button"
                variant="primary"
                size="lg"
                data-testid="studio-handoff-button"
                onClick={() => void handleStudioHandoff()}
              >
                {t("openInStudio")}
                <ArrowUpRight className="h-4 w-4" strokeWidth={1.75} />
              </Button>
            </div>

            {handoffFallbackActive && (
              <div
                data-testid="handoff-fallback-notice"
                className="rounded-[var(--radius-inner)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 px-3 py-2 text-xs text-[#b45309] dark:text-[#fbbf24]"
              >
                {t("handoffFallbackNotice")}
              </div>
            )}
          </SurfaceCard>
        )}
      </main>
    </div>
  );
}

/** Root Web Portal application component with injectable WasmClient & handoff hooks for testing. */
export function WebPortalApp({
  wasmClient,
  initialLocale,
  initialTheme,
  studioUrl = DEFAULT_STUDIO_URL,
  maxHandoffFragmentLength = MAX_HANDOFF_FRAGMENT_LENGTH,
  onDownloadFile = triggerBrowserDownload,
  onOpenStudioUrl = (url: string) => {
    window.open(url, "_blank", "noopener,noreferrer");
  },
}: WebPortalAppProps) {
  const ownedClientRef = useRef<WasmClient | null>(null);
  if (!wasmClient && !ownedClientRef.current) {
    ownedClientRef.current = createWorkerWasmClient();
  }
  const activeClient = wasmClient ?? (ownedClientRef.current as WasmClient);

  useEffect(() => {
    return () => {
      ownedClientRef.current?.dispose();
      ownedClientRef.current = null;
    };
  }, []);

  return (
    <ThemeProvider {...(initialTheme !== undefined ? { initialTheme } : {})}>
      <I18nProvider {...(initialLocale !== undefined ? { initialLocale } : {})}>
        <WebPortalShell
          client={activeClient}
          studioUrl={studioUrl}
          maxHandoffFragmentLength={maxHandoffFragmentLength}
          onDownloadFile={onDownloadFile}
          onOpenStudioUrl={onOpenStudioUrl}
        />
      </I18nProvider>
    </ThemeProvider>
  );
}
