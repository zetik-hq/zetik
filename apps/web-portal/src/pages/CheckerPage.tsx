import { useCallback, useEffect, useRef, useState, type ChangeEvent, type DragEvent } from "react";
import {
  AlertTriangle,
  ArrowLeftRight,
  ArrowUpRight,
  BatteryCharging,
  CheckCircle2,
  Code2,
  Download,
  Eye,
  FileCode2,
  FileDown,
  FileText,
  Image as ImageIcon,
  QrCode,
  ScanBarcode,
  ShieldAlert,
  ShieldX,
  Upload,
} from "lucide-react";
import { Badge, Button, SurfaceCard, useI18n } from "@zetik/ui";
import { isWasmCancelledError, type SupportedDpi } from "@zetik/wasm-client";
import {
  ImageDecodeError,
  createImageDecodeClient,
  type DecodedSymbol,
} from "@zetik/wasm-client/decode";
import { RouteHero } from "../components/RouteHero.js";
import { ImagePanel, ImageStatus, type ImageState } from "../checker/ImagePanel.js";
import { ThermalCanvas } from "../checker/ThermalCanvas.js";
import { runReadinessAudit, type ReadinessAuditResult } from "../checker/audit-engine.js";
import { primarySymbolIndex, symbolToCheckerInput } from "../checker/decoded-symbol.js";
import { CHECKER_DICTIONARY } from "../checker/i18n.js";
import { parseCheckerInput, type ParsedCheckerInput } from "../checker/input-parser.js";
import { generateAuditReportPdf } from "../checker/pdf-report.js";
import { CHECKER_SAMPLE_PRESETS, DEFAULT_CHECKER_INPUT } from "../checker/samples.js";
import { PortalLink } from "../router.js";
import { gradeBadgeVariant, handoffDocumentToStudio } from "../shared/studio-handoff.js";
import type { PortalPageProps } from "./types.js";

const INPUT_MODES = [
  { id: "file", labelKey: "modeFileTab", Icon: FileCode2 },
  { id: "gs1", labelKey: "modeGs1Tab", Icon: ArrowLeftRight },
  { id: "image", labelKey: "modeImageTab", Icon: ImageIcon },
] as const;

type CheckerInputMode = (typeof INPUT_MODES)[number]["id"];

/** Some systems report no MIME type for a dropped file, so the extension counts too. */
function isImageFile(file: File): boolean {
  return file.type.startsWith("image/") || /\.(?:png|jpe?g|webp)$/i.test(file.name);
}

function isTextField(target: EventTarget | null): boolean {
  return target instanceof HTMLTextAreaElement || target instanceof HTMLInputElement;
}

/**
 * GS1 & Sunrise 2027 Readiness Checker page (`/checker`, `/fr/checker`).
 * Exposes three input modes (`.zpl`/`.tspl` file upload, raw GS1 / Digital Link / Zetik IR
 * text, and barcodes read from an image) with the 5-point browser-local audit,
 * dark matte optical chamber (203/300/600 DPI), PDF export, and `#ir=` Studio handoff.
 */
export function CheckerPage({
  client,
  imageDecoder,
  studioUrl,
  maxHandoffFragmentLength,
  referenceDate,
  onDownloadFile,
  onOpenStudioUrl,
}: PortalPageProps) {
  const { locale, t } = useI18n(CHECKER_DICTIONARY);

  const [inputMode, setInputMode] = useState<CheckerInputMode>("gs1");
  const [inputText, setInputText] = useState<string>(DEFAULT_CHECKER_INPUT);
  const [sourceName, setSourceName] = useState<string | undefined>(undefined);
  const [activeDpi, setActiveDpi] = useState<SupportedDpi>(300);
  const [auditResult, setAuditResult] = useState<ReadinessAuditResult | null>(null);
  const [isAuditing, setIsAuditing] = useState<boolean>(false);
  const [auditError, setAuditError] = useState<string | null>(null);
  const [isGeneratingPdf, setIsGeneratingPdf] = useState<boolean>(false);
  const [handoffFallbackActive, setHandoffFallbackActive] = useState<boolean>(false);
  const [isDragging, setIsDragging] = useState<boolean>(false);

  const [imageState, setImageState] = useState<ImageState>({ status: "idle" });
  // Creating the client fetches nothing: the decoder loads with the first valid image.
  const [decoder] = useState(() => imageDecoder ?? createImageDecodeClient());

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const runCounterRef = useRef<number>(0);

  const runAudit = useCallback(
    async (readInput: () => ParsedCheckerInput) => {
      const runId = ++runCounterRef.current;
      setIsAuditing(true);
      setAuditError(null);
      setHandoffFallbackActive(false);

      try {
        const parsed = readInput();
        const result = await runReadinessAudit(
          client,
          parsed,
          referenceDate,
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
    [client, referenceDate],
  );

  const executeAudit = useCallback(
    (rawText: string, fileName?: string) => {
      decoder.cancel();
      setImageState({ status: "idle" });
      return runAudit(() => parseCheckerInput(rawText, fileName));
    },
    [decoder, runAudit],
  );

  const auditSymbol = useCallback(
    (fileName: string, symbols: DecodedSymbol[], selected: number) => {
      const symbol = symbols[selected];
      if (!symbol) {
        return;
      }
      setImageState({ status: "decoded", fileName, symbols, selected });
      // The previous result describes another barcode than the selected one.
      setAuditResult(null);
      void runAudit(() => symbolToCheckerInput(symbol, fileName));
    },
    [runAudit],
  );

  const handleImageLoad = useCallback(
    async (file: File) => {
      runCounterRef.current += 1;
      setIsAuditing(false);
      setAuditError(null);
      setAuditResult(null);
      setInputMode("image");
      setImageState({ status: "reading" });
      try {
        const symbols = await decoder.decode(file);
        if (symbols.length === 0) {
          setImageState({ status: "failed", reason: "nothing_found" });
          return;
        }
        auditSymbol(file.name, symbols, primarySymbolIndex(symbols));
      } catch (error: unknown) {
        if (isWasmCancelledError(error)) {
          return;
        }
        setImageState({
          status: "failed",
          reason: error instanceof ImageDecodeError ? error.code : "decoder_failed",
        });
      }
    },
    [auditSymbol, decoder],
  );

  useEffect(() => () => decoder.cancel(), [decoder]);

  useEffect(() => {
    const handlePaste = (event: ClipboardEvent) => {
      const image = Array.from(event.clipboardData?.files ?? []).find(isImageFile);
      // Office apps put a picture of the copied text next to the text itself.
      const pastesText =
        isTextField(event.target) && event.clipboardData?.types.includes("text/plain");
      if (image && !pastesText) {
        event.preventDefault();
        void handleImageLoad(image);
      }
    };
    window.addEventListener("paste", handlePaste);
    return () => window.removeEventListener("paste", handlePaste);
  }, [handleImageLoad]);

  // Run initial audit on mount with the default sample GS1 payload.
  useEffect(() => {
    void executeAudit(DEFAULT_CHECKER_INPUT);
  }, [executeAudit]);

  const handleFileLoad = useCallback(
    async (file: File) => {
      // The last input wins: this file drops the work in progress, and a later input drops it.
      const runId = ++runCounterRef.current;
      setIsAuditing(false);
      decoder.cancel();
      setImageState({ status: "idle" });
      const text = await file.text();
      if (runCounterRef.current !== runId) {
        return;
      }
      setInputMode("file");
      setInputText(text);
      setSourceName(file.name);
      void executeAudit(text, file.name);
    },
    [decoder, executeAudit],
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
    if (!file) {
      return;
    }
    // The Image tab also takes unknown types, to explain why they cannot be read.
    const isPrintFile = /\.(?:zpl|tspl|json|txt)$/i.test(file.name);
    if (isImageFile(file) || (inputMode === "image" && !isPrintFile)) {
      void handleImageLoad(file);
    } else {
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
    const outcome = await handoffDocumentToStudio({
      document: auditResult.document,
      sampleData: auditResult.data,
      ...(auditResult.parsed.sourceName ? { name: auditResult.parsed.sourceName } : {}),
      fallbackFileName: "zetik-audited-label.zetik.json",
      studioUrl,
      maxHandoffFragmentLength,
      onOpenStudioUrl,
      onDownloadFile,
    });
    setHandoffFallbackActive(outcome.usedFallbackDownload);
  };

  const gs1Report = auditResult?.gs1Report ?? null;
  const gs1Compliant = gs1Report !== null && gs1Report.syntax_errors.length === 0;
  const sunriseReadiness = auditResult?.sunrise2027.readiness ?? null;

  const activeDpiSnapshot =
    auditResult?.multiDpi.find((s) => s.dpi === activeDpi) ?? auditResult?.multiDpi[1] ?? null;

  const activeAlertCount = auditResult
    ? [
        gs1Report !== null && !gs1Compliant,
        auditResult.multiDpi.some((snap) => {
          const firstBar = snap.audit.barcodes[0];
          return snap.audit.iso_grade === "F" || (firstBar !== undefined && !firstBar.quiet_zone_valid);
        }),
        auditResult.regulatory.inco1169.hasIncoLayers && !auditResult.regulatory.inco1169.compliant,
      ].filter(Boolean).length
    : 0;

  return (
    <div data-testid="checker-page" className="flex flex-col gap-5">
      <RouteHero
        testId="checker-hero"
        eyebrow={t("heroEyebrow")}
        title={t("brandTitle")}
        subtitle={t("brandSubtitle")}
      />

      {/* Unified input surface with the three input modes */}
      <SurfaceCard elevation={1} className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div
            role="tablist"
            aria-label={t("inputSectionTitle")}
            className="grid w-full grid-cols-[1fr_1fr_auto] rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-1 sm:w-auto sm:min-w-[520px]"
          >
            {INPUT_MODES.map(({ id, labelKey, Icon }) => (
              <button
                key={id}
                type="button"
                role="tab"
                id={`checker-mode-${id}`}
                data-testid={`checker-mode-${id}`}
                aria-selected={inputMode === id}
                aria-controls="checker-input-panel"
                onClick={() => setInputMode(id)}
                className={`zetik-transition-fast inline-flex min-h-[44px] cursor-pointer items-center justify-center gap-2 rounded-[var(--radius-control)] border-b-2 px-3 text-xs font-semibold sm:min-h-[34px] ${
                  inputMode === id
                    ? "border-b-[var(--color-thermal-orange)] bg-[var(--surface-1)] text-[var(--text-primary)]"
                    : "border-b-transparent text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                <Icon aria-hidden="true" className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
                <span>{t(labelKey)}</span>
              </button>
            ))}
          </div>

          {auditResult && (
            <Badge variant="neutral" data-testid="detected-format-badge">
              {t("detectedFormat")}: {auditResult.parsed.kind.toUpperCase()}
            </Badge>
          )}
        </div>

        <div
          id="checker-input-panel"
          role="tabpanel"
          aria-labelledby={`checker-mode-${inputMode}`}
          onDragOver={(e) => {
            e.preventDefault();
            setIsDragging(true);
          }}
          onDragLeave={() => setIsDragging(false)}
          onDrop={handleDrop}
          className={`zetik-transition-fast flex flex-col gap-3 rounded-[var(--radius-inner)] border border-dashed p-3.5 ${
            isDragging
              ? "border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/10"
              : "border-[var(--border-strong)] bg-[var(--surface-0)]"
          }`}
        >
          {inputMode === "image" ? (
            <ImagePanel
              state={imageState}
              onPick={(file) => void handleImageLoad(file)}
              onSelect={(index) => {
                if (imageState.status === "decoded") {
                  auditSymbol(imageState.fileName, imageState.symbols, index);
                }
              }}
            />
          ) : (
            <>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <label
                  className={`zetik-transition-fast inline-flex min-h-[44px] cursor-pointer items-center gap-2 rounded-[var(--radius-control)] border bg-[var(--surface-1)] px-3 text-xs font-medium sm:min-h-[32px] ${
                    inputMode === "file"
                      ? "border-[var(--color-thermal-orange)] text-[var(--text-primary)]"
                      : "border-[var(--border-subtle)] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  <Upload
                    aria-hidden="true"
                    className="h-3.5 w-3.5 shrink-0 text-[var(--color-thermal-orange-text)]"
                    strokeWidth={1.75}
                  />
                  <span>{sourceName ? sourceName : t("dropzoneLabel")}</span>
                  <input
                    ref={fileInputRef}
                    data-testid="checker-file-input"
                    type="file"
                    accept=".zpl,.tspl,.json,.txt,.zetik.json"
                    onChange={handleFileChange}
                    className="sr-only"
                  />
                </label>
                <p className="text-xs text-[var(--text-muted)]">{t("inputSectionHint")}</p>
              </div>

              <textarea
                data-testid="checker-input-textarea"
                aria-label={t("inputSectionTitle")}
                value={inputText}
                onChange={(e) => {
                  setInputText(e.target.value);
                  setSourceName(undefined);
                }}
                rows={4}
                spellCheck={false}
                className="w-full resize-y rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3 font-mono text-xs text-[var(--text-primary)] focus:border-[var(--focus-ring)]"
              />

              <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border-subtle)] pt-3">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="mr-1 text-xs text-[var(--text-muted)]">
                    {t("samplePresets")}:
                  </span>
                  {CHECKER_SAMPLE_PRESETS.map((preset) => (
                    <Button
                      key={preset.id}
                      type="button"
                      size="sm"
                      variant="secondary"
                      data-testid={`preset-${preset.id}`}
                      className="min-h-[44px] sm:min-h-[30px]"
                      onClick={() => {
                        setInputMode(preset.id === "zpl" || preset.id === "tspl" ? "file" : "gs1");
                        setInputText(preset.content);
                        setSourceName(preset.fileName);
                        void executeAudit(preset.content, preset.fileName);
                      }}
                    >
                      {preset.label}
                    </Button>
                  ))}
                </div>

                <Button
                  type="button"
                  variant="primary"
                  size="sm"
                  data-testid="checker-run-button"
                  className="zetik-transition-fast zetik-press min-h-[44px] sm:min-h-[34px]"
                  disabled={inputText.trim().length === 0}
                  onClick={() => void executeAudit(inputText, sourceName)}
                >
                  <ScanBarcode aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                  {isAuditing ? t("auditing") : t("runAudit")}
                </Button>
              </div>
            </>
          )}
        </div>

        <ImageStatus state={imageState} />

        {auditError && (
          <div
            role="alert"
            className="rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-3 py-2 text-xs text-[var(--color-safety-red-text)]"
          >
            {t("auditError", { message: auditError })}
          </div>
        )}

        {auditResult?.parsed.isPartialExtraction && (
          <div
            data-testid="partial-extraction-notice"
            className="flex items-start gap-2.5 rounded-[var(--radius-inner)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 px-3 py-2.5 text-xs"
          >
            <AlertTriangle
              aria-hidden="true"
              className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-amber-text)]"
              strokeWidth={1.75}
            />
            <div>
              <p className="font-semibold text-[var(--color-amber-text)]">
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

      {/* Main 2-column Diagnostic Checklist + Optical Chamber */}
      {auditResult && (
        <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.08fr)]">
          {/* Left Column: 5-Point Normative Diagnostic Checklist */}
          <SurfaceCard elevation={1} className="flex flex-col gap-3">
            <div className="flex flex-wrap items-start justify-between gap-2 border-b border-[var(--border-subtle)] pb-3">
              <div className="flex flex-col gap-1">
                <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                  {t("diagnosticTitle")}
                </h2>
                <Badge variant={activeAlertCount > 0 ? "safety" : "optical"}>
                  {activeAlertCount > 0 ? (
                    <ShieldX aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                  ) : (
                    <CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                  )}
                  {activeAlertCount > 0
                    ? t("diagnosticAlertCount", { count: activeAlertCount })
                    : t("diagnosticAllClear")}
                </Badge>
              </div>

              <Button
                type="button"
                variant="secondary"
                size="sm"
                data-testid="download-pdf-button"
                className="min-h-[44px] max-w-full whitespace-normal text-center leading-tight sm:min-h-[32px] sm:whitespace-nowrap"
                disabled={isGeneratingPdf}
                onClick={() => void handleDownloadPdf()}
              >
                <FileDown aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                {isGeneratingPdf ? t("generatingPdf") : t("downloadPdf")}
              </Button>
            </div>

            {/* Point 1: GS1 Syntax & Modulo-10 */}
            <div className="flex flex-col gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <Code2
                    aria-hidden="true"
                    className="h-4 w-4 shrink-0 text-[var(--text-muted)]"
                    strokeWidth={1.75}
                  />
                  <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                    {t("section1Title")}
                  </h3>
                </div>
                {gs1Report && (
                  <Badge
                    data-testid="portal-gs1-status"
                    variant={gs1Compliant ? "optical" : "safety"}
                  >
                    {gs1Compliant ? (
                      <CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                    ) : (
                      <ShieldX aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                    )}
                    {gs1Compliant ? t("compliant") : t("nonCompliant")}
                  </Badge>
                )}
              </div>

              {gs1Report ? (
                <>
                  {auditResult?.parsed.kind === "gtin" && (
                    <p
                      data-testid="typed-gtin-note"
                      className="text-xs text-[var(--text-secondary)]"
                    >
                      {t("typedGtinNote")}
                    </p>
                  )}
                  {gs1Report.elements.length > 0 && (
                    <div className="overflow-x-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)]">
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
                              <td className="break-all px-2.5 py-1.5">{el.value}</td>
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
                          className="rounded-[var(--radius-control)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-2.5 py-1.5 font-mono text-xs text-[var(--color-safety-red-text)]"
                        >
                          {err.message}
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <p className="text-xs text-[var(--color-optical-text)]">{t("syntaxPass")}</p>
                  )}
                </>
              ) : (
                <p className="text-xs text-[var(--text-muted)]">{t("noGs1Found")}</p>
              )}
            </div>

            {/* Point 2: FNC1 Separators */}
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
              <div className="flex items-center gap-2">
                <ArrowLeftRight
                  aria-hidden="true"
                  className="h-4 w-4 shrink-0 text-[var(--text-muted)]"
                  strokeWidth={1.75}
                />
                <div>
                  <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                    {t("sectionFnc1Title")}
                  </h3>
                  <p className="font-mono text-[11px] text-[var(--text-secondary)]">
                    {auditResult.fnc1Status.hasFnc1Separator
                      ? t("fnc1Detected", { count: auditResult.fnc1Status.fnc1Count })
                      : t("fnc1NotRequired")}
                  </p>
                </div>
              </div>
              <Badge variant={auditResult.fnc1Status.hasFnc1Separator ? "optical" : "neutral"}>
                {auditResult.fnc1Status.hasFnc1Separator ? "FNC1 OK" : "INFO"}
              </Badge>
            </div>

            {/* Point 3: GS1 Sunrise 2027 URI & Canonical String */}
            <div className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <QrCode
                    aria-hidden="true"
                    className="h-4 w-4 shrink-0 text-[var(--text-muted)]"
                    strokeWidth={1.75}
                  />
                  <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                    {t("section3Title")}
                  </h3>
                </div>
                {sunriseReadiness && (
                  <Badge
                    data-testid="sunrise-status"
                    variant={sunriseReadiness.ready ? "optical" : "amber"}
                  >
                    {t(sunriseReadiness.ready ? "sunriseReady" : "sunriseNotReady")}
                  </Badge>
                )}
              </div>

              {sunriseReadiness && !sunriseReadiness.ready && (
                <div className="flex flex-col gap-1">
                  <p className="text-xs text-[var(--text-secondary)]">{t("sunriseNotReadyHint")}</p>
                  <ul
                    data-testid="sunrise-violations"
                    className="flex flex-col gap-0.5 font-mono text-[11px] text-[var(--color-amber-text)]"
                  >
                    {sunriseReadiness.violations.map((violation, idx) => (
                      <li key={idx}>• {violation}</li>
                    ))}
                  </ul>
                </div>
              )}

              {auditResult.sunrise2027.digitalLinkUri ? (
                <>
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-[var(--text-muted)]">
                      {t("digitalLinkUriLabel")}
                    </span>
                    <code
                      data-testid="sunrise-digital-link"
                      className="block break-all rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-[11px] text-[var(--text-primary)]"
                    >
                      {auditResult.sunrise2027.digitalLinkUri}
                    </code>
                  </div>
                  {auditResult.sunrise2027.canonicalRawWithFnc1 && (
                    <div className="flex flex-col gap-1">
                      <span className="text-[11px] text-[var(--text-muted)]">
                        {t("canonicalFnc1Label")}
                      </span>
                      <code className="block break-all rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-[11px] text-[var(--text-secondary)]">
                        {auditResult.sunrise2027.canonicalRawWithFnc1}
                      </code>
                    </div>
                  )}
                </>
              ) : (
                <p className="text-xs text-[var(--text-muted)]">{t("sunriseUnavailable")}</p>
              )}
            </div>

            {/* Point 4: Regulatory Pre-Checks (EU Battery DPP & EU INCO 1169/2011) */}
            <div className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3">
              <div className="flex items-center gap-2">
                <ShieldAlert
                  aria-hidden="true"
                  className="h-4 w-4 shrink-0 text-[var(--text-muted)]"
                  strokeWidth={1.75}
                />
                <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                  {t("section4Title")}
                </h3>
              </div>

              <div
                data-testid="regulatory-battery"
                className="flex flex-col gap-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
                    <BatteryCharging
                      aria-hidden="true"
                      className="h-3.5 w-3.5 text-[var(--text-muted)]"
                      strokeWidth={1.75}
                    />
                    {t("batteryTitle")}
                  </span>
                  <Badge
                    variant={auditResult.regulatory.batteryPassport.compliant ? "optical" : "amber"}
                  >
                    {auditResult.regulatory.batteryPassport.compliant
                      ? t("batteryReady")
                      : t("batteryIncomplete")}
                  </Badge>
                </div>
                <p className="text-[11px] text-[var(--text-muted)]">{t("batteryHint")}</p>
                {auditResult.regulatory.batteryPassport.violations.length > 0 && (
                  <ul className="mt-1 flex flex-col gap-0.5 font-mono text-[11px] text-[var(--color-amber-text)]">
                    {auditResult.regulatory.batteryPassport.violations.map((v, idx) => (
                      <li key={idx}>• {v}</li>
                    ))}
                  </ul>
                )}
              </div>

              <div
                data-testid="regulatory-inco"
                className="flex flex-col gap-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
                    <FileText
                      aria-hidden="true"
                      className="h-3.5 w-3.5 text-[var(--text-muted)]"
                      strokeWidth={1.75}
                    />
                    {t("incoTitle")}
                  </span>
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
                  <p className="text-[11px] text-[var(--text-muted)]">{t("incoNotPresent")}</p>
                ) : auditResult.regulatory.inco1169.violations.length > 0 ? (
                  <ul className="mt-1 flex flex-col gap-0.5 font-mono text-[11px] text-[var(--color-safety-red-text)]">
                    {auditResult.regulatory.inco1169.violations.map((v, idx) => (
                      <li key={idx}>• {v}</li>
                    ))}
                  </ul>
                ) : null}
              </div>
            </div>

            {/* Point 5: Client-Side PDF Summary Note */}
            <div className="mt-auto rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2.5">
              <p className="text-xs font-semibold text-[var(--text-primary)]">
                {t("section5Title")}
              </p>
              <p className="text-[11px] text-[var(--text-secondary)]">{t("section5Body")}</p>
            </div>
          </SurfaceCard>

          {/* Right Column: Dark Matte Optical Simulation & Sunrise 2027 Chamber */}
          <section
            data-theme="dark"
            aria-label={t("opticalPaneTitle")}
            className="flex flex-col gap-3 rounded-[var(--radius-outer)] border border-[#25282d] bg-[#090a0b] p-4 text-[#f4f5f6] sm:p-5"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Eye aria-hidden="true" className="h-4 w-4 text-[#f97316]" strokeWidth={1.75} />
                <h2 className="text-sm font-semibold text-[#f4f5f6]">{t("opticalPaneTitle")}</h2>
              </div>
              <span data-testid="portal-frame-meta" className="font-mono text-[11px] text-[#9ca3af]">
                {activeDpiSnapshot?.preview
                  ? `${activeDpiSnapshot.preview.widthDots} × ${activeDpiSnapshot.preview.heightDots} dots @ ${activeDpiSnapshot.dpi} DPI`
                  : `${activeDpi} DPI`}
              </span>
            </div>

            <div aria-hidden="true" className="zetik-ruler-h w-full opacity-80" />

            {/* Multi-DPI Selector Cards (203 / 300 / 600 DPI) */}
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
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
                    aria-pressed={isSelected}
                    onClick={() => setActiveDpi(snap.dpi)}
                    className={`zetik-transition-fast zetik-press flex min-h-[44px] cursor-pointer flex-col gap-1 rounded-[var(--radius-inner)] border p-2.5 text-left ${
                      hasFailure
                        ? "border-[#ef4444]/70 bg-[#ef4444]/12"
                        : isSelected
                          ? "border-[#f97316] bg-[#1b1d20]"
                          : "border-[#25282d] bg-[#141517] hover:border-[#363b42]"
                    }`}
                  >
                    <div className="flex items-center justify-between gap-1">
                      <span
                        className={`rounded px-1.5 py-0.5 font-mono text-[11px] font-semibold ${
                          isSelected
                            ? "bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)]"
                            : "text-[#f4f5f6]"
                        }`}
                      >
                        {snap.dpi} DPI
                      </span>
                      <Badge variant={gradeBadgeVariant(snap.audit.iso_grade)}>
                        {snap.audit.iso_grade}
                      </Badge>
                    </div>
                    <span className="font-mono text-[11px] text-[#9ca3af]">
                      {t("dotPitch")}: {(snap.audit.dot_pitch_nm / 1000).toFixed(1)} µm
                    </span>
                    {firstBar && (
                      <>
                        <span className="font-mono text-[11px] text-[#c8ccd2]">
                          {t("moduleDots")}: {firstBar.module_dots} dots
                        </span>
                        <span className="font-mono text-[11px] text-[#c8ccd2]">
                          {t("jitter")}: {(firstBar.jitter_nm / 1000).toFixed(1)} µm
                        </span>
                        <span
                          className={`font-mono text-[11px] font-medium ${
                            firstBar.quiet_zone_valid ? "text-[#34d399]" : "text-[#f87171]"
                          }`}
                        >
                          {firstBar.quiet_zone_valid ? t("quietZoneOk") : t("quietZoneFail")}
                        </span>
                        {firstBar.promoted_to_ceil && (
                          <span className="font-mono text-[10px] text-[#fbbf24]">
                            {t("promotedWarning")}
                          </span>
                        )}
                      </>
                    )}
                  </button>
                );
              })}
            </div>

            {/* Primary 1-Bit Thermal Paper Preview */}
            <div className="flex min-h-48 flex-col items-center justify-center gap-2 rounded-[var(--radius-inner)] border border-[#25282d] bg-[#121315] p-4">
              <span className="self-start font-mono text-[11px] text-[#9ca3af]">
                {t("thermalPreviewTitle")}
              </span>
              {activeDpiSnapshot?.preview ? (
                <div
                  key={activeDpiSnapshot.dpi}
                  className="zetik-crossfade max-w-full rounded-[var(--radius-control)] border border-[#363b42] bg-white p-2"
                >
                  <ThermalCanvas
                    frame={activeDpiSnapshot.preview}
                    testId="portal-preview-canvas"
                    className="antigravity-canvas-paper block max-h-[220px] max-w-full"
                  />
                </div>
              ) : (
                <p className="font-mono text-xs text-[#f87171]">
                  {activeDpiSnapshot?.audit.render_error ?? "Render overflow at this DPI"}
                </p>
              )}
            </div>

            {/* Sunrise 2027 2D Symbols inside Optical Chamber */}
            {auditResult.sunrise2027.digitalLinkUri && (
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="flex flex-col items-center gap-2 rounded-[var(--radius-inner)] border border-[#25282d] bg-[#141517] p-3">
                  <span className="font-mono text-[11px] text-[#c8ccd2]">
                    {t("dataMatrixLabel")}
                  </span>
                  {auditResult.sunrise2027.dataMatrixPreview ? (
                    <div className="rounded-[var(--radius-control)] border border-[#363b42] bg-white p-1.5">
                      <ThermalCanvas
                        frame={auditResult.sunrise2027.dataMatrixPreview}
                        testId="sunrise-datamatrix-canvas"
                        className="antigravity-canvas-paper block h-28 w-28"
                      />
                    </div>
                  ) : (
                    <span className="font-mono text-xs text-[#9ca3af]">—</span>
                  )}
                </div>

                <div className="flex flex-col items-center gap-2 rounded-[var(--radius-inner)] border border-[#25282d] bg-[#141517] p-3">
                  <span className="font-mono text-[11px] text-[#c8ccd2]">
                    {t("digitalLinkQrLabel")}
                  </span>
                  {auditResult.sunrise2027.digitalLinkQrPreview ? (
                    <div className="rounded-[var(--radius-control)] border border-[#363b42] bg-white p-1.5">
                      <ThermalCanvas
                        frame={auditResult.sunrise2027.digitalLinkQrPreview}
                        testId="sunrise-qr-canvas"
                        className="antigravity-canvas-paper block h-28 w-28"
                      />
                    </div>
                  ) : (
                    <span className="font-mono text-xs text-[#9ca3af]">—</span>
                  )}
                </div>
              </div>
            )}
          </section>
        </div>
      )}

      {/* Zero-Cloud Thermal Orange Studio Handoff Card */}
      {auditResult && (
        <SurfaceCard
          elevation={2}
          className="flex flex-col gap-3 border-l-2 border-l-[var(--color-thermal-orange)]"
        >
          <div className="flex flex-wrap items-center justify-between gap-4">
            <div className="max-w-xl">
              <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                {t("handoffTitle")}
              </h2>
              <p className="text-xs text-[var(--text-secondary)]">{t("handoffBody")}</p>
            </div>

            <div className="flex flex-wrap items-center gap-2.5">
              <Button
                type="button"
                variant="primary"
                size="md"
                data-testid="studio-handoff-button"
                className="zetik-transition-fast zetik-press min-h-[44px] w-full max-w-full whitespace-normal py-2.5 text-center leading-tight sm:w-auto sm:whitespace-nowrap"
                onClick={() => void handleStudioHandoff()}
              >
                {t("openInStudio")}
                <ArrowUpRight aria-hidden="true" className="h-4 w-4" strokeWidth={1.75} />
              </Button>

              <PortalLink
                to="downloads"
                className="zetik-transition-fast inline-flex min-h-[44px] items-center justify-center gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-4 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
              >
                <Download aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                {t("downloadCommunity")}
              </PortalLink>
            </div>
          </div>

          {handoffFallbackActive && (
            <div
              data-testid="handoff-fallback-notice"
              className="rounded-[var(--radius-inner)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 px-3 py-2 text-xs text-[var(--color-amber-text)]"
            >
              {t("handoffFallbackNotice")}
            </div>
          )}
        </SurfaceCard>
      )}

      {/* 3-Column Trust Strip */}
      <div className="grid gap-3 sm:grid-cols-3">
        {[
          { title: t("trustStrip1Title"), body: t("trustStrip1Body") },
          { title: t("trustStrip2Title"), body: t("trustStrip2Body") },
          { title: t("trustStrip3Title"), body: t("trustStrip3Body") },
        ].map((item) => (
          <div
            key={item.title}
            className="flex flex-col gap-0.5 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-4 py-3"
          >
            <span className="text-xs font-semibold text-[var(--text-primary)]">{item.title}</span>
            <span className="text-[11px] text-[var(--text-muted)]">{item.body}</span>
          </div>
        ))}
      </div>
    </div>
  );
}
