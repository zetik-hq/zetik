import { createContext, useContext, useRef, type ReactNode } from "react";
import { useStore } from "zustand";
import {
  createStudioStore,
  type StudioInitialState,
  type StudioState,
  type StudioStore,
} from "./studio-store.js";

const StudioStoreContext = createContext<StudioStore | null>(null);

export interface StudioStoreProviderProps {
  store?: StudioStore;
  initialState?: StudioInitialState;
  children: ReactNode;
}

/** Provides an isolated Zustand v5 StudioStore to the Studio workspace tree. */
export function StudioStoreProvider({
  store,
  initialState,
  children,
}: StudioStoreProviderProps) {
  const storeRef = useRef<StudioStore | null>(null);
  if (!store && !storeRef.current) {
    storeRef.current = createStudioStore(initialState);
  }
  const activeStore = store ?? (storeRef.current as StudioStore);

  return (
    <StudioStoreContext.Provider value={activeStore}>{children}</StudioStoreContext.Provider>
  );
}

/** Reads reactive slices from the Studio Zustand v5 store. */
export function useStudioStore<T>(selector: (state: StudioState) => T): T {
  const store = useContext(StudioStoreContext);
  if (!store) {
    throw new Error("useStudioStore must be used inside StudioStoreProvider");
  }
  return useStore(store, selector);
}

/** Returns the underlying StudioStore API for imperative actions or subscriptions. */
export function useStudioStoreApi(): StudioStore {
  const store = useContext(StudioStoreContext);
  if (!store) {
    throw new Error("useStudioStoreApi must be used inside StudioStoreProvider");
  }
  return store;
}
