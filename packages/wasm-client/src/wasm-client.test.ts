import { describe, expect, it, vi } from "vitest";
import {
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  WasmCancelledError,
  createFakeWasmClient,
  createWorkerWasmClient,
  handleWorkerRequest,
  isWasmCancelledError,
  type StructuralDiffEntry,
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
      preview_rfid_epc: () => "{}",
      decode_epc: () => "{}",
      preview_ndef_uri: () => "{}",
      structural_diff_json: () => "[]",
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

  it("supersedes stale previewRfidEpc requests and resolves the latest EPC outcome", async () => {
    const worker = new MockWorker();
    const client = createWorkerWasmClient(() => worker);

    const stale = client.previewRfidEpc("{}", '{"serial":"1"}');
    const latest = client.previewRfidEpc("{}", '{"serial":"6789"}');
    await expect(stale).rejects.toThrow(WasmCancelledError);

    const latestReq = worker.posted[1];
    expect(latestReq).toMatchObject({ method: "previewRfidEpc", dataJson: '{"serial":"6789"}' });
    if (latestReq) {
      worker.emitResponse({
        id: latestReq.id,
        ok: true,
        method: "previewRfidEpc",
        result: {
          status: "ok",
          scheme: "sgtin_96",
          epc_hex: "3074257BF7194E4000001A85",
          pure_identity_uri: "urn:epc:id:sgtin:0614141.812345.6789",
          tag_uri: "urn:epc:tag:sgtin-96:3.0614141.812345.6789",
        },
      });
    }
    await expect(latest).resolves.toMatchObject({
      status: "ok",
      epc_hex: "3074257BF7194E4000001A85",
    });

    const decoded = client.decodeEpc("3074257BF7194E4000001A85");
    const decodeReq = worker.posted[2];
    expect(decodeReq).toMatchObject({ method: "decodeEpc", hex: "3074257BF7194E4000001A85" });
    if (decodeReq) {
      worker.emitResponse({
        id: decodeReq.id,
        ok: true,
        method: "decodeEpc",
        result: { status: "invalid", code: "invalid_epc", message: "bad" },
      });
    }
    await expect(decoded).resolves.toEqual({
      status: "invalid",
      code: "invalid_epc",
      message: "bad",
    });

    const ndef = client.previewNdefUri("https://id.gs1.org/01/09506000134352");
    const ndefReq = worker.posted[3];
    expect(ndefReq).toMatchObject({
      method: "previewNdefUri",
      digitalLink: "https://id.gs1.org/01/09506000134352",
    });
    if (ndefReq) {
      worker.emitResponse({
        id: ndefReq.id,
        ok: true,
        method: "previewNdefUri",
        result: { status: "invalid", code: "invalid_digital_link", message: "bad" },
      });
    }
    await expect(ndef).resolves.toEqual({
      status: "invalid",
      code: "invalid_digital_link",
      message: "bad",
    });
    client.dispose();
  });

  it("parses the wasm EPC preview and decode JSON in handleWorkerRequest", () => {
    const previewJson = JSON.stringify({
      status: "invalid",
      code: "serial_leading_zero",
      message: "invalid SGTIN-96 serial `06789`",
    });
    const decodeJson = JSON.stringify({
      status: "ok",
      scheme: "raw_hex",
      epc_hex: "E2801160",
      pure_identity_uri: null,
      tag_uri: "urn:epc:raw:32.xE2801160",
    });
    const ndefJson = JSON.stringify({
      status: "ok",
      uri: "https://id.gs1.org/01/09506000134352",
      ndef_hex: "D1011D550469642E6773312E6F72672F30312F3039353036303030313334333532",
      identifier_code: 4,
      short_record: true,
      byte_length: 33,
      signed: false,
    });
    const mockWasm: ZetikWasmModule = {
      render_preview_rgba: () => {
        throw new Error("unused");
      },
      audit_gs1_and_dpi: () => "{}",
      audit_gs1_string: () => "{}",
      compile_to_printer_lang: () => new Uint8Array(),
      preview_rfid_epc: (docJson, dataJson) =>
        docJson === "doc" && dataJson === "data" ? previewJson : "{}",
      decode_epc: (hex) => (hex === "E2801160" ? decodeJson : "{}"),
      preview_ndef_uri: (link) => (link === "https://id.gs1.org/01/09506000134352" ? ndefJson : "{}"),
      structural_diff_json: () => "[]",
    };
    const postMessage = vi.fn();

    handleWorkerRequest(
      mockWasm,
      { id: 7, method: "previewRfidEpc", docJson: "doc", dataJson: "data" },
      postMessage,
    );
    handleWorkerRequest(mockWasm, { id: 8, method: "decodeEpc", hex: "E2801160" }, postMessage);
    handleWorkerRequest(
      mockWasm,
      { id: 9, method: "previewNdefUri", digitalLink: "https://id.gs1.org/01/09506000134352" },
      postMessage,
    );

    expect(postMessage.mock.calls[0]?.[0]).toEqual({
      id: 7,
      ok: true,
      method: "previewRfidEpc",
      result: JSON.parse(previewJson) as unknown,
    });
    expect(postMessage.mock.calls[1]?.[0]).toEqual({
      id: 8,
      ok: true,
      method: "decodeEpc",
      result: JSON.parse(decodeJson) as unknown,
    });
    expect(postMessage.mock.calls[2]?.[0]).toEqual({
      id: 9,
      ok: true,
      method: "previewNdefUri",
      result: JSON.parse(ndefJson) as unknown,
    });
  });

  it("round-trips structuralDiff through the worker without a cancellation channel", async () => {
    const entries: StructuralDiffEntry[] = [
      { section: "layers", path: "layers.frame.x_um", kind: "modified", before: "1000", after: "1100" },
    ];
    const mockWasm: ZetikWasmModule = {
      render_preview_rgba: () => {
        throw new Error("unused");
      },
      audit_gs1_and_dpi: () => "{}",
      audit_gs1_string: () => "{}",
      compile_to_printer_lang: () => new Uint8Array(),
      preview_rfid_epc: () => "{}",
      decode_epc: () => "{}",
      preview_ndef_uri: () => "{}",
      structural_diff_json: (oldJson, newJson) =>
        oldJson === "old" && newJson === "new" ? JSON.stringify(entries) : "[]",
    };
    const postMessage = vi.fn();
    handleWorkerRequest(
      mockWasm,
      { id: 11, method: "structuralDiff", oldJson: "old", newJson: "new" },
      postMessage,
    );
    expect(postMessage.mock.calls[0]?.[0]).toEqual({
      id: 11,
      ok: true,
      method: "structuralDiff",
      result: entries,
    });

    const worker = new MockWorker();
    const client = createWorkerWasmClient(() => worker);
    const first = client.structuralDiff("a", "b");
    const second = client.structuralDiff("c", "d");
    const [firstReq, secondReq] = worker.posted;
    expect(firstReq).toMatchObject({ method: "structuralDiff", oldJson: "a", newJson: "b" });
    if (firstReq && secondReq) {
      worker.emitResponse({ id: secondReq.id, ok: true, method: "structuralDiff", result: [] });
      worker.emitResponse({ id: firstReq.id, ok: true, method: "structuralDiff", result: entries });
    }
    await expect(first).resolves.toEqual(entries);
    await expect(second).resolves.toEqual([]);
    client.dispose();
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

  it("previews raw hex EPCs and reports SGTIN-96 serial rule violations", async () => {
    const client = createFakeWasmClient();
    const rawDoc = {
      ...SAMPLE_LABEL_DOCUMENT,
      rfid: { scheme: "raw_hex", serial_expr: "payload" },
    };
    await expect(
      client.previewRfidEpc(JSON.stringify(rawDoc), '{"payload":"e2801160"}'),
    ).resolves.toEqual({
      status: "ok",
      scheme: "raw_hex",
      epc_hex: "E2801160",
      pure_identity_uri: null,
      tag_uri: "urn:epc:raw:32.xE2801160",
    });

    // GS1 TDS 2.3 SGTIN-96 example.
    const tdsDoc = {
      ...SAMPLE_LABEL_DOCUMENT,
      variables: { gtin: { type: "gs1_gtin14" } },
      rfid: {
        scheme: "sgtin_96",
        gs1_company_prefix: "0614141",
        serial_expr: "serial",
        filter_value: 3,
      },
    };
    await expect(
      client.previewRfidEpc(JSON.stringify(tdsDoc), '{"gtin":"80614141123458","serial":"06789"}'),
    ).resolves.toMatchObject({ status: "invalid", code: "serial_leading_zero" });
    await expect(
      client.previewRfidEpc(
        JSON.stringify(tdsDoc),
        '{"gtin":"80614141123458","serial":"6789"}',
      ),
    ).resolves.toEqual({
      status: "ok",
      scheme: "sgtin_96",
      epc_hex: "3074257BF7194E4000001A85",
      pure_identity_uri: "urn:epc:id:sgtin:0614141.812345.6789",
      tag_uri: "urn:epc:tag:sgtin-96:3.0614141.812345.6789",
    });

    await expect(client.decodeEpc("E28")).resolves.toMatchObject({
      status: "invalid",
      code: "invalid_epc",
    });
    client.dispose();
  });

  it("previews the NFC NDEF URI record of a GS1 Digital Link", async () => {
    const client = createFakeWasmClient();
    await expect(
      client.previewNdefUri("https://id.gs1.org/01/09506000134352?91=ABCD"),
    ).resolves.toEqual({
      status: "ok",
      uri: "https://id.gs1.org/01/09506000134352?91=ABCD",
      ndef_hex:
        "D10125550469642E6773312E6F72672F30312F30393530363030303133343335323F39313D41424344",
      identifier_code: 4,
      short_record: true,
      byte_length: 41,
      signed: true,
    });
    await expect(client.previewNdefUri("https://example.com/no-gtin")).resolves.toMatchObject({
      status: "invalid",
      code: "invalid_digital_link",
    });
    client.dispose();
  });

  it("diffs layer fields, additions and reorders like zetik-ir structural_diff", async () => {
    const client = createFakeWasmClient();
    const before = {
      ir_version: "1.1",
      id: "0195f2c0-7a1b-7000-8000-000000000135",
      canvas: {
        width_um: 50_000,
        height_um: 30_000,
        corner_radius_um: 0,
        gap_um: 3_000,
        media_type: "direct_thermal",
        orientation: 0,
      },
      layers: [
        { type: "shape_box", layer_id: "a", x_um: 1_000, y_um: 1_000, width_um: 10_000, height_um: 5_000, stroke_um: 400 },
        { type: "shape_box", layer_id: "b", x_um: 1_000, y_um: 9_000, width_um: 10_000, height_um: 5_000, stroke_um: 400 },
      ],
    };
    const after = {
      ...before,
      layers: [
        { ...before.layers[1], x_um: 1_100 },
        before.layers[0],
        { type: "line", layer_id: "c", x1_um: 0, y1_um: 0, x2_um: 5_000, y2_um: 0, stroke_um: 300 },
      ],
    };

    await expect(client.structuralDiff(JSON.stringify(before), JSON.stringify(before))).resolves.toEqual([]);
    await expect(client.structuralDiff(JSON.stringify(before), JSON.stringify(after))).resolves.toEqual([
      { section: "layers", path: "layers.a.index", kind: "reordered", before: "0", after: "1" },
      { section: "layers", path: "layers.b.index", kind: "reordered", before: "1", after: "0" },
      { section: "layers", path: "layers.b.x_um", kind: "modified", before: "1000", after: "1100" },
      {
        section: "layers",
        path: "layers.c",
        kind: "added",
        after: JSON.stringify(after.layers[2]),
      },
    ]);
    client.dispose();
  });
});
