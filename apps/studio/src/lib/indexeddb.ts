import type { LabelDocument, LabelLayer, SupportedDpi } from "@zetik/wasm-client";
import type { MasterFragmentCategory } from "./master-fragments.js";

export const STUDIO_IDB_NAME = "zetik-studio-db";
export const STUDIO_IDB_VERSION = 1;

export const STUDIO_IDB_STORES = {
  drafts: "drafts",
  fragments: "fragments",
  datasets: "datasets",
  meta: "meta",
} as const;

const ACTIVE_DRAFT_META_KEY = "activeDraftId";

export interface LabelDraftRecord {
  id: string;
  name: string;
  document: LabelDocument;
  sampleData: Record<string, unknown>;
  dpi: SupportedDpi;
  variableRequiredFlags?: Record<string, boolean>;
  lockedFragmentAliases?: string[];
  activeDatasetId?: string | null;
  updatedAt: number;
}

export interface MasterFragmentRecord {
  id: string;
  name: string;
  description?: string;
  commitId?: string;
  alias?: string;
  category?: MasterFragmentCategory;
  locked?: boolean;
  width_um: number;
  height_um: number;
  layers: LabelLayer[];
  updatedAt: number;
}

export interface DatasetRecord {
  id: string;
  name: string;
  format: "csv" | "json";
  rows: Record<string, unknown>[];
  updatedAt: number;
}

interface MetaRecord {
  key: string;
  value: string;
}

/** Offline persistence contract backed by browser IndexedDB or an in-memory test double. */
export interface StudioPersistenceAdapter {
  listDrafts(): Promise<LabelDraftRecord[]>;
  getDraft(id: string): Promise<LabelDraftRecord | null>;
  saveDraft(draft: LabelDraftRecord): Promise<void>;
  deleteDraft(id: string): Promise<void>;
  getActiveDraftId(): Promise<string | null>;
  setActiveDraftId(id: string | null): Promise<void>;
  listFragments(): Promise<MasterFragmentRecord[]>;
  saveFragment(fragment: MasterFragmentRecord): Promise<void>;
  deleteFragment(id: string): Promise<void>;
  listDatasets(): Promise<DatasetRecord[]>;
  saveDataset(dataset: DatasetRecord): Promise<void>;
  deleteDataset(id: string): Promise<void>;
}

function sortByUpdatedAtDesc<T extends { updatedAt: number }>(items: T[]): T[] {
  return [...items].sort((a, b) => b.updatedAt - a.updatedAt);
}

function requestToPromise<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("IndexedDB request failed"));
  });
}

function openStudioDatabase(dbName: string, factory: IDBFactory): Promise<IDBDatabase> {
  return new Promise<IDBDatabase>((resolve, reject) => {
    const request = factory.open(dbName, STUDIO_IDB_VERSION);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(STUDIO_IDB_STORES.drafts)) {
        db.createObjectStore(STUDIO_IDB_STORES.drafts, { keyPath: "id" });
      }
      if (!db.objectStoreNames.contains(STUDIO_IDB_STORES.fragments)) {
        db.createObjectStore(STUDIO_IDB_STORES.fragments, { keyPath: "id" });
      }
      if (!db.objectStoreNames.contains(STUDIO_IDB_STORES.datasets)) {
        db.createObjectStore(STUDIO_IDB_STORES.datasets, { keyPath: "id" });
      }
      if (!db.objectStoreNames.contains(STUDIO_IDB_STORES.meta)) {
        db.createObjectStore(STUDIO_IDB_STORES.meta, { keyPath: "key" });
      }
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("Failed to open IndexedDB"));
  });
}

/** Creates a browser IndexedDB persistence adapter (Chrome, Firefox, Safari; no 5 MB quota). */
export function createIndexedDbPersistence(
  dbName = STUDIO_IDB_NAME,
  idbFactory?: IDBFactory,
): StudioPersistenceAdapter {
  const factory = idbFactory ?? globalThis.indexedDB;
  if (!factory) {
    throw new Error("IndexedDB is not available in this environment.");
  }

  let dbPromise: Promise<IDBDatabase> | null = null;
  function getDb(): Promise<IDBDatabase> {
    if (!dbPromise) {
      dbPromise = openStudioDatabase(dbName, factory);
    }
    return dbPromise;
  }

  async function readAll<T>(storeName: string): Promise<T[]> {
    const db = await getDb();
    const tx = db.transaction(storeName, "readonly");
    const store = tx.objectStore(storeName);
    const result = await requestToPromise(store.getAll() as IDBRequest<T[]>);
    return Array.isArray(result) ? result : [];
  }

  async function readOne<T>(storeName: string, key: string): Promise<T | null> {
    const db = await getDb();
    const tx = db.transaction(storeName, "readonly");
    const store = tx.objectStore(storeName);
    const result = await requestToPromise(store.get(key) as IDBRequest<T | undefined>);
    return result ?? null;
  }

  async function writeOne(storeName: string, record: unknown): Promise<void> {
    const db = await getDb();
    const tx = db.transaction(storeName, "readwrite");
    const store = tx.objectStore(storeName);
    await new Promise<void>((resolve, reject) => {
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("IndexedDB write transaction failed"));
      tx.onabort = () => reject(tx.error ?? new Error("IndexedDB write transaction aborted"));
      const req = store.put(structuredClone(record));
      req.onerror = () => reject(req.error ?? new Error("IndexedDB put failed"));
    });
  }

  async function deleteOne(storeName: string, key: string): Promise<void> {
    const db = await getDb();
    const tx = db.transaction(storeName, "readwrite");
    const store = tx.objectStore(storeName);
    await new Promise<void>((resolve, reject) => {
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("IndexedDB delete transaction failed"));
      tx.onabort = () => reject(tx.error ?? new Error("IndexedDB delete transaction aborted"));
      const req = store.delete(key);
      req.onerror = () => reject(req.error ?? new Error("IndexedDB delete failed"));
    });
  }

  return {
    async listDrafts() {
      return sortByUpdatedAtDesc(await readAll<LabelDraftRecord>(STUDIO_IDB_STORES.drafts));
    },
    async getDraft(id) {
      return readOne<LabelDraftRecord>(STUDIO_IDB_STORES.drafts, id);
    },
    async saveDraft(draft) {
      await writeOne(STUDIO_IDB_STORES.drafts, draft);
    },
    async deleteDraft(id) {
      await deleteOne(STUDIO_IDB_STORES.drafts, id);
    },
    async getActiveDraftId() {
      const record = await readOne<MetaRecord>(STUDIO_IDB_STORES.meta, ACTIVE_DRAFT_META_KEY);
      return record ? record.value : null;
    },
    async setActiveDraftId(id) {
      if (id === null) {
        await deleteOne(STUDIO_IDB_STORES.meta, ACTIVE_DRAFT_META_KEY);
        return;
      }
      await writeOne(STUDIO_IDB_STORES.meta, { key: ACTIVE_DRAFT_META_KEY, value: id });
    },
    async listFragments() {
      return sortByUpdatedAtDesc(
        await readAll<MasterFragmentRecord>(STUDIO_IDB_STORES.fragments),
      );
    },
    async saveFragment(fragment) {
      await writeOne(STUDIO_IDB_STORES.fragments, fragment);
    },
    async deleteFragment(id) {
      await deleteOne(STUDIO_IDB_STORES.fragments, id);
    },
    async listDatasets() {
      return sortByUpdatedAtDesc(await readAll<DatasetRecord>(STUDIO_IDB_STORES.datasets));
    },
    async saveDataset(dataset) {
      await writeOne(STUDIO_IDB_STORES.datasets, dataset);
    },
    async deleteDataset(id) {
      await deleteOne(STUDIO_IDB_STORES.datasets, id);
    },
  };
}

/** Deterministic in-memory StudioPersistenceAdapter for Vitest behavioral tests. */
export function createInMemoryPersistence(): StudioPersistenceAdapter {
  const drafts = new Map<string, LabelDraftRecord>();
  const fragments = new Map<string, MasterFragmentRecord>();
  const datasets = new Map<string, DatasetRecord>();
  let activeDraftId: string | null = null;

  return {
    async listDrafts() {
      return sortByUpdatedAtDesc(
        Array.from(drafts.values()).map((entry) => structuredClone(entry)),
      );
    },
    async getDraft(id) {
      const hit = drafts.get(id);
      return hit ? structuredClone(hit) : null;
    },
    async saveDraft(draft) {
      drafts.set(draft.id, structuredClone(draft));
    },
    async deleteDraft(id) {
      drafts.delete(id);
    },
    async getActiveDraftId() {
      return activeDraftId;
    },
    async setActiveDraftId(id) {
      activeDraftId = id;
    },
    async listFragments() {
      return sortByUpdatedAtDesc(
        Array.from(fragments.values()).map((entry) => structuredClone(entry)),
      );
    },
    async saveFragment(fragment) {
      fragments.set(fragment.id, structuredClone(fragment));
    },
    async deleteFragment(id) {
      fragments.delete(id);
    },
    async listDatasets() {
      return sortByUpdatedAtDesc(
        Array.from(datasets.values()).map((entry) => structuredClone(entry)),
      );
    },
    async saveDataset(dataset) {
      datasets.set(dataset.id, structuredClone(dataset));
    },
    async deleteDataset(id) {
      datasets.delete(id);
    },
  };
}

/** Returns IndexedDB persistence in browsers and falls back to in-memory in non-IDB runtimes. */
export function createStudioPersistence(dbName = STUDIO_IDB_NAME): StudioPersistenceAdapter {
  if (typeof globalThis.indexedDB !== "undefined") {
    return createIndexedDbPersistence(dbName, globalThis.indexedDB);
  }
  return createInMemoryPersistence();
}
