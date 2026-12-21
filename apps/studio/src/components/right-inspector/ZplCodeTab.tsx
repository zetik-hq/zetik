import { useEffect, useMemo, useRef, useState } from "react";
import { Check, Copy, ShieldAlert } from "lucide-react";
import { Badge, Button, useI18n } from "@zetik/ui";
import { isWasmCancelledError, type WasmClient } from "@zetik/wasm-client";
import { STUDIO_DICTIONARY } from "../../i18n/studio-dictionary.js";
import { buildCompileOptions, createDefaultExportForm } from "../../lib/exporters.js";
import { serializeCanonicalZetikJson } from "../../lib/zetik-file.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";

export interface ZplCodeTabProps {
  client?: WasmClient;
  /** Optional ISO date (`YYYY-MM-DD`) forwarded to compilation for deterministic output. */
  referenceDate?: string;
}

interface CompiledZplState {
  code: string;
  byteLength: number;
  elapsedMs: string;
  error: string | null;
}

const EMPTY_STATE: CompiledZplState = {
  code: "",
  byteLength: 0,
  elapsedMs: "0.0",
  error: null,
};

/**
 * Live local ZPL II compilation tab powered by `zetik-wasm`.
 * Mounts lazily when selected so drag gestures and Inspector edits never compile needlessly.
 */
export function ZplCodeTab({ client, referenceDate }: ZplCodeTabProps) {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const document = useStudioStore((s) => s.document);
  const sampleData = useStudioStore((s) => s.sampleData);
  const dpi = useStudioStore((s) => s.dpi);
  const isGestureActive = useStudioStore((s) => s.gestureBaseDocument !== null);

  const docJson = useMemo(() => serializeCanonicalZetikJson(document), [document]);
  const dataJson = useMemo(() => JSON.stringify(sampleData), [sampleData]);

  const [compiled, setCompiled] = useState<CompiledZplState>(EMPTY_STATE);
  const [isCompiling, setIsCompiling] = useState(false);
  const [copied, setCopied] = useState(false);
  const [copyError, setCopyError] = useState<string | null>(null);

  const seqRef = useRef(0);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    if (!client) {
      return;
    }
    if (isGestureActive && dpi === 600) {
      return;
    }

    let cancelled = false;
    const seq = ++seqRef.current;
    const startedAt = performance.now();
    const options = {
      ...buildCompileOptions(createDefaultExportForm(dpi)),
      reference_date: referenceDate ?? new Date().toISOString().slice(0, 10),
      holiday_country: "FR",
    };

    setIsCompiling(true);
    void client.compile(docJson, dataJson, options).then(
      (bytes) => {
        if (cancelled || seq !== seqRef.current) {
          return;
        }
        const elapsedMs = Math.max(0, performance.now() - startedAt).toFixed(1);
        const code = new TextDecoder("utf-8").decode(bytes);
        setCompiled({
          code,
          byteLength: bytes.byteLength,
          elapsedMs,
          error: null,
        });
        setIsCompiling(false);
      },
      (err: unknown) => {
        if (cancelled || seq !== seqRef.current || isWasmCancelledError(err)) {
          return;
        }
        const message = err instanceof Error ? err.message : String(err);
        setCompiled((prev) => ({
          ...prev,
          error: message,
        }));
        setIsCompiling(false);
      },
    );

    return () => {
      cancelled = true;
    };
  }, [client, docJson, dataJson, dpi, isGestureActive, referenceDate]);

  const handleCopy = async () => {
    if (!compiled.code) {
      return;
    }
    setCopyError(null);
    if (typeof navigator === "undefined" || !navigator.clipboard?.writeText) {
      setCopied(false);
      setCopyError(t("zplCopyError"));
      return;
    }
    try {
      await navigator.clipboard.writeText(compiled.code);
      setCopied(true);
      if (copyTimerRef.current !== null) {
        clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = setTimeout(() => {
        setCopied(false);
        copyTimerRef.current = null;
      }, 1_800);
    } catch {
      setCopied(false);
      setCopyError(t("zplCopyError"));
    }
  };

  if (!client) {
    return (
      <div className="flex flex-1 flex-col p-3 text-xs text-[var(--text-muted)]">
        <p>{t("zplEmptyClient")}</p>
      </div>
    );
  }

  return (
    <div
      data-testid="studio-zpl-panel"
      role="region"
      aria-label={t("zplTitle")}
      className="flex min-h-0 flex-1 flex-col gap-2.5 overflow-hidden p-3 text-xs"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
          {t("zplTitle")}
        </span>
        <Badge variant="neutral">{dpi} DPI</Badge>
      </div>

      {compiled.error && (
        <div
          role="alert"
          data-testid="zpl-compile-error"
          className="flex items-start gap-2 rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-2.5 py-2 text-[var(--color-safety-red-text)]"
        >
          <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
          <span className="font-mono text-[11px]">{compiled.error}</span>
        </div>
      )}

      <div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)]">
        <pre
          data-testid="zpl-code-output"
          className="min-h-0 flex-1 overflow-auto p-3 font-mono text-[11px] leading-relaxed text-[var(--text-primary)] whitespace-pre-wrap break-all"
        >
          {compiled.code || (isCompiling ? t("zplCompiling") : "")}
        </pre>

        <div className="flex items-center justify-between gap-2 border-t border-[var(--border-subtle)] bg-[var(--surface-2)] px-2.5 py-1.5">
          <span
            data-testid="zpl-code-meta"
            className="font-mono text-[11px] text-[var(--text-secondary)]"
          >
            {isCompiling && !compiled.code
              ? t("zplCompiling")
              : t("zplMeta", {
                  ms: compiled.elapsedMs,
                  bytes: compiled.byteLength,
                })}
          </span>

          <Button
            type="button"
            size="sm"
            variant="ghost"
            data-testid="zpl-copy-button"
            disabled={!compiled.code}
            onClick={() => void handleCopy()}
            className="zetik-transition-fast zetik-press h-7 gap-1.5 px-2 text-[11px] text-[var(--text-primary)]"
          >
            <span
              key={copied ? "copied" : "copy"}
              className="zetik-icon-swap inline-flex items-center"
            >
              {copied ? (
                <Check
                  className="h-3.5 w-3.5 text-[var(--color-optical-text)]"
                  strokeWidth={2}
                />
              ) : (
                <Copy className="h-3.5 w-3.5" strokeWidth={1.75} />
              )}
            </span>
            <span>{copied ? t("zplCopied") : t("zplCopy")}</span>
          </Button>
        </div>
      </div>

      {copyError && (
        <p
          role="alert"
          data-testid="zpl-copy-error"
          className="text-[11px] text-[var(--color-safety-red-text)]"
        >
          {copyError}
        </p>
      )}
    </div>
  );
}
