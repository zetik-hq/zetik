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
      const referenceDate = new Date().toISOString().slice(0, 10);
      storeApi.getState().setEngineRendering(true);

      void Promise.allSettled([
        client.renderPreview(docJson, dataJson, {
          dpi,
          reference_date: referenceDate,
          holiday_country: "FR",
        }),
        client.auditLabel(docJson, dataJson, {
          dpi,
          validation_profile: validationProfile,
          reference_date: referenceDate,
          holiday_country: "FR",
        }),
      ]).then(([frameResult, auditResult]) => {
        if (cancelled || seq !== requestSeqRef.current) {
          return;
        }
        if (
          (frameResult.status === "rejected" && isWasmCancelledError(frameResult.reason)) ||
          (auditResult.status === "rejected" && isWasmCancelledError(auditResult.reason))
        ) {
          return;
        }
        if (frameResult.status === "fulfilled" && auditResult.status === "fulfilled") {
          storeApi.getState().setEngineResult(frameResult.value, auditResult.value);
          return;
        }
        const err =
          frameResult.status === "rejected"
            ? frameResult.reason
            : auditResult.status === "rejected"
              ? auditResult.reason
              : new Error("Unknown engine error");
        const message = err instanceof Error ? err.message : String(err);
        const resolvedAudit = auditResult.status === "fulfilled" ? auditResult.value : undefined;
        storeApi.getState().setEngineError(message, resolvedAudit);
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

  // Live EPC preview for the RFID block. It runs on its own latest-wins channel and stays
  // idle when the document has no RFID block.
  const rfidJson = useMemo(
    () => (document.rfid === undefined ? null : JSON.stringify(document.rfid)),
    [document.rfid],
  );
  useEffect(() => {
    if (rfidJson === null) {
      storeApi.getState().setRfidEpc(null);
      return;
    }
    let cancelled = false;
    client.previewRfidEpc(docJson, dataJson).then(
      (outcome) => {
        if (!cancelled) {
          storeApi.getState().setRfidEpc(outcome);
        }
      },
      (err: unknown) => {
        if (cancelled || isWasmCancelledError(err)) {
          return;
        }
        storeApi.getState().setRfidEpc({
          status: "invalid",
          code: "engine_error",
          message: err instanceof Error ? err.message : String(err),
        });
      },
    );
    return () => {
      cancelled = true;
    };
  }, [client, docJson, dataJson, rfidJson, storeApi]);
}
