import { AlertTriangle, CheckCircle2, Upload, X } from "lucide-react";
import { Button, useI18n } from "@zetik/ui";
import { PERSISTENCE_DICTIONARY } from "../../i18n/persistence-dictionary.js";

export interface StudioFileDropOverlayProps {
  isDraggingFile: boolean;
  notice: string | null;
  error: string | null;
  onDismissNotice: () => void;
  onDismissError: () => void;
}

/** Drag-and-drop overlay and status/error notification strip for .zetik.json and #ir= handoff. */
export function StudioFileDropOverlay({
  isDraggingFile,
  notice,
  error,
  onDismissNotice,
  onDismissError,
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
          className="pointer-events-none fixed inset-0 z-40 flex items-center justify-center bg-slate-950/50"
        >
          <div className="antigravity-surface-1 flex items-center gap-3 rounded-[var(--radius-outer)] border-2 border-dashed border-[var(--color-thermal-orange)] px-6 py-4 text-sm font-medium text-[var(--text-primary)]">
            <Upload className="h-5 w-5 text-[var(--color-thermal-orange)]" strokeWidth={1.75} />
            <span>{t("dropOverlayTitle")}</span>
          </div>
        </div>
      )}
    </>
  );
}
