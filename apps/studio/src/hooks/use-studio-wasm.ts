import { useEffect, useMemo, useRef } from "react";
import { isWasmCancelledError, type WasmClient } from "@zetik/wasm-client";
import { useStudioStore, useStudioStoreApi } from "../store/StudioStoreProvider.js";

/**
 * Synchronizes the active Zetik IR document, sample data, and DPI with the injectable WasmClient.
 *
 * Performance strategy:
 * - At 600 dpi during an active pointer drag/resize gesture, defers Wasm re-renders until pointerup
 *   while the SVG/HTML overlay tracks pointer coordinates at 60 fps.
 * - At 203/300 dpi during an active gesture, coalesces Wasm re-renders onto requestAnimationFrame.
 * - Outside active gestures (DPI switch, click, nudge, Undo/Redo, pointerup), renders immediately.
 */
export function useStudioWasm(client: WasmClient): void {
  const storeApi = useStudioStoreApi();
  const document = useStudioStore((s) => s.document);
  const sampleData = useStudioStore((s) => s.sampleData);
  const dpi = useStudioStore((s) => s.dpi);
  const validationProfile = useStudioStore((s) => s.validationProfile);
  const isGestureActive = useStudioStore((s) => s.gestureBaseDocument !== null);

  const docJson = useMemo(() => JSON.stringify(document), [document]);
  const dataJson = useMemo(() => JSON.stringify(sampleData), [sampleData]);
  const requestSeqRef = useRef(0);
  const rafIdRef = useRef<number | null>(null);

  useEffect(() => {
    if (rafIdRef.current !== null) {
      cancelAnimationFrame(rafIdRef.current);
      rafIdRef.current = null;
    }

    // At 600 dpi, wait for pointerup before rasterizing the high-density bitmap.
    if (isGestureActive && dpi === 600) {
      return;
    }

    let cancelled = false;

    const dispatchRender = () => {
      const seq = ++requestSeqRef.current;
      storeApi.getState().setEngineRendering(true);

      void Promise.all([
        client.renderPreview(docJson, dataJson, { dpi }),
        client.auditLabel(docJson, dataJson, { dpi, validation_profile: validationProfile }),
      ])
        .then(([frame, audit]) => {
          if (cancelled || seq !== requestSeqRef.current) {
            return;
          }
          storeApi.getState().setEngineResult(frame, audit);
        })
        .catch((error: unknown) => {
          if (cancelled || seq !== requestSeqRef.current || isWasmCancelledError(error)) {
            return;
          }
          const message = error instanceof Error ? error.message : String(error);
          storeApi.getState().setEngineError(message);
        });
    };

    if (isGestureActive) {
      rafIdRef.current = requestAnimationFrame(() => {
        rafIdRef.current = null;
        if (!cancelled) {
          dispatchRender();
        }
      });
    } else {
      dispatchRender();
    }

    return () => {
      cancelled = true;
      if (rafIdRef.current !== null) {
        cancelAnimationFrame(rafIdRef.current);
        rafIdRef.current = null;
      }
    };
  }, [client, docJson, dataJson, dpi, validationProfile, isGestureActive, storeApi]);
}
