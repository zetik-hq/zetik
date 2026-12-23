import { AlertTriangle, ImageUp, LoaderCircle } from "lucide-react";
import { useI18n } from "@zetik/ui";
import type { DecodedSymbol, ImageDecodeErrorCode } from "@zetik/wasm-client/decode";
import { describeSymbol } from "./decoded-symbol.js";
import { CHECKER_DICTIONARY } from "./i18n.js";

/** Progress of the image that the user picked last. */
export type ImageState =
  | { status: "idle" }
  | { status: "reading" }
  | { status: "failed"; reason: ImageDecodeErrorCode | "nothing_found" }
  | { status: "decoded"; fileName: string; symbols: DecodedSymbol[]; selected: number };

const FAILURE_KEYS = {
  nothing_found: "imageNothingFound",
  unsupported_type: "imageUnsupportedType",
  file_too_large: "imageFileTooLarge",
  too_many_pixels: "imageTooManyPixels",
  unreadable: "imageUnreadable",
  decoder_unavailable: "imageDecoderUnavailable",
  decoder_failed: "imageDecoderFailed",
} as const satisfies Record<
  ImageDecodeErrorCode | "nothing_found",
  keyof (typeof CHECKER_DICTIONARY)["en"]
>;

/** Payload on one readable line: GS separators as `<GS>`, other control characters as `·`. */
function previewPayload(payload: string): string {
  // eslint-disable-next-line no-control-regex
  return payload.replaceAll("\x1d", "<GS>").replace(/[\x00-\x1f\x7f]/g, "·");
}

interface ImagePanelProps {
  state: ImageState;
  onPick: (file: File) => void;
  onSelect: (index: number) => void;
}

/** Image input of the checker: file picker and choice of the symbol to audit. */
export function ImagePanel({ state, onPick, onSelect }: ImagePanelProps) {
  const { t } = useI18n(CHECKER_DICTIONARY);
  const selected = state.status === "decoded" ? state.symbols[state.selected] : undefined;

  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <label className="zetik-transition-fast inline-flex min-h-[44px] cursor-pointer items-center gap-2 rounded-[var(--radius-control)] border border-[var(--color-thermal-orange)] bg-[var(--surface-1)] px-3 text-xs font-medium text-[var(--text-primary)] has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-[var(--focus-ring)] sm:min-h-[32px]">
          <ImageUp
            aria-hidden="true"
            className="h-3.5 w-3.5 shrink-0 text-[var(--color-thermal-orange-text)]"
            strokeWidth={1.75}
          />
          <span>{t("imageDropLabel")}</span>
          <input
            data-testid="checker-image-input"
            type="file"
            accept="image/png,image/jpeg,image/webp"
            aria-describedby="checker-image-hint"
            onChange={(event) => {
              const file = event.target.files?.[0];
              if (file) {
                onPick(file);
              }
              // Lets the user pick the same file again.
              event.target.value = "";
            }}
            className="sr-only"
          />
        </label>
        <p id="checker-image-hint" className="text-xs text-[var(--text-muted)]">
          {t("imageDropHint")}
        </p>
      </div>

      {state.status === "decoded" && selected && (
        <>
          <fieldset data-testid="checker-symbol-picker" className="flex min-w-0 flex-col gap-1.5">
            <legend className="mb-1.5 text-xs font-semibold text-[var(--text-primary)]">
              {t("imagePickerLegend")}
            </legend>
            {state.symbols.map((symbol, index) => (
              <label
                key={index}
                className={`flex min-h-[44px] cursor-pointer items-center gap-2.5 rounded-[var(--radius-control)] border bg-[var(--surface-1)] px-3 py-2 text-xs ${
                  index === state.selected
                    ? "border-[var(--color-thermal-orange)]"
                    : "border-[var(--border-subtle)] hover:border-[var(--border-strong)]"
                }`}
              >
                <input
                  type="radio"
                  name="checker-symbol"
                  checked={index === state.selected}
                  onChange={() => onSelect(index)}
                  className="h-4 w-4 shrink-0 accent-[var(--color-thermal-orange)]"
                />
                <span className="shrink-0 font-semibold text-[var(--text-primary)]">
                  {describeSymbol(symbol).label}
                </span>
                <span className="min-w-0 truncate font-mono text-[var(--text-secondary)]">
                  {previewPayload(symbol.payload)}
                </span>
              </label>
            ))}
          </fieldset>
          <div className="flex flex-col gap-1 text-xs text-[var(--text-secondary)]">
            {describeSymbol(selected).notes.map((note) => (
              <p key={note}>{t(note)}</p>
            ))}
            <p>{t("imageScopeNote")}</p>
          </div>
        </>
      )}
    </>
  );
}

/**
 * Live region that announces the progress of the image.
 *
 * It stays mounted in every input mode, because screen readers only announce changes
 * inside a region that already exists.
 */
export function ImageStatus({ state }: { state: ImageState }) {
  const { t } = useI18n(CHECKER_DICTIONARY);
  return (
    <div
      role="status"
      data-testid="checker-image-status"
      className="text-xs text-[var(--text-secondary)] empty:-mt-3"
    >
      {state.status === "reading" && (
        <p className="flex items-center gap-2">
          <LoaderCircle
            aria-hidden="true"
            className="h-4 w-4 shrink-0 motion-safe:animate-spin"
            strokeWidth={1.75}
          />
          {t("imageReading")}
        </p>
      )}
      {state.status === "decoded" && (
        <p>{t("imageFound", { count: state.symbols.length, name: state.fileName })}</p>
      )}
      {state.status === "failed" && (
        <div className="flex items-start gap-2.5 rounded-[var(--radius-inner)] border border-[#f59e0b]/45 bg-[#f59e0b]/10 px-3 py-2.5">
          <AlertTriangle
            aria-hidden="true"
            className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-amber-text)]"
            strokeWidth={1.75}
          />
          <div>
            <p className="font-semibold text-[var(--color-amber-text)]">{t("imageNoticeTitle")}</p>
            <p>
              {t(FAILURE_KEYS[state.reason])}
              {/* A better photo does not help when the reader itself did not load. */}
              {state.reason !== "decoder_unavailable" && ` ${t("imageRetryAdvice")}`}
            </p>
          </div>
        </div>
      )}
    </div>
  );
}
