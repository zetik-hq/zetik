import { AlertTriangle, CheckCircle2, Upload, X } from "lucide-react";
import { Button, useI18n } from "@zetik/ui";
import { PERSISTENCE_DICTIONARY } from "../../i18n/persistence-dictionary.js";
import type { TemplateDeepLinkInvalidReason } from "../../lib/template-deeplink.js";

export interface StudioFileDropOverlayProps {
  isDraggingFile: boolean;
  notice: string | null;
  error: string | null;
  templateWarning?: TemplateDeepLinkInvalidReason | null;
  onDismissNotice: () => void;
  onDismissError: () => void;
  onDismissTemplateWarning?: () => void;
}

/** Drag-and-drop overlay and status/warning/error notification strip for .zetik.json, #ir=, and ?template=. */
export function StudioFileDropOverlay({
  isDraggingFile,
  notice,
  error,
  templateWarning = null,
  onDismissNotice,
  onDismissError,
  onDismissTemplateWarning,
}: StudioFileDropOverlayProps) {
  const { t } = useI18n(PERSISTENCE_DICTIONARY);

  return (
    <>
      {error && (
        <div
          role="alert"
          data-testid="studio-persistence-error"
          className="flex items-center justify-between gap-3 border-b border-[var(--color-safety-red)] bg-[var(--surface-2)] px-4 py-2 text-xs text-[var(--color-safety-red)]"
        >
          <div className="flex items-center gap-2">
            <AlertTriangle className="h-4 w-4 shrink-0" strokeWidth={1.75} />
            <span>{error}</span>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            data-testid="studio-persistence-error-dismiss"
            aria-label={t("dismissButton")}
            onClick={onDismissError}
            className="h-6 px-2"
          >
            <X className="h-3.5 w-3.5" strokeWidth={1.75} />
          </Button>
        </div>
      )}

      {templateWarning && !error && (
        <div
          role="status"
          aria-live="polite"
          data-testid="studio-template-warning"
          data-reason={templateWarning}
          className="flex items-center justify-between gap-3 border-b border-[var(--color-industrial-amber)] bg-[var(--surface-2)] px-4 py-2 text-xs text-[var(--text-primary)]"
        >
          <div className="flex items-center gap-2">
            <AlertTriangle
              aria-hidden="true"
              className="h-4 w-4 shrink-0 text-[var(--color-amber-text)]"
              strokeWidth={1.75}
            />
            <span>
              {t(
                templateWarning === "unknown"
                  ? "templateNotFoundWarning"
                  : "templateMalformedWarning",
              )}
            </span>
          </div>
          {onDismissTemplateWarning && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="studio-template-warning-dismiss"
              aria-label={t("dismissButton")}
              onClick={onDismissTemplateWarning}
              className="h-6 px-2"
            >
              <X aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
            </Button>
          )}
        </div>
      )}

      {notice && !error && (
        <div
          role="status"
          data-testid="studio-persistence-notice"
          className="flex items-center justify-between gap-3 border-b border-[var(--color-optical-green)] bg-[var(--surface-2)] px-4 py-2 text-xs text-[var(--text-primary)]"
        >
          <div className="flex items-center gap-2">
            <CheckCircle2
              className="h-4 w-4 shrink-0 text-[var(--color-optical-green)]"
              strokeWidth={1.75}
            />
            <span>{notice}</span>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            data-testid="studio-persistence-notice-dismiss"
            aria-label={t("dismissButton")}
            onClick={onDismissNotice}
            className="h-6 px-2"
          >
            <X className="h-3.5 w-3.5" strokeWidth={1.75} />
          </Button>
        </div>
      )}

      {isDraggingFile && (
        <div
          data-testid="studio-file-drop-overlay"
          className="pointer-events-none fixed inset-0 z-40 flex items-center justify-center bg-black/65"
        >
          <div className="antigravity-surface-1 flex items-center gap-3 rounded-[var(--radius-outer)] border-2 border-dashed border-[var(--color-thermal-orange)] px-6 py-4 text-sm font-medium text-[var(--text-primary)]">
            <Upload className="h-5 w-5 text-[var(--color-thermal-orange-text)]" strokeWidth={1.75} />
            <span>{t("dropOverlayTitle")}</span>
          </div>
        </div>
      )}
    </>
  );
}
