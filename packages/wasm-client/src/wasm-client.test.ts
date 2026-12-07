import { describe, expect, it, vi } from "vitest";
import {
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  WasmCancelledError,
  createFakeWasmClient,
  createWorkerWasmClient,
  handleWorkerRequest,
  isWasmCancelledError,
  type WorkerLike,
  type WorkerRequest,
  type WorkerResponse,
  type ZetikWasmModule,
} from "./index.js";

class MockWorker implements WorkerLike {
  public readonly posted: WorkerRequest[] = [];
  public terminated = false;
  private readonly messageListeners = new Set<(event: MessageEvent<WorkerResponse>) => void>();
  private readonly errorListeners = new Set<(event: ErrorEvent) => void>();

  public postMessage(message: WorkerRequest): void {
    this.posted.push(message);
  }

  public terminate(): void {
    this.terminated = true;
  }

  public addEventListener(
    type: "message" | "error",
    listener: ((event: MessageEvent<WorkerResponse>) => void) | ((event: ErrorEvent) => void),
  ): void {
    if (type === "message") {
      this.messageListeners.add(listener as (event: MessageEvent<WorkerResponse>) => void);
    } else {
      this.errorListeners.add(listener as (event: ErrorEvent) => void);
    }
  }

  public removeEventListener(
    type: "message" | "error",
    listener: ((event: MessageEvent<WorkerResponse>) => void) | ((event: ErrorEvent) => void),
  ): void {
    if (type === "message") {
      this.messageListeners.delete(listener as (event: MessageEvent<WorkerResponse>) => void);
    } else {
      this.errorListeners.delete(listener as (event: ErrorEvent) => void);
    }
  }

  public emitResponse(response: WorkerResponse): void {
    const event = { data: response } as MessageEvent<WorkerResponse>;
    for (const listener of this.messageListeners) {
      listener(event);
    }
  }
}

describe("@zetik/wasm-client worker protocol", () => {
  it("cancels stale in-flight renderPreview requests using latest-wins semantics", async () => {
    const worker = new MockWorker();
    const client = createWorkerWasmClient(() => worker);

    const docJson = JSON.stringify(SAMPLE_LABEL_DOCUMENT);
    const dataJson = JSON.stringify(SAMPLE_LABEL_DATA);

    const firstPromise = client.renderPreview(docJson, dataJson, { dpi: 203 });
    const secondPromise = client.renderPreview(docJson, dataJson, { dpi: 300 });

    await expect(firstPromise).rejects.toThrow(WasmCancelledError);
    await firstPromise.catch((err: unknown) => {
      expect(isWasmCancelledError(err)).toBe(true);
    });

    expect(worker.posted).toHaveLength(2);
    const firstReq = worker.posted[0];
    const secondReq = worker.posted[1];
    expect(firstReq?.method).toBe("renderPreview");
    expect(secondReq?.method).toBe("renderPreview");

    // Stale response for request 1 should be ignored safely.
    if (firstReq) {
      worker.emitResponse({
        id: firstReq.id,
        ok: true,
        method: "renderPreview",
        result: {
          widthDots: 10,
          heightDots: 10,
          pageCount: 1,
          rgbaBuffer: new Uint8Array(400).buffer,
          overlays: [],
        },
      });
    }

    // Response for request 2 resolves cleanly.
    const latestBytes = new Uint8Array(16).fill(255);
    if (secondReq) {
      worker.emitResponse({
        id: secondReq.id,
        ok: true,
        method: "renderPreview",
        result: {
          widthDots: 2,
          heightDots: 2,
          pageCount: 1,
          rgbaBuffer: latestBytes.buffer,
          overlays: [
            {
              layer_id: "gs1_bar",
              kind: "quiet_zone",
              bounds: { x: 0, y: 0, width: 2, height: 2 },
            },
          ],
        },
      });
    }

    const result = await secondPromise;
    expect(result.widthDots).toBe(2);
    expect(result.heightDots).toBe(2);
    expect(result.rgba).toBeInstanceOf(Uint8ClampedArray);
    expect(result.rgba.byteLength).toBe(16);
    expect(result.overlays).toHaveLength(1);
    client.dispose();
  });

  it("keeps renderPreview and auditLabel channels independent while cancelling within each channel", async () => {
    const worker = new MockWorker();
    const client = createWorkerWasmClient(() => worker);

    const docJson = JSON.stringify(SAMPLE_LABEL_DOCUMENT);
    const dataJson = JSON.stringify(SAMPLE_LABEL_DATA);

    const previewPromise = client.renderPreview(docJson, dataJson, { dpi: 300 });
    const auditPromise = client.auditLabel(docJson, dataJson, { dpi: 300 });

    const previewReq = worker.posted[0];
    const auditReq = worker.posted[1];
    expect(previewReq?.method).toBe("renderPreview");
    expect(auditReq?.method).toBe("auditLabel");

    if (previewReq) {
      worker.emitResponse({
        id: previewReq.id,
        ok: true,
        method: "renderPreview",
        result: {
          widthDots: 1,
          heightDots: 1,
          pageCount: 1,
          rgbaBuffer: new Uint8Array([0, 0, 0, 255]).buffer,
          overlays: [],
        },
      });
    }

    if (auditReq) {
      worker.emitResponse({
        id: auditReq.id,
        ok: true,
        method: "auditLabel",
        result: {
          dpi: 300,
          dot_pitch_nm: 84667,
          page_count: 1,
          is_valid: true,
          iso_grade: "A",
          ir_validation: { profile: "standard", diagnostics: [] },
          render_diagnostics: [],
          barcodes: [],
        },
      });
    }

    const [preview, audit] = await Promise.all([previewPromise, auditPromise]);
    expect(preview.widthDots).toBe(1);
    expect(audit.iso_grade).toBe("A");
    client.dispose();
  });

  it("terminates worker and rejects pending requests on dispose()", async () => {
    const worker = new MockWorker();
    const client = createWorkerWasmClient(() => worker);

    const pending = client.auditGs1String("(01)03456789012340");
    client.dispose();

    expect(worker.terminated).toBe(true);
    await expect(pending).rejects.toThrow(WasmCancelledError);
  });

  it("transfers RGBA ArrayBuffer zero-copy and frees PreviewFrame in handleWorkerRequest", () => {
    const freeSpy = vi.fn();
    const rgba = new Uint8Array([10, 20, 30, 255]);
    const mockWasm: ZetikWasmModule = {
      render_preview_rgba: () => ({
        width_dots: 1,
        height_dots: 1,
        page_count: 1,
        rgba,
        overlays_json: JSON.stringify([
          {
            layer_id: "border",
            kind: "shape_box",
            bounds: { x: 0, y: 0, width: 1, height: 1 },
          },
        ]),
        free: freeSpy,
      }),
      audit_gs1_and_dpi: () => "{}",
      audit_gs1_string: () => "{}",
      compile_to_printer_lang: () => new Uint8Array([94, 88, 65]),
    };

    const postMessage = vi.fn();

    handleWorkerRequest(
      mockWasm,
      {
        id: 42,
        method: "renderPreview",
        docJson: "{}",
        dataJson: "{}",
        optionsJson: "{}",
      },
      postMessage,
    );

    expect(freeSpy).toHaveBeenCalledTimes(1);
    expect(postMessage).toHaveBeenCalledTimes(1);
    const [response, transfer] = postMessage.mock.calls[0] as [WorkerResponse, Transferable[]];
    expect(response.ok).toBe(true);
    expect(transfer).toHaveLength(1);
    expect(transfer[0]).toBe(rgba.buffer);

    handleWorkerRequest(
      mockWasm,
      {
        id: 43,
        method: "compile",
        docJson: "{}",
        dataJson: "{}",
        optionsJson: JSON.stringify({ target: "zpl2" }),
      },
      postMessage,
    );

    const [compileResponse, compileTransfer] = postMessage.mock.calls[1] as [
      WorkerResponse,
      Transferable[],
    ];
    expect(compileResponse.ok).toBe(true);
    expect(compileTransfer).toHaveLength(1);
    expect(compileTransfer[0]).toBeInstanceOf(ArrayBuffer);
  });
});

describe("createFakeWasmClient deterministic test double", () => {
  it("renders deterministic thermal dimensions per DPI and audits Grade A / INCO violations", async () => {
    const client = createFakeWasmClient();
    const docJson = JSON.stringify(SAMPLE_LABEL_DOCUMENT);
    const dataJson = JSON.stringify(SAMPLE_LABEL_DATA);

    const frame203 = await client.renderPreview(docJson, dataJson, { dpi: 203 });
    const frame300 = await client.renderPreview(docJson, dataJson, { dpi: 300 });
    expect(frame203.widthDots).toBe(800);
    expect(frame203.heightDots).toBe(480);
    expect(frame203.rgba.byteLength).toBe(800 * 480 * 4);
    expect(frame300.widthDots).toBeGreaterThan(frame203.widthDots);

    const gradeA = await client.auditLabel(docJson, dataJson, { dpi: 300 });
    expect(gradeA.iso_grade).toBe("A");
    expect(gradeA.is_valid).toBe(true);

    const invalidIncoDoc = {
      ...SAMPLE_LABEL_DOCUMENT,
      layers: SAMPLE_LABEL_DOCUMENT.layers.map((layer) =>
        layer.type === "rich_text" ? { ...layer, font_size_um: 900 } : layer,
      ),
    };
    const gradeF = await client.auditLabel(JSON.stringify(invalidIncoDoc), dataJson, { dpi: 300 });
    expect(gradeF.iso_grade).toBe("F");
    expect(gradeF.is_valid).toBe(false);
    expect(gradeF.ir_validation.diagnostics.some((d) => d.severity === "error")).toBe(true);

    const gs1Report = await client.auditGs1String("(01)03456789012340(10)LOT2026A");
    expect(gs1Report.syntax_errors).toHaveLength(0);
    expect(gs1Report.elements.map((e) => e.ai)).toEqual(["01", "10"]);

    const compiled = await client.compile(docJson, dataJson, { target: "zpl2", dpi: 300 });
    expect(new TextDecoder().decode(compiled)).toContain("^XA");
    client.dispose();
  });

  it("enforces latest-wins cancellation on concurrent same-channel calls while keeping channels independent", async () => {
    const client = createFakeWasmClient();
    const docJson = JSON.stringify(SAMPLE_LABEL_DOCUMENT);
    const dataJson = JSON.stringify(SAMPLE_LABEL_DATA);

    const stalePreview = client.renderPreview(docJson, dataJson, { dpi: 203 });
    const latestPreview = client.renderPreview(docJson, dataJson, { dpi: 300 });
    const concurrentAudit = client.auditLabel(docJson, dataJson, { dpi: 300 });

    await expect(stalePreview).rejects.toThrow(WasmCancelledError);
    const [frame, audit] = await Promise.all([latestPreview, concurrentAudit]);
    expect(frame.widthDots).toBeGreaterThan(800);
    expect(audit.iso_grade).toBe("A");

    const pendingBeforeDispose = client.auditGs1String("(01)03456789012340");
    client.dispose();
    await expect(pendingBeforeDispose).rejects.toThrow(WasmCancelledError);
  });
});
