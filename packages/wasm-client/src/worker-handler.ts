import type {
  DemoApprovalSeal,
  DemoApprovalVerification,
  EpcOutcome,
  Gs1AuditReport,
  LabelAuditReport,
  MigrationReport,
  NdefOutcome,
  StructuralDiffEntry,
  OverlayBox,
  WorkerRequest,
  WorkerResponse,
  ZetikWasmModule,
} from "./types.js";

export type WorkerPostMessage = (
  message: WorkerResponse,
  transfer?: Transferable[],
) => void;

function toOwnedArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  if (
    bytes.buffer instanceof ArrayBuffer &&
    bytes.byteOffset === 0 &&
    bytes.byteLength === bytes.buffer.byteLength
  ) {
    return bytes.buffer;
  }
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy.buffer;
}

/**
 * Executes a single WorkerRequest against the initialized zetik-wasm module
 * and posts the response using zero-copy Transferable ArrayBuffers where applicable.
 */
export function handleWorkerRequest(
  wasm: ZetikWasmModule,
  request: WorkerRequest,
  postMessage: WorkerPostMessage,
): void {
  try {
    switch (request.method) {
      case "renderPreview": {
        const frame = wasm.render_preview_rgba(
          request.docJson,
          request.dataJson,
          request.optionsJson,
        );
        try {
          const widthDots = frame.width_dots;
          const heightDots = frame.height_dots;
          const pageCount = frame.page_count;
          const overlays = JSON.parse(frame.overlays_json) as OverlayBox[];
          const rgbaBuffer = toOwnedArrayBuffer(frame.rgba);

          postMessage(
            {
              id: request.id,
              ok: true,
              method: "renderPreview",
              result: {
                widthDots,
                heightDots,
                pageCount,
                rgbaBuffer,
                overlays,
              },
            },
            [rgbaBuffer],
          );
        } finally {
          frame.free();
        }
        return;
      }

      case "auditLabel": {
        const reportJson = wasm.audit_gs1_and_dpi(
          request.docJson,
          request.dataJson,
          request.optionsJson,
        );
        const result = JSON.parse(reportJson) as LabelAuditReport;
        postMessage({
          id: request.id,
          ok: true,
          method: "auditLabel",
          result,
        });
        return;
      }

      case "auditGs1String": {
        const reportJson = wasm.audit_gs1_string(request.rawInput, request.optionsJson);
        const result = JSON.parse(reportJson) as Gs1AuditReport;
        postMessage({
          id: request.id,
          ok: true,
          method: "auditGs1String",
          result,
        });
        return;
      }

      case "compile": {
        const bytes = wasm.compile_to_printer_lang(
          request.docJson,
          request.dataJson,
          request.optionsJson,
        );
        const buffer = toOwnedArrayBuffer(bytes);
        postMessage(
          {
            id: request.id,
            ok: true,
            method: "compile",
            result: buffer,
          },
          [buffer],
        );
        return;
      }

      case "previewRfidEpc": {
        const outcomeJson = wasm.preview_rfid_epc(request.docJson, request.dataJson);
        postMessage({
          id: request.id,
          ok: true,
          method: "previewRfidEpc",
          result: JSON.parse(outcomeJson) as EpcOutcome,
        });
        return;
      }

      case "decodeEpc": {
        const outcomeJson = wasm.decode_epc(request.hex);
        postMessage({
          id: request.id,
          ok: true,
          method: "decodeEpc",
          result: JSON.parse(outcomeJson) as EpcOutcome,
        });
        return;
      }

      case "previewNdefUri": {
        const outcomeJson = wasm.preview_ndef_uri(request.digitalLink);
        postMessage({
          id: request.id,
          ok: true,
          method: "previewNdefUri",
          result: JSON.parse(outcomeJson) as NdefOutcome,
        });
        return;
      }

      case "structuralDiff": {
        const entriesJson = wasm.structural_diff_json(request.oldJson, request.newJson);
        postMessage({
          id: request.id,
          ok: true,
          method: "structuralDiff",
          result: JSON.parse(entriesJson) as StructuralDiffEntry[],
        });
        return;
      }

      case "migrateLegacyStream": {
        const frame = wasm.migrate_legacy_stream(request.streamBytes, request.optionsJson);
        try {
          const report = JSON.parse(frame.report_json) as MigrationReport;
          const referenceWidthDots = frame.reference_width_dots;
          const referenceHeightDots = frame.reference_height_dots;
          const referenceRgbaBuffer = toOwnedArrayBuffer(frame.reference_rgba);
          const reconstructedWidthDots = frame.reconstructed_width_dots;
          const reconstructedHeightDots = frame.reconstructed_height_dots;
          const reconstructedRgbaBuffer = toOwnedArrayBuffer(frame.reconstructed_rgba);

          postMessage(
            {
              id: request.id,
              ok: true,
              method: "migrateLegacyStream",
              result: {
                report,
                referenceWidthDots,
                referenceHeightDots,
                referenceRgbaBuffer,
                reconstructedWidthDots,
                reconstructedHeightDots,
                reconstructedRgbaBuffer,
              },
            },
            [referenceRgbaBuffer, reconstructedRgbaBuffer],
          );
        } finally {
          frame.free();
        }
        return;
      }

      case "signDemoApproval": {
        const sealJson = wasm.sign_demo_approval(request.requestJson);
        postMessage({
          id: request.id,
          ok: true,
          method: "signDemoApproval",
          result: JSON.parse(sealJson) as DemoApprovalSeal,
        });
        return;
      }

      case "verifyDemoApproval": {
        const verdictJson = wasm.verify_demo_approval(request.requestJson);
        postMessage({
          id: request.id,
          ok: true,
          method: "verifyDemoApproval",
          result: JSON.parse(verdictJson) as DemoApprovalVerification,
        });
        return;
      }
    }
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    postMessage({
      id: request.id,
      ok: false,
      error: message,
    });
  }
}
