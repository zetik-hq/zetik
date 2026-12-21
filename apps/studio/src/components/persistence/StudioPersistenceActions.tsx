import { useRef, useState, type ChangeEvent, type ReactNode } from "react";
import { Database, Download, FileJson, Upload } from "lucide-react";
import {
  Button,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  useI18n,
} from "@zetik/ui";
import type { WasmClient } from "@zetik/wasm-client";
import type { StudioPersistenceController } from "../../hooks/use-studio-persistence.js";
import { PERSISTENCE_DICTIONARY } from "../../i18n/persistence-dictionary.js";
import type { BinaryDownloader } from "../../lib/exporters.js";
import { readFileAsText } from "../../lib/zetik-file.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";
import { isRfidEpcBlocking } from "../../store/studio-store.js";
import { DraftsDialog } from "./DraftsDialog.js";
import { ExportDialog } from "./ExportDialog.js";

export interface StudioPersistenceActionsProps {
  client: WasmClient;
  controller: StudioPersistenceController;
  binaryDownloader?: BinaryDownloader;
  /** Render Drafts/Import/.zetik.json as compact icon buttons with tooltips inside StudioToolbar. */
  compact?: boolean;
  /** Optional action button placed immediately before Print / Export (Four-Eyes toggle). */
  governanceAction?: ReactNode;
}

/** Toolbar action cluster for IndexedDB drafts, .zetik.json I/O, governance toggle, and primary Thermal Orange Print / Export. */
export function StudioPersistenceActions({
  client,
  controller,
  binaryDownloader,
  compact = false,
  governanceAction,
}: StudioPersistenceActionsProps) {
  const { t } = useI18n(PERSISTENCE_DICTIONARY);
  const [exportOpen, setExportOpen] = useState(false);
  const [draftsOpen, setDraftsOpen] = useState(false);
  const rfidBlocking = useStudioStore(isRfidEpcBlocking);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const handleFileChange = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) {
      return;
    }
    void readFileAsText(file).then((text) => controller.importZetikJsonText(text, file.name));
  };

  return (
    <div className="inline-flex items-center gap-1.5">
      <input
        ref={fileInputRef}
        type="file"
        accept=".json,.zetik.json,application/json"
        data-testid="studio-import-file-input"
        onChange={handleFileChange}
        className="hidden"
      />

      {compact ? (
        <>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                data-testid="studio-drafts-button"
                aria-label={t("draftsButton")}
                onClick={() => setDraftsOpen(true)}
                className="zetik-transition-fast zetik-press h-7 w-7 p-0"
              >
                <Database className="h-3.5 w-3.5" strokeWidth={1.75} />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">{t("draftsButton")}</TooltipContent>
          </Tooltip>

          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                data-testid="studio-import-button"
                aria-label={t("importButton")}
                onClick={() => fileInputRef.current?.click()}
                className="zetik-transition-fast zetik-press h-7 w-7 p-0"
              >
                <Upload className="h-3.5 w-3.5" strokeWidth={1.75} />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">{t("importButton")}</TooltipContent>
          </Tooltip>

          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                data-testid="studio-save-json-button"
                aria-label={t("saveJsonButton")}
                onClick={controller.exportZetikJson}
                className="zetik-transition-fast zetik-press h-7 w-7 p-0"
              >
                <FileJson className="h-3.5 w-3.5" strokeWidth={1.75} />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">{t("saveJsonButton")}</TooltipContent>
          </Tooltip>

          {governanceAction && (
            <span aria-hidden="true" className="mx-0.5 h-5 w-px bg-[var(--border-subtle)]" />
          )}
        </>
      ) : (
        <>
          <Button
            type="button"
            variant="secondary"
            size="sm"
            data-testid="studio-drafts-button"
            onClick={() => setDraftsOpen(true)}
            className="h-7 px-2.5"
          >
            <Database className="h-3.5 w-3.5" strokeWidth={1.75} />
            {t("draftsButton")}
          </Button>

          <Button
            type="button"
            variant="secondary"
            size="sm"
            data-testid="studio-import-button"
            onClick={() => fileInputRef.current?.click()}
            className="h-7 px-2.5"
          >
            <Upload className="h-3.5 w-3.5" strokeWidth={1.75} />
            {t("importButton")}
          </Button>

          <Button
            type="button"
            variant="secondary"
            size="sm"
            data-testid="studio-save-json-button"
            onClick={controller.exportZetikJson}
            className="h-7 px-2.5 font-mono"
          >
            <FileJson className="h-3.5 w-3.5" strokeWidth={1.75} />
            {t("saveJsonButton")}
          </Button>
        </>
      )}

      {governanceAction}

      <Button
        type="button"
        variant="primary"
        size="sm"
        data-testid="studio-export-button"
        disabled={rfidBlocking}
        title={rfidBlocking ? t("exportBlockedRfid") : undefined}
        onClick={() => setExportOpen(true)}
        className="zetik-transition-fast zetik-press h-7 px-3"
      >
        <Download className="h-3.5 w-3.5" strokeWidth={1.75} />
        {t("exportButton")}
      </Button>

      <ExportDialog
        open={exportOpen}
        onOpenChange={setExportOpen}
        client={client}
        {...(binaryDownloader !== undefined ? { binaryDownloader } : {})}
      />

      <DraftsDialog open={draftsOpen} onOpenChange={setDraftsOpen} controller={controller} />
    </div>
  );
}
