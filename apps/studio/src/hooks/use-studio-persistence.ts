import { useCallback, useEffect, useRef, useState } from "react";
import type { Locale } from "@zetik/ui";
import {
  triggerBrowserDownload,
  type BinaryDownloader,
} from "../lib/exporters.js";
import {
  createStudioPersistence,
  type DatasetRecord,
  type LabelDraftRecord,
  type MasterFragmentRecord as IndexedDbFragmentRecord,
  type StudioPersistenceAdapter,
} from "../lib/indexeddb.js";
import { decodeIrHandoffHash, extractIrHashParam } from "../lib/ir-handoff.js";
import {
  resolveTemplateDeepLink,
  stripTemplateQueryParam,
  type TemplateDeepLinkInvalidReason,
} from "../lib/template-deeplink.js";
import {
  DEFAULT_MASTER_FRAGMENTS,
  buildCanonicalFragmentPayload,
  computeFragmentCommitId,
  createMasterFragment,
  sanitizeFragmentAlias,
  type MasterFragmentRecord,
} from "../lib/master-fragments.js";
import {
  buildZetikFilename,
  parseZetikJsonPayload,
  serializeCanonicalZetikJson,
} from "../lib/zetik-file.js";
import { PERSISTENCE_DICTIONARY } from "../i18n/persistence-dictionary.js";
import { useStudioStoreApi } from "../store/StudioStoreProvider.js";

const AUTOSAVE_DEBOUNCE_MS = 350;

export interface StudioPersistenceController {
  drafts: LabelDraftRecord[];
  fragments: IndexedDbFragmentRecord[];
  datasets: DatasetRecord[];
  activeDraftId: string | null;
  notice: string | null;
  error: string | null;
  templateWarning: TemplateDeepLinkInvalidReason | null;
  dismissNotice: () => void;
  dismissError: () => void;
  dismissTemplateWarning: () => void;
  saveCurrentDraft: (customName?: string) => Promise<LabelDraftRecord>;
  openDraft: (draftId: string) => Promise<void>;
  deleteDraft: (draftId: string) => Promise<void>;
  saveCurrentAsFragment: (name?: string) => Promise<IndexedDbFragmentRecord>;
  deleteFragment: (fragmentId: string) => Promise<void>;
  loadDataset: (datasetId: string) => void;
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

async function normalizeStoredFragment(
  record: IndexedDbFragmentRecord,
): Promise<MasterFragmentRecord> {
  const defaultMatch = DEFAULT_MASTER_FRAGMENTS.find((item) => item.id === record.id);
  const alias = record.alias ?? defaultMatch?.alias ?? sanitizeFragmentAlias(record.name);
  const commitId =
    record.commitId ??
    defaultMatch?.commitId ??
    (await computeFragmentCommitId(
      buildCanonicalFragmentPayload({
        id: record.id,
        width_um: record.width_um,
        height_um: record.height_um,
        layers: record.layers,
      }),
    ));
  return {
    id: record.id,
    commitId,
    name: record.name,
    alias,
    category: record.category ?? defaultMatch?.category ?? "custom",
    locked: record.locked ?? defaultMatch?.locked ?? false,
    ...(record.description !== undefined ? { description: record.description } : {}),
    width_um: record.width_um,
    height_um: record.height_um,
    layers: structuredClone(record.layers),
    updatedAt: record.updatedAt,
  };
}

function toIndexedDbFragment(record: MasterFragmentRecord): IndexedDbFragmentRecord {
  return {
    id: record.id,
    name: record.name,
    ...(record.description !== undefined ? { description: record.description } : {}),
    commitId: record.commitId,
    alias: record.alias,
    category: record.category,
    locked: record.locked,
    width_um: record.width_um,
    height_um: record.height_um,
    layers: structuredClone(record.layers),
    updatedAt: record.updatedAt ?? Date.now(),
  };
}

async function mergeWithDefaultFragments(
  stored: readonly IndexedDbFragmentRecord[],
): Promise<MasterFragmentRecord[]> {
  const normalized = await Promise.all(stored.map(normalizeStoredFragment));
  const storedById = new Map(normalized.map((item) => [item.id, item]));
  const custom = normalized.filter(
    (item) => !DEFAULT_MASTER_FRAGMENTS.some((def) => def.id === item.id),
  );
  const defaults = DEFAULT_MASTER_FRAGMENTS.map((def) => storedById.get(def.id) ?? def);
  return [...custom, ...defaults];
}

/** Coordinates IndexedDB offline persistence, `.zetik.json` I/O, `#ir=` handoff, and `?template=` deep links. */
export function useStudioPersistence(
  injectedAdapter?: StudioPersistenceAdapter,
  binaryDownloader: BinaryDownloader = triggerBrowserDownload,
  locale: Locale = "en",
): StudioPersistenceController {
  const storeApi = useStudioStoreApi();
  const localeRef = useRef<Locale>(locale);
  useEffect(() => {
    localeRef.current = locale;
  }, [locale]);
  const adapterRef = useRef<StudioPersistenceAdapter | null>(null);
  if (!injectedAdapter && !adapterRef.current) {
    adapterRef.current = createStudioPersistence();
  }
  const adapter = injectedAdapter ?? (adapterRef.current as StudioPersistenceAdapter);

  const [drafts, setDrafts] = useState<LabelDraftRecord[]>([]);
  const [fragments, setFragments] = useState<IndexedDbFragmentRecord[]>([]);
  const [datasets, setDatasets] = useState<DatasetRecord[]>([]);
  const [activeDraftId, setActiveDraftId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [templateWarning, setTemplateWarning] =
    useState<TemplateDeepLinkInvalidReason | null>(null);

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
        variableRequiredFlags: { ...state.variableRequiredFlags },
        lockedFragmentAliases: [...state.lockedFragmentAliases],
        activeDatasetId: state.activeDatasetId,
        updatedAt: Date.now(),
      };
      await adapter.saveDraft(record);
      await adapter.setActiveDraftId(draftId);
      activeDraftIdRef.current = draftId;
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
      setTemplateWarning(null);
      setError(decoded.error);
      return true;
    }

    const nextName = decoded.name ?? "Imported from Checker";
    storeApi.getState().loadDocument(decoded.document, decoded.sampleData, nextName);

    const draftId = generateLocalId("draft");
    await persistSnapshot(draftId, nextName);

    const cleanedSearch = stripTemplateQueryParam(window.location.search);
    const cleanUrl = `${window.location.pathname}${cleanedSearch}`;
    window.history.replaceState(null, "", cleanUrl);
    setTemplateWarning(null);
    setError(null);
    setNotice(PERSISTENCE_DICTIONARY[localeRef.current].noticeHandoffLoaded);
    return true;
  }, [persistSnapshot, storeApi]);

  // Initial bootstrap: check #ir= handoff first, otherwise restore active IndexedDB draft,
  // plus hydrate persisted Master Fragments and CSV/JSON datasets into StudioStore.
  useEffect(() => {
    let cancelled = false;

    void (async () => {
      try {
        const [storedFragments, storedDatasets] = await Promise.all([
          adapter.listFragments(),
          adapter.listDatasets(),
        ]);
        if (cancelled) {
          return;
        }

        const mergedFragments = await mergeWithDefaultFragments(storedFragments);
        if (cancelled) {
          return;
        }
        storeApi.getState().setMasterFragments(mergedFragments);
        storeApi.getState().setDatasets(storedDatasets);

        const handledHash = await handleHashHandoff();
        if (cancelled) {
          return;
        }

        let handledTemplate = false;
        let restoredDatasetId: string | null = null;
        if (!handledHash) {
          const deepLink = resolveTemplateDeepLink(window.location.search);
          if (deepLink.status === "found") {
            const store = storeApi.getState();
            const localizedTitle =
              localeRef.current === "fr"
                ? deepLink.template.title.fr
                : deepLink.template.title.en;
            store.setDpi(deepLink.template.target_dpi);
            store.loadDocument(
              deepLink.template.document,
              deepLink.template.sample_data,
              localizedTitle,
            );
            setTemplateWarning(null);
            handledTemplate = true;
          } else if (deepLink.status === "invalid") {
            setTemplateWarning(deepLink.reason);
            handledTemplate = true;
          } else {
            setTemplateWarning(null);
            const savedActiveId = await adapter.getActiveDraftId();
            if (cancelled) {
              return;
            }
            if (savedActiveId) {
              const existing = await adapter.getDraft(savedActiveId);
              if (!cancelled && existing) {
                const store = storeApi.getState();
                store.loadDocument(existing.document, existing.sampleData, existing.name);
                store.setDpi(existing.dpi);
                if (existing.variableRequiredFlags) {
                  store.setVariableRequiredFlags(existing.variableRequiredFlags);
                }
                if (existing.lockedFragmentAliases) {
                  store.setLockedFragmentAliases(existing.lockedFragmentAliases);
                }
                restoredDatasetId = existing.activeDatasetId ?? null;
                activeDraftIdRef.current = existing.id;
                setActiveDraftId(existing.id);
              }
            }
          }
        }

        if (restoredDatasetId) {
          const matchedDataset = storedDatasets.find((d) => d.id === restoredDatasetId);
          if (matchedDataset) {
            storeApi.getState().loadDatasetIntoStepper(matchedDataset);
          }
        } else if (
          !handledTemplate &&
          storedDatasets.length > 0 &&
          storeApi.getState().skuRows.length === 0
        ) {
          const mostRecent = storedDatasets[0];
          if (mostRecent) {
            storeApi.getState().loadDatasetIntoStepper(mostRecent);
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

  // Debounced auto-save for drafts (even on fresh sessions) + sync Master Fragments & Datasets to IndexedDB.
  useEffect(() => {
    let timerId: number | null = null;

    const unsubscribe = storeApi.subscribe((state, prev) => {
      if (!hydratedRef.current) {
        return;
      }

      // Sync newly created or lock-toggled Master Fragments to IndexedDB.
      if (state.masterFragments !== prev.masterFragments) {
        const prevMap = new Map(prev.masterFragments.map((item) => [item.id, item]));
        const changedFragments = state.masterFragments.filter((item) => {
          const prior = prevMap.get(item.id);
          return !prior || prior !== item;
        });
        if (changedFragments.length > 0) {
          void Promise.all(
            changedFragments.map((frag) => adapter.saveFragment(toIndexedDbFragment(frag))),
          ).then(() => refreshLists());
        }
      }

      // Sync newly imported or updated CSV/JSON datasets to IndexedDB.
      if (state.datasets !== prev.datasets) {
        const prevMap = new Map(prev.datasets.map((item) => [item.id, item]));
        const changedDatasets = state.datasets.filter((item) => {
          const prior = prevMap.get(item.id);
          return !prior || prior !== item;
        });
        if (changedDatasets.length > 0) {
          void Promise.all(changedDatasets.map((ds) => adapter.saveDataset(ds))).then(() =>
            refreshLists(),
          );
        }
      }

      const draftChanged =
        state.document !== prev.document ||
        state.sampleData !== prev.sampleData ||
        state.documentName !== prev.documentName ||
        state.dpi !== prev.dpi ||
        state.variableRequiredFlags !== prev.variableRequiredFlags ||
        state.lockedFragmentAliases !== prev.lockedFragmentAliases ||
        state.activeDatasetId !== prev.activeDatasetId;
      if (!draftChanged) {
        return;
      }

      if (!activeDraftIdRef.current) {
        const freshId = generateLocalId("draft");
        activeDraftIdRef.current = freshId;
        setActiveDraftId(freshId);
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
  }, [adapter, persistSnapshot, refreshLists, storeApi]);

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
      const store = storeApi.getState();
      store.loadDocument(draft.document, draft.sampleData, draft.name);
      store.setDpi(draft.dpi);
      store.setVariableRequiredFlags(draft.variableRequiredFlags ?? {});
      store.setLockedFragmentAliases(draft.lockedFragmentAliases ?? []);
      await adapter.setActiveDraftId(draft.id);
      activeDraftIdRef.current = draft.id;
      setActiveDraftId(draft.id);
      setTemplateWarning(null);
      await refreshLists();
    },
    [adapter, refreshLists, storeApi],
  );

  const deleteDraft = useCallback(
    async (draftId: string) => {
      await adapter.deleteDraft(draftId);
      if (activeDraftIdRef.current === draftId) {
        await adapter.setActiveDraftId(null);
        activeDraftIdRef.current = null;
        setActiveDraftId(null);
      }
      await refreshLists();
    },
    [adapter, refreshLists],
  );

  const saveCurrentAsFragment = useCallback(
    async (name?: string): Promise<IndexedDbFragmentRecord> => {
      const state = storeApi.getState();
      const fragmentName = (name ?? state.documentName).trim() || "Master Fragment";
      const created = await createMasterFragment({
        id: generateLocalId("frag"),
        name: fragmentName,
        alias: sanitizeFragmentAlias(fragmentName),
        widthMm: state.document.canvas.width_um / 1_000,
        heightMm: state.document.canvas.height_um / 1_000,
        text: fragmentName,
        locked: false,
        category: "custom",
        layers: structuredClone(state.document.layers),
      });
      const record = toIndexedDbFragment(created);
      await adapter.saveFragment(record);
      storeApi.getState().upsertMasterFragment(created);
      await refreshLists();
      return record;
    },
    [adapter, refreshLists, storeApi],
  );

  const deleteFragment = useCallback(
    async (fragmentId: string) => {
      await adapter.deleteFragment(fragmentId);
      storeApi.getState().removeMasterFragment(fragmentId);
      await refreshLists();
    },
    [adapter, refreshLists, storeApi],
  );

  const loadDataset = useCallback(
    (datasetId: string) => {
      const target =
        datasets.find((d) => d.id === datasetId) ??
        storeApi.getState().datasets.find((d) => d.id === datasetId);
      if (!target) {
        return;
      }
      storeApi.getState().loadDatasetIntoStepper(target);
    },
    [datasets, storeApi],
  );

  const deleteDataset = useCallback(
    async (datasetId: string) => {
      await adapter.deleteDataset(datasetId);
      storeApi.getState().removeDataset(datasetId);
      await refreshLists();
    },
    [adapter, refreshLists, storeApi],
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
      setTemplateWarning(null);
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
    templateWarning,
    dismissNotice: () => setNotice(null),
    dismissError: () => setError(null),
    dismissTemplateWarning: () => setTemplateWarning(null),
    saveCurrentDraft,
    openDraft,
    deleteDraft,
    saveCurrentAsFragment,
    deleteFragment,
    loadDataset,
    deleteDataset,
    importZetikJsonText,
    exportZetikJson,
    refreshLists,
  };
}
