import { WasmCancelledError } from "./errors.js";
import type {
  AuditLabelOptions,
  AuditStringOptions,
  CompileOptions,
  DemoApprovalRequest,
  DemoApprovalSeal,
  DemoApprovalVerification,
  DemoApprovalVerifyRequest,
  EpcOutcome,
  Gs1AuditReport,
  LabelAuditReport,
  MigrateStreamOptions,
  MigrationFrameResult,
  NdefOutcome,
  PreviewFrameResult,
  PreviewOptions,
  StructuralDiffEntry,
  WasmClient,
  WorkerLike,
  WorkerRequest,
  WorkerResponse,
} from "./types.js";

type CancellableChannel =
  | "renderPreview"
  | "auditLabel"
  | "auditGs1String"
  | "previewRfidEpc"
  | "decodeEpc"
  | "previewNdefUri";

interface PendingEntry {
  channel?: CancellableChannel;
  resolve: (value: unknown) => void;
  reject: (reason: unknown) => void;
}

function defaultWorkerFactory(): WorkerLike {
  return new Worker(new URL("./worker.ts", import.meta.url), {
    type: "module",
  }) as unknown as WorkerLike;
}

/**
 * Creates a WasmClient backed by a dedicated Web Worker with zero-copy Transferable
 * ArrayBuffer transfers and latest-wins cancellation on interactive preview/audit channels.
 */
export function createWorkerWasmClient(
  workerFactory: () => WorkerLike = defaultWorkerFactory,
): WasmClient {
  const worker = workerFactory();
  let nextId = 1;
  let disposed = false;

  const pending = new Map<number, PendingEntry>();
  const latestByChannel = new Map<CancellableChannel, number>();

  const handleMessage = (event: MessageEvent<WorkerResponse>): void => {
    const response = event.data;
    const entry = pending.get(response.id);
    if (!entry) {
      return;
    }
    pending.delete(response.id);
    if (entry.channel && latestByChannel.get(entry.channel) === response.id) {
      latestByChannel.delete(entry.channel);
    }

    if (!response.ok) {
      entry.reject(new Error(response.error));
      return;
    }

    switch (response.method) {
      case "renderPreview": {
        const { widthDots, heightDots, pageCount, rgbaBuffer, overlays } = response.result;
        entry.resolve({
          widthDots,
          heightDots,
          pageCount,
          rgba: new Uint8ClampedArray(rgbaBuffer),
          overlays,
        } satisfies PreviewFrameResult);
        return;
      }
      case "auditLabel":
      case "auditGs1String":
      case "previewRfidEpc":
      case "decodeEpc":
      case "previewNdefUri":
      case "structuralDiff":
      case "signDemoApproval":
      case "verifyDemoApproval": {
        entry.resolve(response.result);
        return;
      }
      case "migrateLegacyStream": {
        const {
          report,
          referenceWidthDots,
          referenceHeightDots,
          referenceRgbaBuffer,
          reconstructedWidthDots,
          reconstructedHeightDots,
          reconstructedRgbaBuffer,
        } = response.result;
        entry.resolve({
          report,
          referenceWidthDots,
          referenceHeightDots,
          referenceRgba: new Uint8ClampedArray(referenceRgbaBuffer),
          reconstructedWidthDots,
          reconstructedHeightDots,
          reconstructedRgba: new Uint8ClampedArray(reconstructedRgbaBuffer),
        } satisfies MigrationFrameResult);
        return;
      }
      case "compile": {
        entry.resolve(new Uint8Array(response.result));
        return;
      }
    }
  };

  const handleError = (event: ErrorEvent): void => {
    const err = new Error(event.message || "zetik-wasm Web Worker error");
    for (const entry of pending.values()) {
      entry.reject(err);
    }
    pending.clear();
    latestByChannel.clear();
  };

  worker.addEventListener("message", handleMessage);
  worker.addEventListener("error", handleError);

  function enqueue<T>(
    buildRequest: (id: number) => WorkerRequest,
    channel?: CancellableChannel,
  ): Promise<T> {
    if (disposed) {
      return Promise.reject(new WasmCancelledError("WasmClient has been disposed"));
    }

    const id = nextId++;

    if (channel) {
      const previousId = latestByChannel.get(channel);
      if (previousId !== undefined) {
        const previousEntry = pending.get(previousId);
        if (previousEntry) {
          pending.delete(previousId);
          previousEntry.reject(
            new WasmCancelledError(`Superseded by newer ${channel} request`),
          );
        }
      }
      latestByChannel.set(channel, id);
    }

    return new Promise<T>((resolve, reject) => {
      const entry: PendingEntry = {
        resolve: resolve as (value: unknown) => void,
        reject,
      };
      if (channel !== undefined) {
        entry.channel = channel;
      }
      pending.set(id, entry);
      worker.postMessage(buildRequest(id));
    });
  }

  return {
    renderPreview(
      docJson: string,
      dataJson = "{}",
      options: PreviewOptions = {},
    ): Promise<PreviewFrameResult> {
      return enqueue<PreviewFrameResult>(
        (id) => ({
          id,
          method: "renderPreview",
          docJson,
          dataJson,
          optionsJson: JSON.stringify(options),
        }),
        "renderPreview",
      );
    },

    auditLabel(
      docJson: string,
      dataJson = "{}",
      options: AuditLabelOptions = {},
    ): Promise<LabelAuditReport> {
      return enqueue<LabelAuditReport>(
        (id) => ({
          id,
          method: "auditLabel",
          docJson,
          dataJson,
          optionsJson: JSON.stringify(options),
        }),
        "auditLabel",
      );
    },

    auditGs1String(
      rawInput: string,
      options: AuditStringOptions = {},
    ): Promise<Gs1AuditReport> {
      return enqueue<Gs1AuditReport>(
        (id) => ({
          id,
          method: "auditGs1String",
          rawInput,
          optionsJson: JSON.stringify(options),
        }),
        "auditGs1String",
      );
    },

    compile(
      docJson: string,
      dataJson: string,
      options: CompileOptions,
    ): Promise<Uint8Array> {
      return enqueue<Uint8Array>((id) => ({
        id,
        method: "compile",
        docJson,
        dataJson,
        optionsJson: JSON.stringify(options),
      }));
    },

    previewRfidEpc(docJson: string, dataJson = "{}"): Promise<EpcOutcome> {
      return enqueue<EpcOutcome>(
        (id) => ({ id, method: "previewRfidEpc", docJson, dataJson }),
        "previewRfidEpc",
      );
    },

    decodeEpc(hex: string): Promise<EpcOutcome> {
      return enqueue<EpcOutcome>((id) => ({ id, method: "decodeEpc", hex }), "decodeEpc");
    },

    previewNdefUri(digitalLink: string): Promise<NdefOutcome> {
      return enqueue<NdefOutcome>(
        (id) => ({ id, method: "previewNdefUri", digitalLink }),
        "previewNdefUri",
      );
    },

    structuralDiff(oldDocJson: string, newDocJson: string): Promise<StructuralDiffEntry[]> {
      return enqueue<StructuralDiffEntry[]>((id) => ({
        id,
        method: "structuralDiff",
        oldJson: oldDocJson,
        newJson: newDocJson,
      }));
    },

    migrateLegacyStream(
      streamBytes: Uint8Array,
      options: MigrateStreamOptions = {},
    ): Promise<MigrationFrameResult> {
      return enqueue<MigrationFrameResult>((id) => ({
        id,
        method: "migrateLegacyStream",
        streamBytes,
        optionsJson: JSON.stringify(options),
      }));
    },

    signDemoApproval(request: DemoApprovalRequest): Promise<DemoApprovalSeal> {
      return enqueue<DemoApprovalSeal>((id) => ({
        id,
        method: "signDemoApproval",
        requestJson: JSON.stringify(request),
      }));
    },

    verifyDemoApproval(request: DemoApprovalVerifyRequest): Promise<DemoApprovalVerification> {
      return enqueue<DemoApprovalVerification>((id) => ({
        id,
        method: "verifyDemoApproval",
        requestJson: JSON.stringify(request),
      }));
    },

    dispose(): void {
      if (disposed) {
        return;
      }
      disposed = true;
      worker.removeEventListener("message", handleMessage);
      worker.removeEventListener("error", handleError);
      worker.terminate();
      for (const entry of pending.values()) {
        entry.reject(new WasmCancelledError("WasmClient has been disposed"));
      }
      pending.clear();
      latestByChannel.clear();
    },
  };
}
