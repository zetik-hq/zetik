import { useRef, useState, type ChangeEvent } from "react";
import { Database, Download, FileJson, Upload } from "lucide-react";
import { Button, useI18n } from "@zetik/ui";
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
}

/** Top-bar action cluster for IndexedDB drafts, .zetik.json I/O, and primary Thermal Orange Export. */
export function StudioPersistenceActions({
  client,
  controller,
  binaryDownloader,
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

      <Button
        type="button"
        variant="primary"
        size="sm"
        data-testid="studio-export-button"
        disabled={rfidBlocking}
        title={rfidBlocking ? t("exportBlockedRfid") : undefined}
        onClick={() => setExportOpen(true)}
        className="h-7 px-3"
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
