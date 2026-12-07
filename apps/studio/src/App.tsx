import { useEffect, useMemo, useRef, useState } from "react";
import { CheckCircle2, Layers, Printer, ShieldAlert } from "lucide-react";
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
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  createWorkerWasmClient,
  isWasmCancelledError,
  type LabelAuditReport,
  type PreviewFrameResult,
  type SupportedDpi,
  type WasmClient,
} from "@zetik/wasm-client";

const STUDIO_DICTIONARY = {
  en: {
    subtitle: "100% client-side thermal label designer (air-gap ready)",
    previewTitle: "Live Thermal Quantification Preview",
    loading: "Rendering thermal bitmap...",
    dpiLabel: "Thermal Head DPI",
    layersCount: "{count} layers",
    overlaysCount: "{count} dot-space overlays",
    gradePrefix: "ISO Grade {grade}",
    auditError: "Engine error: {message}",
  },
  fr: {
    subtitle: "Concepteur d'etiquettes thermiques 100% local (compatible air-gap)",
    previewTitle: "Apercu de quantification thermique en direct",
    loading: "Rendu du bitmap thermique...",
    dpiLabel: "Resolution tete thermique",
    layersCount: "{count} calques",
    overlaysCount: "{count} zones de controle",
    gradePrefix: "ISO Grade {grade}",
    auditError: "Erreur moteur : {message}",
  },
} as const;

const DPI_OPTIONS: readonly SupportedDpi[] = [203, 300, 600];

export interface StudioAppProps {
  wasmClient?: WasmClient;
  initialLocale?: Locale;
  initialTheme?: ThemeMode;
}

function StudioShell({ client }: { client: WasmClient }) {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const [dpi, setDpi] = useState<SupportedDpi>(300);
  const [frame, setFrame] = useState<PreviewFrameResult | null>(null);
  const [audit, setAudit] = useState<LabelAuditReport | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  const docJson = useMemo(() => JSON.stringify(SAMPLE_LABEL_DOCUMENT), []);
  const dataJson = useMemo(() => JSON.stringify(SAMPLE_LABEL_DATA), []);

  useEffect(() => {
    let active = true;
    setErrorMessage(null);

    void Promise.all([
      client.renderPreview(docJson, dataJson, { dpi }),
      client.auditLabel(docJson, dataJson, { dpi }),
    ])
      .then(([nextFrame, nextAudit]) => {
        if (!active) {
          return;
        }
        setFrame(nextFrame);
        setAudit(nextAudit);
      })
      .catch((error: unknown) => {
        if (!active || isWasmCancelledError(error)) {
          return;
        }
        setErrorMessage(error instanceof Error ? error.message : String(error));
      });

    return () => {
      active = false;
    };
  }, [client, docJson, dataJson, dpi]);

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

  const gradeVariant =
    audit?.iso_grade === "A"
      ? "optical"
      : audit?.iso_grade === "F"
        ? "safety"
        : "amber";

  return (
    <div className="min-h-screen bg-[var(--surface-0)] text-[var(--text-primary)]">
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-5 py-3">
        <div className="flex items-center gap-3">
          <div className="flex h-8 w-8 items-center justify-center rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] text-white">
            <Printer className="h-4 w-4" strokeWidth={1.75} />
          </div>
          <div>
            <h1 className="text-sm font-semibold tracking-tight">Zetik Studio</h1>
            <p data-testid="studio-subtitle" className="text-xs text-[var(--text-muted)]">
              {t("subtitle")}
            </p>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {audit && (
            <Badge data-testid="studio-grade-badge" variant={gradeVariant}>
              {audit.iso_grade === "A" ? (
                <CheckCircle2 className="h-3.5 w-3.5" strokeWidth={1.75} />
              ) : (
                <ShieldAlert className="h-3.5 w-3.5" strokeWidth={1.75} />
              )}
              {t("gradePrefix", { grade: audit.iso_grade })}
            </Badge>
          )}
          <LanguageSwitcher />
          <ThemeToggle />
        </div>
      </header>

      <main className="mx-auto flex max-w-5xl flex-col gap-4 p-5">
        <SurfaceCard elevation={1} className="flex flex-col gap-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2">
              <Layers className="h-4 w-4 text-[var(--text-muted)]" strokeWidth={1.75} />
              <h2 className="text-sm font-semibold">{t("previewTitle")}</h2>
            </div>

            <div className="flex items-center gap-1.5" role="group" aria-label={t("dpiLabel")}>
              {DPI_OPTIONS.map((option) => (
                <Button
                  key={option}
                  size="sm"
                  variant={dpi === option ? "primary" : "secondary"}
                  onClick={() => setDpi(option)}
                >
                  <span className="font-mono">{option} DPI</span>
                </Button>
              ))}
            </div>
          </div>

          {errorMessage && (
            <div
              role="alert"
              className="rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-3 py-2 text-xs text-[var(--color-safety-red)]"
            >
              {t("auditError", { message: errorMessage })}
            </div>
          )}

          <div className="antigravity-surface-0 flex min-h-64 items-center justify-center p-6">
            {frame ? (
              <canvas
                ref={canvasRef}
                data-testid="studio-preview-canvas"
                className="antigravity-canvas-paper max-h-[380px] max-w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] shadow-xs"
                style={{ imageRendering: "pixelated" }}
              />
            ) : (
              <span className="font-mono text-xs text-[var(--text-muted)]">
                {t("loading")}
              </span>
            )}
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-[var(--text-secondary)]">
            <span data-testid="studio-frame-meta" className="font-mono">
              {frame ? `${frame.widthDots} × ${frame.heightDots} dots @ ${dpi} DPI` : "—"}
            </span>
            <span className="font-mono">
              {t("layersCount", { count: SAMPLE_LABEL_DOCUMENT.layers.length })} ·{" "}
              {t("overlaysCount", { count: frame?.overlays.length ?? 0 })}
            </span>
          </div>
        </SurfaceCard>
      </main>
    </div>
  );
}

/** Root Studio application component with injectable WasmClient for testing. */
export function StudioApp({ wasmClient, initialLocale, initialTheme }: StudioAppProps) {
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
        <StudioShell client={activeClient} />
      </I18nProvider>
    </ThemeProvider>
  );
}
