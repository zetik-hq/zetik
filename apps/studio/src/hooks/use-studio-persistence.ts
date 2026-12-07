import { useCallback, useEffect, useRef, useState } from "react";
import {
  triggerBrowserDownload,
  type BinaryDownloader,
} from "../lib/exporters.js";
import {
  createStudioPersistence,
  type DatasetRecord,
  type LabelDraftRecord,
  type MasterFragmentRecord,
  type StudioPersistenceAdapter,
} from "../lib/indexeddb.js";
import { decodeIrHandoffHash, extractIrHashParam } from "../lib/ir-handoff.js";
import {
  buildZetikFilename,
  parseZetikJsonPayload,
  serializeCanonicalZetikJson,
} from "../lib/zetik-file.js";
import { useStudioStoreApi } from "../store/StudioStoreProvider.js";

const AUTOSAVE_DEBOUNCE_MS = 350;

export interface StudioPersistenceController {
  drafts: LabelDraftRecord[];
  fragments: MasterFragmentRecord[];
  datasets: DatasetRecord[];
  activeDraftId: string | null;
  notice: string | null;
  error: string | null;
  dismissNotice: () => void;
  dismissError: () => void;
  saveCurrentDraft: (customName?: string) => Promise<LabelDraftRecord>;
  openDraft: (draftId: string) => Promise<void>;
  deleteDraft: (draftId: string) => Promise<void>;
  saveCurrentAsFragment: (name?: string) => Promise<MasterFragmentRecord>;
  deleteFragment: (fragmentId: string) => Promise<void>;
  deleteDataset: (datasetId: string) => Promise<void>;
  importZetikJsonText: (rawText: string, fallbackName?: string) => Promise<boolean>;
  exportZetikJson: () => void;
  refreshLists: () => Promise<void>;
}

function generateLocalId(prefix: string): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `${prefix}-${crypto.randomUUID()}`;
  }
  return `${prefix}-${Date.now()}-${Math.floor(Math.random() * 100_000)}`;
}

/** Coordinates IndexedDB offline persistence, `.zetik.json` I/O, and `#ir=` startup handoff. */
export function useStudioPersistence(
  injectedAdapter?: StudioPersistenceAdapter,
  binaryDownloader: BinaryDownloader = triggerBrowserDownload,
): StudioPersistenceController {
  const storeApi = useStudioStoreApi();
  const adapterRef = useRef<StudioPersistenceAdapter | null>(null);
  if (!injectedAdapter && !adapterRef.current) {
    adapterRef.current = createStudioPersistence();
  }
  const adapter = injectedAdapter ?? (adapterRef.current as StudioPersistenceAdapter);

  const [drafts, setDrafts] = useState<LabelDraftRecord[]>([]);
  const [fragments, setFragments] = useState<MasterFragmentRecord[]>([]);
  const [datasets, setDatasets] = useState<DatasetRecord[]>([]);
  const [activeDraftId, setActiveDraftId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const hydratedRef = useRef(false);
  const activeDraftIdRef = useRef<string | null>(null);
  activeDraftIdRef.current = activeDraftId;

  const refreshLists = useCallback(async () => {
    const [nextDrafts, nextFragments, nextDatasets] = await Promise.all([
      adapter.listDrafts(),
      adapter.listFragments(),
      adapter.listDatasets(),
    ]);
    setDrafts(nextDrafts);
    setFragments(nextFragments);
    setDatasets(nextDatasets);
  }, [adapter]);

  const persistSnapshot = useCallback(
    async (draftId: string, nameOverride?: string): Promise<LabelDraftRecord> => {
      const state = storeApi.getState();
      const name = (nameOverride ?? state.documentName).trim() || "Untitled Label";
      const record: LabelDraftRecord = {
        id: draftId,
        name,
        document: structuredClone(state.document),
        sampleData: structuredClone(state.sampleData),
        dpi: state.dpi,
        updatedAt: Date.now(),
      };
      await adapter.saveDraft(record);
      await adapter.setActiveDraftId(draftId);
      setActiveDraftId(draftId);
      await refreshLists();
      return record;
    },
    [adapter, refreshLists, storeApi],
  );

  const handleHashHandoff = useCallback(async (): Promise<boolean> => {
    if (typeof window === "undefined") {
      return false;
    }
    const rawParam = extractIrHashParam(window.location.hash);
    if (!rawParam) {
      return false;
    }

    const decoded = await decodeIrHandoffHash(window.location.hash);
    if (!decoded.ok) {
      setError(decoded.error);
      return true;
    }

    const nextName = decoded.name ?? "Imported from Checker";
    storeApi.getState().loadDocument(decoded.document, decoded.sampleData, nextName);

    const draftId = generateLocalId("draft");
    await persistSnapshot(draftId, nextName);

    const cleanUrl = `${window.location.pathname}${window.location.search}`;
    window.history.replaceState(null, "", cleanUrl);
    setError(null);
    setNotice("Loaded label from #ir= handoff and saved locally.");
    return true;
  }, [persistSnapshot, storeApi]);

  // Initial bootstrap: check #ir= handoff first, otherwise restore active IndexedDB draft.
  useEffect(() => {
    let cancelled = false;

    void (async () => {
      try {
        const handledHash = await handleHashHandoff();
        if (cancelled) {
          return;
        }

        if (!handledHash) {
          const savedActiveId = await adapter.getActiveDraftId();
          if (cancelled) {
            return;
          }
          if (savedActiveId) {
            const existing = await adapter.getDraft(savedActiveId);
            if (!cancelled && existing) {
              storeApi
                .getState()
                .loadDocument(existing.document, existing.sampleData, existing.name);
              storeApi.getState().setDpi(existing.dpi);
              setActiveDraftId(existing.id);
            }
          }
        }

        await refreshLists();
      } catch (err) {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : "Failed to initialize local storage.");
        }
      } finally {
        if (!cancelled) {
          hydratedRef.current = true;
        }
      }
    })();

    const onHashChange = () => {
      void handleHashHandoff();
    };
    window.addEventListener("hashchange", onHashChange);
    return () => {
      cancelled = true;
      window.removeEventListener("hashchange", onHashChange);
    };
  }, [adapter, handleHashHandoff, refreshLists, storeApi]);

  // Debounced auto-save when document, sampleData, documentName, or DPI changes on an active draft.
  useEffect(() => {
    let timerId: number | null = null;

    const unsubscribe = storeApi.subscribe((state, prev) => {
      if (!hydratedRef.current || !activeDraftIdRef.current) {
        return;
      }
      const changed =
        state.document !== prev.document ||
        state.sampleData !== prev.sampleData ||
        state.documentName !== prev.documentName ||
        state.dpi !== prev.dpi;
      if (!changed) {
        return;
      }
      if (timerId !== null) {
        window.clearTimeout(timerId);
      }
      const draftId = activeDraftIdRef.current;
      timerId = window.setTimeout(() => {
        void persistSnapshot(draftId);
      }, AUTOSAVE_DEBOUNCE_MS);
    });

    return () => {
      unsubscribe();
      if (timerId !== null) {
        window.clearTimeout(timerId);
      }
    };
  }, [persistSnapshot, storeApi]);

  const saveCurrentDraft = useCallback(
    async (customName?: string): Promise<LabelDraftRecord> => {
      const nextName = (customName ?? storeApi.getState().documentName).trim() || "Untitled Label";
      storeApi.getState().setDocumentName(nextName);
      const draftId = activeDraftIdRef.current ?? generateLocalId("draft");
      return persistSnapshot(draftId, nextName);
    },
    [persistSnapshot, storeApi],
  );

  const openDraft = useCallback(
    async (draftId: string) => {
      const draft = await adapter.getDraft(draftId);
      if (!draft) {
        return;
      }
      storeApi.getState().loadDocument(draft.document, draft.sampleData, draft.name);
      storeApi.getState().setDpi(draft.dpi);
      await adapter.setActiveDraftId(draft.id);
      setActiveDraftId(draft.id);
      await refreshLists();
    },
    [adapter, refreshLists, storeApi],
  );

  const deleteDraft = useCallback(
    async (draftId: string) => {
      await adapter.deleteDraft(draftId);
      if (activeDraftIdRef.current === draftId) {
        await adapter.setActiveDraftId(null);
        setActiveDraftId(null);
      }
      await refreshLists();
    },
    [adapter, refreshLists],
  );

  const saveCurrentAsFragment = useCallback(
    async (name?: string): Promise<MasterFragmentRecord> => {
      const state = storeApi.getState();
      const record: MasterFragmentRecord = {
        id: generateLocalId("frag"),
        name: (name ?? state.documentName).trim() || "Master Fragment",
        width_um: state.document.canvas.width_um,
        height_um: state.document.canvas.height_um,
        layers: structuredClone(state.document.layers),
        updatedAt: Date.now(),
      };
      await adapter.saveFragment(record);
      await refreshLists();
      return record;
    },
    [adapter, refreshLists, storeApi],
  );

  const deleteFragment = useCallback(
    async (fragmentId: string) => {
      await adapter.deleteFragment(fragmentId);
      await refreshLists();
    },
    [adapter, refreshLists],
  );

  const deleteDataset = useCallback(
    async (datasetId: string) => {
      await adapter.deleteDataset(datasetId);
      await refreshLists();
    },
    [adapter, refreshLists],
  );

  const importZetikJsonText = useCallback(
    async (rawText: string, fallbackName?: string): Promise<boolean> => {
      const parsed = parseZetikJsonPayload(rawText);
      if (!parsed.ok) {
        setError(parsed.errors.join(" "));
        return false;
      }

      const cleanedFallback = fallbackName?.replace(/\.zetik\.json$/i, "").replace(/\.json$/i, "");
      const nextName = parsed.name ?? cleanedFallback ?? "Imported Label";
      storeApi.getState().loadDocument(parsed.document, parsed.sampleData, nextName);
      const draftId = generateLocalId("draft");
      await persistSnapshot(draftId, nextName);
      setError(null);
      setNotice(`Imported ${nextName} into Studio.`);
      return true;
    },
    [persistSnapshot, storeApi],
  );

  const exportZetikJson = useCallback(() => {
    const state = storeApi.getState();
    const json = serializeCanonicalZetikJson(state.document);
    const filename = buildZetikFilename(state.documentName);
    const bytes = new TextEncoder().encode(json);
    binaryDownloader(bytes, filename, "application/json;charset=utf-8");
  }, [binaryDownloader, storeApi]);

  return {
    drafts,
    fragments,
    datasets,
    activeDraftId,
    notice,
    error,
    dismissNotice: () => setNotice(null),
    dismissError: () => setError(null),
    saveCurrentDraft,
    openDraft,
    deleteDraft,
    saveCurrentAsFragment,
    deleteFragment,
    deleteDataset,
    importZetikJsonText,
    exportZetikJson,
    refreshLists,
  };
}
