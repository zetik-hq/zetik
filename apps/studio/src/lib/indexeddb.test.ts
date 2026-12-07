import { describe, expect, it } from "vitest";
import { SAMPLE_LABEL_DATA, SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";
import {
  STUDIO_IDB_STORES,
  createInMemoryPersistence,
  createIndexedDbPersistence,
  type DatasetRecord,
  type LabelDraftRecord,
  type MasterFragmentRecord,
  type StudioPersistenceAdapter,
} from "./indexeddb.js";

/** Minimal in-memory IDBFactory double exercising createObjectStore + readonly/readwrite requests. */
function createFakeIdbFactory(): IDBFactory {
  const databases = new Map<string, Map<string, Map<string, Record<string, unknown>>>>();

  function makeRequest<T>(executor: () => T): IDBRequest<T> {
    const req: {
      result?: T;
      error: DOMException | null;
      onsuccess: ((ev: Event) => void) | null;
      onerror: ((ev: Event) => void) | null;
    } = {
      error: null,
      onsuccess: null,
      onerror: null,
    };
    queueMicrotask(() => {
      try {
        req.result = executor();
        req.onsuccess?.(new Event("success"));
      } catch (err) {
        req.error = err as DOMException;
        req.onerror?.(new Event("error"));
      }
    });
    return req as unknown as IDBRequest<T>;
  }

  return {
    open(name: string): IDBOpenDBRequest {
      const isNew = !databases.has(name);
      const stores = databases.get(name) ?? new Map<string, Map<string, Record<string, unknown>>>();
      databases.set(name, stores);

      const db = {
        objectStoreNames: {
          contains: (storeName: string) => stores.has(storeName),
        },
        createObjectStore(storeName: string) {
          if (!stores.has(storeName)) {
            stores.set(storeName, new Map());
          }
          return {} as IDBObjectStore;
        },
        transaction(storeName: string) {
          const storeMap = stores.get(storeName);
          if (!storeMap) {
            throw new Error(`Missing object store: ${storeName}`);
          }
          const tx = {
            oncomplete: null as ((ev: Event) => void) | null,
            onerror: null as ((ev: Event) => void) | null,
            onabort: null as ((ev: Event) => void) | null,
            objectStore() {
              return {
                put(value: Record<string, unknown>) {
                  const key = String(value["id"] ?? value["key"]);
                  return makeRequest(() => {
                    storeMap.set(key, structuredClone(value));
                    queueMicrotask(() => tx.oncomplete?.(new Event("complete")));
                    return key;
                  });
                },
                get(key: string) {
                  return makeRequest(() => {
                    const hit = storeMap.get(String(key));
                    return hit ? structuredClone(hit) : undefined;
                  });
                },
                getAll() {
                  return makeRequest(() =>
                    Array.from(storeMap.values()).map((entry) => structuredClone(entry)),
                  );
                },
                delete(key: string) {
                  return makeRequest(() => {
                    storeMap.delete(String(key));
                    queueMicrotask(() => tx.oncomplete?.(new Event("complete")));
                    return undefined;
                  });
                },
              };
            },
          };
          return tx;
        },
      };

      const openReq: {
        result: typeof db;
        error: DOMException | null;
        onupgradeneeded: ((ev: IDBVersionChangeEvent) => void) | null;
        onsuccess: ((ev: Event) => void) | null;
        onerror: ((ev: Event) => void) | null;
      } = {
        result: db,
        error: null,
        onupgradeneeded: null,
        onsuccess: null,
        onerror: null,
      };

      queueMicrotask(() => {
        if (isNew) {
          openReq.onupgradeneeded?.(new Event("upgradeneeded") as IDBVersionChangeEvent);
        }
        openReq.onsuccess?.(new Event("success"));
      });

      return openReq as unknown as IDBOpenDBRequest;
    },
  } as unknown as IDBFactory;
}

function runAdapterContractSuite(
  label: string,
  createAdapter: () => StudioPersistenceAdapter,
) {
  describe(label, () => {
    it("persists multiple label drafts, Master Fragments, CSV/JSON datasets, and active draft ID", async () => {
      const adapter = createAdapter();

      const draft1: LabelDraftRecord = {
        id: "draft-1",
        name: "GS1 Logistics 100x60",
        document: SAMPLE_LABEL_DOCUMENT,
        sampleData: { ...SAMPLE_LABEL_DATA },
        dpi: 300,
        updatedAt: 1000,
      };
      const draft2: LabelDraftRecord = {
        id: "draft-2",
        name: "EU Battery DPP 80x50",
        document: {
          ...SAMPLE_LABEL_DOCUMENT,
          id: "0195f2c0-7a1b-7000-8000-000000000099",
        },
        sampleData: { gtin: "03456789012340", lot: "BAT2027" },
        dpi: 600,
        updatedAt: 2000,
      };

      await adapter.saveDraft(draft1);
      await adapter.saveDraft(draft2);
      await adapter.setActiveDraftId("draft-2");

      const drafts = await adapter.listDrafts();
      expect(drafts.map((d) => d.id)).toEqual(["draft-2", "draft-1"]);
      expect(await adapter.getActiveDraftId()).toBe("draft-2");
      expect((await adapter.getDraft("draft-1"))?.name).toBe("GS1 Logistics 100x60");

      const fragment: MasterFragmentRecord = {
        id: "frag-eu-header",
        name: "EU INCO Header Block",
        width_um: 90_000,
        height_um: 18_000,
        layers: SAMPLE_LABEL_DOCUMENT.layers.slice(0, 1),
        updatedAt: 1500,
      };
      await adapter.saveFragment(fragment);
      expect(await adapter.listFragments()).toHaveLength(1);

      const dataset: DatasetRecord = {
        id: "ds-skus",
        name: "dairy-skus.csv",
        format: "csv",
        rows: [
          { gtin: "03456789012340", lot: "LOT01" },
          { gtin: "03456789012357", lot: "LOT02" },
        ],
        updatedAt: 1800,
      };
      await adapter.saveDataset(dataset);
      const datasets = await adapter.listDatasets();
      expect(datasets).toHaveLength(1);
      expect(datasets[0]?.rows).toHaveLength(2);

      // Deleting records removes them cleanly.
      await adapter.deleteDraft("draft-1");
      await adapter.deleteFragment("frag-eu-header");
      await adapter.deleteDataset("ds-skus");

      expect((await adapter.listDrafts()).map((d) => d.id)).toEqual(["draft-2"]);
      expect(await adapter.listFragments()).toHaveLength(0);
      expect(await adapter.listDatasets()).toHaveLength(0);
    });
  });
}

describe("Studio persistence adapters", () => {
  it("exposes all four required IndexedDB object store names", () => {
    expect(STUDIO_IDB_STORES).toEqual({
      drafts: "drafts",
      fragments: "fragments",
      datasets: "datasets",
      meta: "meta",
    });
  });

  runAdapterContractSuite("In-memory persistence adapter", () => createInMemoryPersistence());
  runAdapterContractSuite("IndexedDB persistence adapter", () =>
    createIndexedDbPersistence("zetik-test-db", createFakeIdbFactory()),
  );
});
