import { useEffect, useMemo, useRef, useState } from "react";
import { CheckCircle2, ScanBarcode, ShieldCheck, ShieldX } from "lucide-react";
import {
  Badge,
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
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  createWorkerWasmClient,
  isWasmCancelledError,
  type Gs1AuditReport,
  type PreviewFrameResult,
  type WasmClient,
} from "@zetik/wasm-client";

const PORTAL_DICTIONARY = {
  en: {
    subtitle: "Zero-cloud GS1 Sunrise 2027 Readiness & Thermal Verification",
    previewTitle: "Client-Side Wasm Thermal Preview",
    gs1Title: "GS1 String Readiness Check",
    compliant: "Sunrise 2027 Compliant",
    nonCompliant: "Non-Compliant",
    loading: "Running zetik-wasm audit...",
    elementsDetected: "{count} GS1 elements verified locally",
  },
  fr: {
    subtitle: "Verification locale GS1 Sunrise 2027 & quantification thermique",
    previewTitle: "Apercu thermique Wasm cote client",
    gs1Title: "Controle de conformite chaine GS1",
    compliant: "Conforme Sunrise 2027",
    nonCompliant: "Non conforme",
    loading: "Audit zetik-wasm en cours...",
    elementsDetected: "{count} elements GS1 verifies localement",
  },
} as const;

const SAMPLE_GS1_HRI = "(01)03456789012340(10)LOT2026A";

export interface WebPortalAppProps {
  wasmClient?: WasmClient;
  initialLocale?: Locale;
  initialTheme?: ThemeMode;
}

function WebPortalShell({ client }: { client: WasmClient }) {
  const { t } = useI18n(PORTAL_DICTIONARY);
  const [frame, setFrame] = useState<PreviewFrameResult | null>(null);
  const [gs1Report, setGs1Report] = useState<Gs1AuditReport | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  const docJson = useMemo(() => JSON.stringify(SAMPLE_LABEL_DOCUMENT), []);
  const dataJson = useMemo(() => JSON.stringify(SAMPLE_LABEL_DATA), []);

  useEffect(() => {
    let active = true;
    void Promise.all([
      client.renderPreview(docJson, dataJson, { dpi: 300 }),
      client.auditGs1String(SAMPLE_GS1_HRI, { regulatory_profile: "sunrise_2027" }),
    ])
      .then(([nextFrame, nextReport]) => {
        if (!active) {
          return;
        }
        setFrame(nextFrame);
        setGs1Report(nextReport);
      })
      .catch((error: unknown) => {
        if (!active || isWasmCancelledError(error)) {
          return;
        }
      });

    return () => {
      active = false;
    };
  }, [client, docJson, dataJson]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !frame) {
      return;
    }
    canvas.width = frame.widthDots;
    canvas.height = frame.heightDots;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      return;
    }
    const imageData = ctx.createImageData(frame.widthDots, frame.heightDots);
    imageData.data.set(frame.rgba);
    ctx.putImageData(imageData, 0, 0);
  }, [frame]);

  const isCompliant =
    gs1Report !== null &&
    gs1Report.syntax_errors.length === 0 &&
    (gs1Report.profile_result?.compliant ?? true);

  return (
    <div className="min-h-screen bg-[var(--surface-0)] text-[var(--text-primary)]">
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-5 py-3">
        <div className="flex items-center gap-3">
          <div className="flex h-8 w-8 items-center justify-center rounded-[var(--radius-inner)] bg-[var(--color-optical-green)] text-white">
            <ShieldCheck className="h-4 w-4" strokeWidth={1.75} />
          </div>
          <div>
            <h1 className="text-sm font-semibold tracking-tight">Zetik Web Portal</h1>
            <p className="text-xs text-[var(--text-muted)]">{t("subtitle")}</p>
          </div>
        </div>

        <div className="flex items-center gap-2">
          <LanguageSwitcher />
          <ThemeToggle />
        </div>
      </header>

      <main className="mx-auto grid max-w-5xl gap-4 p-5 md:grid-cols-2">
        <SurfaceCard elevation={1} className="flex flex-col gap-3">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <ScanBarcode className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
              <h2 className="text-sm font-semibold">{t("gs1Title")}</h2>
            </div>
            {gs1Report && (
              <Badge
                data-testid="portal-gs1-status"
                variant={isCompliant ? "optical" : "safety"}
              >
                {isCompliant ? (
                  <CheckCircle2 className="h-3.5 w-3.5" strokeWidth={1.75} />
                ) : (
                  <ShieldX className="h-3.5 w-3.5" strokeWidth={1.75} />
                )}
                {isCompliant ? t("compliant") : t("nonCompliant")}
              </Badge>
            )}
          </div>

          <code className="antigravity-surface-2 block px-3 py-2 text-xs">
            {SAMPLE_GS1_HRI}
          </code>

          <p className="font-mono text-xs text-[var(--text-secondary)]">
            {gs1Report
              ? t("elementsDetected", { count: gs1Report.elements.length })
              : t("loading")}
          </p>
        </SurfaceCard>

        <SurfaceCard elevation={1} className="flex flex-col gap-3">
          <h2 className="text-sm font-semibold">{t("previewTitle")}</h2>
          <div className="antigravity-surface-0 flex min-h-48 items-center justify-center p-4">
            {frame ? (
              <canvas
                ref={canvasRef}
                data-testid="portal-preview-canvas"
                className="antigravity-canvas-paper max-h-[240px] max-w-full rounded-[var(--radius-control)] border border-[var(--border-strong)]"
                style={{ imageRendering: "pixelated" }}
              />
            ) : (
              <span className="font-mono text-xs text-[var(--text-muted)]">
                {t("loading")}
              </span>
            )}
          </div>
          <span data-testid="portal-frame-meta" className="font-mono text-xs text-[var(--text-secondary)]">
            {frame ? `${frame.widthDots} × ${frame.heightDots} dots @ 300 DPI` : "—"}
          </span>
        </SurfaceCard>
      </main>
    </div>
  );
}

/** Root Web Portal application component with injectable WasmClient for testing. */
export function WebPortalApp({
  wasmClient,
  initialLocale,
  initialTheme,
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
        <WebPortalShell client={activeClient} />
      </I18nProvider>
    </ThemeProvider>
  );
}
