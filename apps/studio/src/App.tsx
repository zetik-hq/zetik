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
  topBarActions?: ReactNode;
  leftPanel?: ReactNode;
  rightPanel?: ReactNode;
}

/** Root Studio application component with injectable WasmClient and StudioStore for testing. */
export function StudioApp({
  wasmClient,
  store,
  persistence,
  binaryDownloader,
  initialState,
  initialLocale,
  initialTheme,
  topBarActions,
  leftPanel,
  rightPanel,
}: StudioAppProps) {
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
            {...(persistence !== undefined ? { persistence } : {})}
            {...(binaryDownloader !== undefined ? { binaryDownloader } : {})}
            {...(topBarActions !== undefined ? { topBarActions } : {})}
            {...(leftPanel !== undefined ? { leftPanel } : {})}
            {...(rightPanel !== undefined ? { rightPanel } : {})}
          />
        </StudioStoreProvider>
      </I18nProvider>
    </ThemeProvider>
  );
}
