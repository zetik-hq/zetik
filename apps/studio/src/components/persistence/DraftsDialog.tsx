import { useEffect, useState } from "react";
import { Database, FolderOpen, Layers, Save, Trash2, X } from "lucide-react";
import {
  Badge,
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  useI18n,
} from "@zetik/ui";
import type { StudioPersistenceController } from "../../hooks/use-studio-persistence.js";
import { PERSISTENCE_DICTIONARY } from "../../i18n/persistence-dictionary.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";

export interface DraftsDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  controller: StudioPersistenceController;
}

/** Modal dialog for managing local IndexedDB label drafts, Master Fragments, and datasets. */
export function DraftsDialog({ open, onOpenChange, controller }: DraftsDialogProps) {
  const { t } = useI18n(PERSISTENCE_DICTIONARY);
  const documentName = useStudioStore((s) => s.documentName);
  const [draftNameInput, setDraftNameInput] = useState(documentName);

  const { refreshLists } = controller;

  useEffect(() => {
    if (open) {
      setDraftNameInput(documentName);
      void refreshLists();
    }
  }, [open, documentName, refreshLists]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        data-testid="studio-drafts-dialog"
        className="max-h-[88vh] max-w-xl overflow-y-auto"
      >
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-[var(--radius-inner)] bg-[var(--surface-2)] text-[var(--text-primary)]">
              <Database className="h-4 w-4" strokeWidth={1.75} />
            </div>
            <div>
              <DialogTitle className="text-base font-semibold text-[var(--text-primary)]">
                {t("draftsTitle")}
              </DialogTitle>
              <DialogDescription className="text-xs text-[var(--text-muted)]">
                {t("draftsDescription")}
              </DialogDescription>
            </div>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            aria-label={t("exportClose")}
            onClick={() => onOpenChange(false)}
          >
            <X className="h-4 w-4" strokeWidth={1.75} />
          </Button>
        </div>

        <Tabs defaultValue="drafts" className="mt-4">
          <TabsList className="w-full justify-start">
            <TabsTrigger value="drafts">
              {t("tabDrafts", { count: controller.drafts.length })}
            </TabsTrigger>
            <TabsTrigger value="fragments">
              {t("tabFragments", { count: controller.fragments.length })}
            </TabsTrigger>
            <TabsTrigger value="datasets">
              {t("tabDatasets", { count: controller.datasets.length })}
            </TabsTrigger>
          </TabsList>

          <TabsContent value="drafts" className="mt-3 space-y-3">
            <div className="flex items-end gap-2">
              <label className="flex flex-1 flex-col gap-1 text-xs">
                <span className="font-medium text-[var(--text-secondary)]">
                  {t("draftNameLabel")}
                </span>
                <input
                  type="text"
                  data-testid="draft-name-input"
                  value={draftNameInput}
                  onChange={(e) => setDraftNameInput(e.target.value)}
                  className="h-8 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 text-xs text-[var(--text-primary)]"
                />
              </label>
              <Button
                type="button"
                variant="primary"
                size="sm"
                data-testid="save-draft-button"
                onClick={() => void controller.saveCurrentDraft(draftNameInput)}
              >
                <Save className="h-3.5 w-3.5" strokeWidth={1.75} />
                {t("saveDraftButton")}
              </Button>
            </div>

            <div data-testid="drafts-list" className="space-y-2">
              {controller.drafts.length === 0 ? (
                <p className="rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] p-4 text-center text-xs text-[var(--text-muted)]">
                  {t("emptyDrafts")}
                </p>
              ) : (
                controller.drafts.map((draft) => {
                  const isActive = draft.id === controller.activeDraftId;
                  return (
                    <div
                      key={draft.id}
                      className="flex items-center justify-between gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 text-xs"
                    >
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="truncate font-medium text-[var(--text-primary)]">
                            {draft.name}
                          </span>
                          {isActive && <Badge variant="optical">{t("activeBadge")}</Badge>}
                        </div>
                        <div className="font-mono text-[11px] text-[var(--text-muted)]">
                          {draft.document.canvas.width_um / 1_000} ×{" "}
                          {draft.document.canvas.height_um / 1_000} mm · {draft.dpi} DPI
                        </div>
                      </div>
                      <div className="flex items-center gap-1.5">
                        <Button
                          type="button"
                          variant="secondary"
                          size="sm"
                          onClick={() => {
                            void controller.openDraft(draft.id).then(() => onOpenChange(false));
                          }}
                        >
                          <FolderOpen className="h-3.5 w-3.5" strokeWidth={1.75} />
                          {t("openDraftButton")}
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="sm"
                          aria-label={t("deleteButton")}
                          onClick={() => void controller.deleteDraft(draft.id)}
                        >
                          <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} />
                        </Button>
                      </div>
                    </div>
                  );
                })
              )}
            </div>
          </TabsContent>

          <TabsContent value="fragments" className="mt-3 space-y-3">
            <div className="flex justify-end">
              <Button
                type="button"
                variant="secondary"
                size="sm"
                data-testid="save-fragment-button"
                onClick={() => void controller.saveCurrentAsFragment(draftNameInput)}
              >
                <Layers className="h-3.5 w-3.5" strokeWidth={1.75} />
                {t("saveFragmentButton")}
              </Button>
            </div>
            <div data-testid="fragments-list" className="space-y-2">
              {controller.fragments.length === 0 ? (
                <p className="rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] p-4 text-center text-xs text-[var(--text-muted)]">
                  {t("emptyFragments")}
                </p>
              ) : (
                controller.fragments.map((fragment) => (
                  <div
                    key={fragment.id}
                    className="flex items-center justify-between gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 text-xs"
                  >
                    <div>
                      <div className="font-medium text-[var(--text-primary)]">{fragment.name}</div>
                      <div className="font-mono text-[11px] text-[var(--text-muted)]">
                        {t("fragmentMeta", {
                          width: fragment.width_um / 1_000,
                          height: fragment.height_um / 1_000,
                          count: fragment.layers.length,
                        })}
                      </div>
                    </div>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      aria-label={t("deleteButton")}
                      onClick={() => void controller.deleteFragment(fragment.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} />
                    </Button>
                  </div>
                ))
              )}
            </div>
          </TabsContent>

          <TabsContent value="datasets" className="mt-3 space-y-2">
            <div data-testid="datasets-list" className="space-y-2">
              {controller.datasets.length === 0 ? (
                <p className="rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] p-4 text-center text-xs text-[var(--text-muted)]">
                  {t("emptyDatasets")}
                </p>
              ) : (
                controller.datasets.map((dataset) => (
                  <div
                    key={dataset.id}
                    className="flex items-center justify-between gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] px-3 py-2 text-xs"
                  >
                    <div>
                      <div className="font-medium text-[var(--text-primary)]">{dataset.name}</div>
                      <div className="font-mono text-[11px] text-[var(--text-muted)]">
                        {t("datasetRowsMeta", {
                          format: dataset.format.toUpperCase(),
                          count: dataset.rows.length,
                        })}
                      </div>
                    </div>
                    <div className="flex items-center gap-1.5">
                      <Button
                        type="button"
                        variant="secondary"
                        size="sm"
                        data-testid={`dataset-load-${dataset.id}`}
                        onClick={() => {
                          controller.loadDataset(dataset.id);
                          onOpenChange(false);
                        }}
                      >
                        <FolderOpen className="h-3.5 w-3.5" strokeWidth={1.75} />
                        {t("openDraftButton")}
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        aria-label={t("deleteButton")}
                        onClick={() => void controller.deleteDataset(dataset.id)}
                      >
                        <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} />
                      </Button>
                    </div>
                  </div>
                ))
              )}
            </div>
          </TabsContent>
        </Tabs>
      </DialogContent>
    </Dialog>
  );
}
