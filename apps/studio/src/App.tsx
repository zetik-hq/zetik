import { useEffect, useRef, type ReactNode } from "react";
import {
  I18nProvider,
  ThemeProvider,
  type Locale,
  type ThemeMode,
} from "@zetik/ui";
import { createWorkerWasmClient, type WasmClient } from "@zetik/wasm-client";
import { StudioWorkspace } from "./components/StudioWorkspace.js";
import type { BinaryDownloader } from "./lib/exporters.js";
import type { StudioPersistenceAdapter } from "./lib/indexeddb.js";
import { StudioStoreProvider } from "./store/StudioStoreProvider.js";
import type { StudioInitialState, StudioStore } from "./store/studio-store.js";

export interface StudioAppProps {
  wasmClient?: WasmClient;
  store?: StudioStore;
  persistence?: StudioPersistenceAdapter;
  binaryDownloader?: BinaryDownloader;
  initialState?: StudioInitialState;
  initialLocale?: Locale;
  initialTheme?: ThemeMode;
  /** Optional documentation site origin (defaults to VITE_DOCS_URL when set). */
  docsUrl?: string;
  topBarActions?: ReactNode;
  leftPanel?: ReactNode;
  rightPanel?: ReactNode;
  /**
   * Stable factory for the worker client Screen 2 owns while it is open.
   * Defaults to a dedicated Web Worker client when `wasmClient` is not
   * injected; with an injected `wasmClient`, Screen 2 shares it.
   */
  createGovernanceClient?: () => WasmClient;
}

const DEFAULT_DOCS_URL = (
  (import.meta as unknown as { env?: Record<string, string | undefined> }).env?.[
    "VITE_DOCS_URL"
  ] ?? ""
).trim();

const createDedicatedWorkerClient = (): WasmClient => createWorkerWasmClient();

/** Root Studio application component with injectable WasmClient and StudioStore for testing. */
export function StudioApp({
  wasmClient,
  store,
  persistence,
  binaryDownloader,
  initialState,
  initialLocale,
  initialTheme,
  docsUrl = DEFAULT_DOCS_URL,
  topBarActions,
  leftPanel,
  rightPanel,
  createGovernanceClient,
}: StudioAppProps) {
  const governanceFactory =
    createGovernanceClient ?? (wasmClient ? undefined : createDedicatedWorkerClient);
  const ownedClientRef = useRef<WasmClient | null>(null);
  if (!wasmClient && !ownedClientRef.current) {
    ownedClientRef.current = createWorkerWasmClient();
  }
  const activeClient = wasmClient ?? (ownedClientRef.current as WasmClient);

  useEffect(() => {
    return () => {
      ownedClientRef.current?.dispose();
      ownedClientRef.current = null;
    };
  }, []);

  return (
    <ThemeProvider {...(initialTheme !== undefined ? { initialTheme } : {})}>
      <I18nProvider {...(initialLocale !== undefined ? { initialLocale } : {})}>
        <StudioStoreProvider
          {...(store !== undefined ? { store } : {})}
          {...(initialState !== undefined ? { initialState } : {})}
        >
          <StudioWorkspace
            client={activeClient}
            docsUrl={docsUrl}
            {...(persistence !== undefined ? { persistence } : {})}
            {...(binaryDownloader !== undefined ? { binaryDownloader } : {})}
            {...(topBarActions !== undefined ? { topBarActions } : {})}
            {...(leftPanel !== undefined ? { leftPanel } : {})}
            {...(rightPanel !== undefined ? { rightPanel } : {})}
            {...(governanceFactory !== undefined ? { createGovernanceClient: governanceFactory } : {})}
          />
        </StudioStoreProvider>
      </I18nProvider>
    </ThemeProvider>
  );
}
