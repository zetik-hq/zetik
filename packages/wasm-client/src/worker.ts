/// <reference lib="webworker" />

import initWasm, {
  audit_gs1_and_dpi,
  audit_gs1_string,
  compile_to_printer_lang,
  decode_epc,
  preview_ndef_uri,
  structural_diff_json,
  preview_rfid_epc,
  render_preview_rgba,
} from "../pkg/zetik_wasm.js";
import type { WorkerRequest, WorkerResponse, ZetikWasmModule } from "./types.js";
import { handleWorkerRequest } from "./worker-handler.js";

const workerScope: DedicatedWorkerGlobalScope = self as DedicatedWorkerGlobalScope;

let wasmReady: Promise<ZetikWasmModule> | null = null;

function ensureWasm(): Promise<ZetikWasmModule> {
  if (!wasmReady) {
    wasmReady = initWasm().then(() => ({
      render_preview_rgba,
      audit_gs1_and_dpi,
      audit_gs1_string,
      compile_to_printer_lang,
      preview_rfid_epc,
      decode_epc,
      preview_ndef_uri,
      structural_diff_json,
    }));
  }
  return wasmReady;
}

workerScope.addEventListener("message", (event: MessageEvent<WorkerRequest>) => {
  const request = event.data;
  void ensureWasm()
    .then((wasm) => {
      handleWorkerRequest(wasm, request, (response: WorkerResponse, transfer?: Transferable[]) => {
        if (transfer && transfer.length > 0) {
          workerScope.postMessage(response, transfer);
        } else {
          workerScope.postMessage(response);
        }
      });
    })
    .catch((error: unknown) => {
      const message = error instanceof Error ? error.message : String(error);
      workerScope.postMessage({
        id: request.id,
        ok: false,
        error: `Failed to initialize zetik-wasm: ${message}`,
      } satisfies WorkerResponse);
    });
});
