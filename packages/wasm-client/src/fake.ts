import { WasmCancelledError } from "./errors.js";
import { MAX_LEGACY_STREAM_BYTES } from "./types.js";
import type {
  AnyLabelLayer,
  AuditLabelOptions,
  AuditStringOptions,
  BarcodeAuditReport,
  CompileOptions,
  DemoApprovalPayload,
  DemoApprovalRequest,
  DemoApprovalSeal,
  DemoApprovalVerification,
  DemoApprovalVerifyRequest,
  EpcOutcome,
  Gs1AuditReport,
  Gs1ElementReport,
  IrDiagnostic,
  IsoOpticalGrade,
  LabelAuditReport,
  LabelDocument,
  LegacyLanguage,
  MigrateStreamOptions,
  MigrationFrameResult,
  MigrationImportedVariable,
  MigrationSkippedCommand,
  NdefOutcome,
  OverlayBox,
  PreviewFrameResult,
  PreviewOptions,
  RfidSpec,
  StructuralDiffEntry,
  StructuralDiffSection,
  SupportedDpi,
  WasmClient,
} from "./types.js";

const FAKE_DEMO_SUITE = "Ed25519+ML-DSA-65";
const FAKE_DEMO_DOMAIN = "zetik.v1.sig.template-approval";
const FAKE_PK_BYTES = 1 + 32 + 1952;
const FAKE_ED_SIG_BYTES = 64;
const FAKE_PQ_SIG_BYTES = 3309;
const FAKE_COMPOSITE_SIG_BYTES = 1 + FAKE_ED_SIG_BYTES + FAKE_PQ_SIG_BYTES;

const DOT_PITCH_NM: Record<SupportedDpi, number> = {
  203: 125_000,
  300: 84_667,
  600: 42_333,
};

export interface FakeWasmClientOptions {
  /** Optional override for deterministic audit reports. */
  overrideAuditLabel?: (
    doc: LabelDocument,
    options: AuditLabelOptions,
  ) => LabelAuditReport;
}

function umToDots(um: number, dpi: SupportedDpi): number {
  const pitchNm = DOT_PITCH_NM[dpi];
  return Math.max(1, Math.round((um * 1_000) / pitchNm));
}

function parseLabelDoc(docJson: string): LabelDocument {
  const parsed = JSON.parse(docJson) as Partial<LabelDocument>;
  if (!parsed || typeof parsed !== "object" || !parsed.canvas) {
    throw new Error("Invalid LabelDocument JSON: missing canvas");
  }
  return parsed as LabelDocument;
}

function parseDataJson(dataJson: string): Record<string, unknown> {
  const trimmed = dataJson.trim();
  if (trimmed === "") {
    return {};
  }
  const parsed: unknown = JSON.parse(trimmed);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw new Error("Invalid data_json: expected JSON object");
  }
  return parsed as Record<string, unknown>;
}

function parseHriElements(rawInput: string): Gs1ElementReport[] {
  const elements: Gs1ElementReport[] = [];
  const regex = /\((\d{2,4})\)([^(]+)/g;
  let match = regex.exec(rawInput);
  while (match !== null) {
    const ai = match[1];
    const value = match[2];
    if (ai !== undefined && value !== undefined) {
      elements.push({ ai, value: value.trim() });
    }
    match = regex.exec(rawInput);
  }
  return elements;
}

function parseDigitalLinkElements(uri: string): Gs1ElementReport[] {
  try {
    const url = new URL(uri);
    const segments = url.pathname.split("/").filter((s) => s.length > 0);
    const elements: Gs1ElementReport[] = [];
    for (let i = 0; i + 1 < segments.length; i += 2) {
      const ai = segments[i];
      const val = segments[i + 1];
      if (ai && val && /^\d{2,4}$/.test(ai)) {
        elements.push({ ai, value: decodeURIComponent(val) });
      }
    }
    url.searchParams.forEach((value, key) => {
      if (/^\d{2,4}$/.test(key) && value.length > 0) {
        elements.push({ ai: key, value });
      }
    });
    return elements;
  } catch {
    return [];
  }
}

function parseRawElementString(raw: string): Gs1ElementReport[] {
  const elements: Gs1ElementReport[] = [];
  let cursor = 0;
  const fixedLengths: Record<string, number> = {
    "00": 18,
    "01": 14,
    "02": 14,
    "11": 6,
    "13": 6,
    "15": 6,
    "17": 6,
  };
  while (cursor < raw.length) {
    if (raw[cursor] === "\x1d") {
      cursor += 1;
      continue;
    }
    const ai2 = raw.slice(cursor, cursor + 2);
    const fixedLen = fixedLengths[ai2];
    if (fixedLen !== undefined) {
      const val = raw.slice(cursor + 2, cursor + 2 + fixedLen);
      if (val.length === fixedLen) {
        elements.push({ ai: ai2, value: val });
        cursor += 2 + fixedLen;
        continue;
      }
      break;
    }
    const variableAi = ["10", "21", "22", "91", "400"].find((ai) => raw.startsWith(ai, cursor));
    if (variableAi !== undefined) {
      const nextGs = raw.indexOf("\x1d", cursor + variableAi.length);
      const end = nextGs >= 0 ? nextGs : raw.length;
      const val = raw.slice(cursor + variableAi.length, end);
      if (val.length > 0) {
        elements.push({ ai: variableAi, value: val });
      }
      cursor = end + 1;
      continue;
    }
    break;
  }
  return elements;
}

/** Expected GS1 Modulo-10 check digit for `digits`, whose last character is the digit under test. */
function gs1CheckDigit(digits: string): number {
  let sum = 0;
  let weight = 3;
  for (let i = digits.length - 2; i >= 0; i--) {
    sum += Number(digits[i]) * weight;
    weight = weight === 3 ? 1 : 3;
  }
  return (10 - (sum % 10)) % 10;
}

function isValidGs1Mod10(digits: string): boolean {
  return /^\d{2,}$/.test(digits) && digits.endsWith(String(gs1CheckDigit(digits)));
}

function hasValidCheckDigit({ ai, value }: Gs1ElementReport): boolean {
  return !["00", "01", "02"].includes(ai) || value.endsWith(String(gs1CheckDigit(value)));
}

function unparsedGs1Error(
  rawInput: string,
  isDigitalLink: boolean,
): Gs1AuditReport["syntax_errors"][number] {
  if (rawInput === "") {
    return { kind: "EmptyInput", ai: null, offset: 0, message: "GS1 element string must not be empty" };
  }
  if (isDigitalLink) {
    return {
      kind: "DigitalLinkSyntax",
      ai: null,
      offset: null,
      message: "GS1 Digital Link path must consist of `/<ai>/<value>` pairs",
    };
  }
  const ai = rawInput.slice(0, 8);
  return {
    kind: "UnknownAi",
    ai,
    offset: 0,
    message: `unknown GS1 Application Identifier \`${ai}\` at byte offset 0`,
  };
}

/** Same rules, order and wording as `evaluate_profile` in crates/zetik-gs1/src/auditor.rs. */
function gs1ProfileViolations(
  profile: NonNullable<AuditStringOptions["regulatory_profile"]>,
  rawInput: string,
  format: Gs1AuditReport["format"],
  parsed: Gs1ElementReport[],
): string[] {
  const violations: string[] = [];
  const isDigitalLink = format === "DigitalLink";
  // A Digital Link carries its identifying keys in the path; query attributes do not count.
  const keys = isDigitalLink ? parseDigitalLinkElements(rawInput.split("?")[0] ?? "") : parsed;
  const hasValid = (elements: Gs1ElementReport[], ai: string): boolean =>
    elements.some((e) => e.ai === ai && hasValidCheckDigit(e));

  if (!isDigitalLink) {
    const name = profile === "sunrise_2027" ? "Sunrise 2027" : "EU Battery Passport 2027";
    const got = format === "Hri" ? "parenthesized HRI" : "raw element string";
    violations.push(`${name} requires an uncompressed HTTPS GS1 Digital Link URI (got ${got})`);
    if (!hasValid(keys, "01")) {
      violations.push("valid AI `01` (GTIN) is required");
    }
  } else {
    if (!rawInput.startsWith("https://")) {
      violations.push("HTTPS transport is required (got `http`)");
    }
    const primaryKey = keys[0]?.ai ?? "none";
    if (primaryKey !== "01") {
      violations.push(`primary key AI \`01\` (GTIN) is required (got \`${primaryKey}\`)`);
    } else if (!hasValid(keys, "01")) {
      violations.push("primary key AI `01` (GTIN) must be valid");
    }
  }

  if (profile !== "sunrise_2027") {
    if (!hasValid(keys, "21")) {
      violations.push("valid unit serial number AI `21` is required");
    }
    if (profile === "eu_battery_passport_2027_auth_tag" && !hasValid(parsed, "91")) {
      violations.push("valid anti-counterfeit tag AI `91` is required");
    }
  }
  return violations;
}

const MAX_SGTIN96_SERIAL = 2n ** 38n - 1n;
const COMPANY_PREFIX_BITS = [40, 37, 34, 30, 27, 24, 20] as const;
const SGTIN_ITEM_BITS = [4, 7, 10, 14, 17, 20, 24] as const;
const SSCC_SERIAL_BITS = [18, 21, 24, 28, 31, 34, 38] as const;

function invalidEpc(code: string, message: string): EpcOutcome {
  return { status: "invalid", code, message };
}

function rawEpcOutcome(value: string): EpcOutcome {
  const hex = value.trim().toUpperCase();
  if (!/^[0-9A-F]+$/.test(hex) || hex.length % 4 !== 0 || hex.length > 124) {
    return invalidEpc("invalid_epc", `"${value}" is not 1 to 31 whole 16-bit words of hex`);
  }
  return {
    status: "ok",
    scheme: "raw_hex",
    epc_hex: hex,
    pure_identity_uri: null,
    tag_uri: `urn:epc:raw:${hex.length * 4}.x${hex}`,
  };
}

/** Packs EPC-96 fields (most significant first) into 24 uppercase hex digits. */
function packEpc96(fields: ReadonlyArray<readonly [bigint, number]>): string {
  let word = 0n;
  for (const [value, bits] of fields) {
    word = (word << BigInt(bits)) | value;
  }
  return word.toString(16).toUpperCase().padStart(24, "0");
}

function ssccEpcOutcome(rfid: RfidSpec, sscc: string): EpcOutcome {
  const prefix = rfid.gs1_company_prefix ?? "";
  if (prefix === "") {
    return invalidEpc("missing_company_prefix", "rfid.gs1_company_prefix is required for sscc_96");
  }
  const partition = 12 - prefix.length;
  if (
    partition < 0 ||
    partition > 6 ||
    sscc.length !== 18 ||
    !isValidGs1Mod10(sscc) ||
    !sscc.startsWith(prefix, 1)
  ) {
    return invalidEpc("invalid_epc", `"${sscc}" is not an SSCC under company prefix ${prefix}`);
  }
  const serialRef = `${sscc[0] ?? ""}${sscc.slice(1 + prefix.length, 17)}`;
  const filter = BigInt(rfid.filter_value ?? 0);
  return {
    status: "ok",
    scheme: "sscc_96",
    epc_hex: packEpc96([
      [0x31n, 8],
      [filter, 3],
      [BigInt(partition), 3],
      [BigInt(prefix), COMPANY_PREFIX_BITS[partition] ?? 0],
      [BigInt(serialRef), SSCC_SERIAL_BITS[partition] ?? 0],
      [0n, 24],
    ]),
    pure_identity_uri: `urn:epc:id:sscc:${prefix}.${serialRef}`,
    tag_uri: `urn:epc:tag:sscc-96:${filter}.${prefix}.${serialRef}`,
  };
}

function sgtinEpcOutcome(
  doc: LabelDocument,
  rfid: RfidSpec,
  data: Record<string, unknown>,
  serial: string,
): EpcOutcome {
  const prefix = rfid.gs1_company_prefix ?? "";
  if (prefix === "") {
    return invalidEpc("missing_company_prefix", "rfid.gs1_company_prefix is required for sgtin_96");
  }
  const gtinVars = Object.entries(doc.variables ?? {}).filter(([, spec]) => spec.type === "gs1_gtin14");
  const gtinVar = gtinVars[0];
  if (gtinVar === undefined) {
    return invalidEpc("missing_gtin_variable", "sgtin_96 needs one gs1_gtin14 variable, the document declares none");
  }
  if (gtinVars.length > 1) {
    return invalidEpc("ambiguous_gtin_variable", `sgtin_96 needs one gs1_gtin14 variable, the document declares ${gtinVars.length}`);
  }
  const gtinValue = data[gtinVar[0]];
  if (gtinValue === undefined || gtinValue === null) {
    return invalidEpc("missing_gtin_value", `gs1_gtin14 variable \`${gtinVar[0]}\` has no value`);
  }
  if (!/^\d+$/.test(serial)) {
    return invalidEpc("serial_non_numeric", `invalid SGTIN-96 serial \`${serial}\`: not numeric`);
  }
  if (serial.length > 1 && serial.startsWith("0")) {
    return invalidEpc("serial_leading_zero", `invalid SGTIN-96 serial \`${serial}\`: leading zero`);
  }
  if (BigInt(serial) > MAX_SGTIN96_SERIAL) {
    return invalidEpc("serial_too_large", `invalid SGTIN-96 serial \`${serial}\`: above 2^38-1`);
  }
  const gtin = String(gtinValue);
  const partition = 12 - prefix.length;
  if (
    gtin.length !== 14 ||
    !isValidGs1Mod10(gtin) ||
    partition < 0 ||
    partition > 6 ||
    !gtin.startsWith(prefix, 1)
  ) {
    return invalidEpc("invalid_gtin", `GTIN "${gtin}" does not carry company prefix ${prefix}`);
  }
  const itemRef = `${gtin[0] ?? ""}${gtin.slice(1 + prefix.length, 13)}`;
  const filter = BigInt(rfid.filter_value ?? 0);
  return {
    status: "ok",
    scheme: "sgtin_96",
    epc_hex: packEpc96([
      [0x30n, 8],
      [filter, 3],
      [BigInt(partition), 3],
      [BigInt(prefix), COMPANY_PREFIX_BITS[partition] ?? 0],
      [BigInt(itemRef), SGTIN_ITEM_BITS[partition] ?? 0],
      [BigInt(serial), 38],
    ]),
    pure_identity_uri: `urn:epc:id:sgtin:${prefix}.${itemRef}.${serial}`,
    tag_uri: `urn:epc:tag:sgtin-96:${filter}.${prefix}.${itemRef}.${serial}`,
  };
}

/**
 * Resolves an EPC like the wasm `preview_rfid_epc`, except that `serial_expr`
 * must be a bare variable name: the fake does not evaluate expressions.
 */
function previewEpc(doc: LabelDocument, data: Record<string, unknown>): EpcOutcome {
  const rfid = doc.rfid;
  if (!rfid) {
    return invalidEpc("missing_rfid", "document has no rfid block");
  }
  // The fake evaluates only a bare variable name or a double-quoted string literal.
  const literal = /^"([^"\\]*)"$/.exec(rfid.serial_expr.trim());
  const raw = literal ? literal[1] : data[rfid.serial_expr.trim()];
  if (raw === undefined || raw === null) {
    return invalidEpc("serial_expression", `rfid.serial_expr failed: unknown variable ${rfid.serial_expr}`);
  }
  const value = String(raw);
  switch (rfid.scheme) {
    case "raw_hex":
      return rawEpcOutcome(value);
    case "sgtin_96":
      return sgtinEpcOutcome(doc, rfid, data, value);
    case "sscc_96":
      return ssccEpcOutcome(rfid, value);
  }
}

/** NFC Forum URI identifier codes, longest prefix first. */
const NDEF_URI_PREFIXES: ReadonlyArray<readonly [number, string]> = [
  [0x02, "https://www."],
  [0x01, "http://www."],
  [0x04, "https://"],
  [0x03, "http://"],
];
const NDEF_SHORT_RECORD_MAX_PAYLOAD = 0xff;

function toHexByte(value: number): string {
  return value.toString(16).toUpperCase().padStart(2, "0");
}

/**
 * Builds the NDEF URI record of a Digital Link. The fake only checks the URI
 * shape (http(s) with a 14-digit AI 01); it does not verify GS1 check digits.
 */
function previewNdef(digitalLink: string): NdefOutcome {
  const trimmed = digitalLink.trim();
  const match = /^(https?:\/\/[^/?#]+)(\/.*)$/i.exec(trimmed);
  if (!match?.[1] || !match[2] || !/\/01\/\d{14}(?:[/?]|$)/.test(match[2])) {
    return {
      status: "invalid",
      code: "invalid_digital_link",
      message: `"${digitalLink}" is not a GS1 Digital Link URI`,
    };
  }
  const uri = `${match[1].toLowerCase()}${match[2]}`;
  const prefix = NDEF_URI_PREFIXES.find(([, text]) => uri.startsWith(text));
  const identifierCode = prefix?.[0] ?? 0x00;
  const rest = new TextEncoder().encode(uri.slice(prefix?.[1].length ?? 0));
  const payloadLength = rest.length + 1;
  const shortRecord = payloadLength <= NDEF_SHORT_RECORD_MAX_PAYLOAD;
  const header = shortRecord
    ? [0xd1, 0x01, payloadLength]
    : [
        0xc1,
        0x01,
        (payloadLength >>> 24) & 0xff,
        (payloadLength >>> 16) & 0xff,
        (payloadLength >>> 8) & 0xff,
        payloadLength & 0xff,
      ];
  const bytes = [...header, 0x55, identifierCode, ...rest];
  return {
    status: "ok",
    uri,
    ndef_hex: bytes.map(toHexByte).join(""),
    identifier_code: identifierCode,
    short_record: shortRecord,
    byte_length: bytes.length,
    signed: /[?&]91=/.test(uri),
  };
}

function diffValueString(value: unknown): string {
  if (typeof value === "string") {
    return value;
  }
  if (typeof value === "number" || typeof value === "boolean") {
    return String(value);
  }
  return JSON.stringify(value);
}

/** Diffs two flat records field by field, nested values compared as JSON. */
function diffRecordFields(
  entries: StructuralDiffEntry[],
  section: StructuralDiffSection,
  prefix: string,
  before: Record<string, unknown>,
  after: Record<string, unknown>,
): void {
  const keys = [...new Set([...Object.keys(before), ...Object.keys(after)])];
  for (const key of keys) {
    const a = before[key];
    const b = after[key];
    const path = `${prefix}.${key}`;
    if (a === undefined && b !== undefined) {
      entries.push({ section, path, kind: "added", after: diffValueString(b) });
    } else if (a !== undefined && b === undefined) {
      entries.push({ section, path, kind: "removed", before: diffValueString(a) });
    } else if (JSON.stringify(a) !== JSON.stringify(b)) {
      entries.push({
        section,
        path,
        kind: "modified",
        before: diffValueString(a),
        after: diffValueString(b),
      });
    }
  }
}

/**
 * Approximates zetik-ir `structural_diff`: canvas, computed and variables
 * field by field, layers keyed by `layer_id` with relative reorders. Nested
 * layer fields (INCO formatter, GS1 elements, table columns) diff as one JSON
 * value, where the real diff descends into them.
 */
function fakeStructuralDiff(before: LabelDocument, after: LabelDocument): StructuralDiffEntry[] {
  const entries: StructuralDiffEntry[] = [];
  diffRecordFields(
    entries,
    "canvas",
    "canvas",
    before.canvas as unknown as Record<string, unknown>,
    after.canvas as unknown as Record<string, unknown>,
  );
  diffRecordFields(entries, "variables", "variables", before.variables ?? {}, after.variables ?? {});
  diffRecordFields(entries, "computed", "computed", before.computed ?? {}, after.computed ?? {});

  const oldIds = before.layers.map((layer) => layer.layer_id);
  const newIds = after.layers.map((layer) => layer.layer_id);
  const oldCommon = oldIds.filter((id) => newIds.includes(id));
  const newCommon = newIds.filter((id) => oldIds.includes(id));
  const keys = [...new Set([...oldIds, ...newIds])].sort();
  for (const id of keys) {
    const path = `layers.${id}`;
    const oldIndex = oldIds.indexOf(id);
    const newIndex = newIds.indexOf(id);
    const oldLayer = before.layers[oldIndex];
    const newLayer = after.layers[newIndex];
    if (!oldLayer && newLayer) {
      entries.push({ section: "layers", path, kind: "added", after: JSON.stringify(newLayer) });
      continue;
    }
    if (oldLayer && !newLayer) {
      entries.push({ section: "layers", path, kind: "removed", before: JSON.stringify(oldLayer) });
      continue;
    }
    if (!oldLayer || !newLayer) {
      continue;
    }
    if (oldCommon.indexOf(id) !== newCommon.indexOf(id)) {
      entries.push({
        section: "layers",
        path: `${path}.index`,
        kind: "reordered",
        before: String(oldIndex),
        after: String(newIndex),
      });
    }
    if (oldLayer.type !== newLayer.type) {
      entries.push({
        section: "layers",
        path,
        kind: "modified",
        before: JSON.stringify(oldLayer),
        after: JSON.stringify(newLayer),
      });
      continue;
    }
    diffRecordFields(
      entries,
      "layers",
      path,
      oldLayer as unknown as Record<string, unknown>,
      newLayer as unknown as Record<string, unknown>,
    );
  }
  return entries;
}

type FakeCancellableChannel =
  | "renderPreview"
  | "auditLabel"
  | "auditGs1String"
  | "previewRfidEpc"
  | "decodeEpc"
  | "previewNdefUri";

interface FakePendingEntry {
  channel?: FakeCancellableChannel;
  settled: boolean;
  reject: (reason: unknown) => void;
}

/**
 * Deterministic in-process WasmClient test double for Vitest behavioral tests.
 * Mirrors the real Worker's per-channel latest-wins cancellation semantics while
 * never touching real Web Workers, network, or wall-clock state.
 */
export function createFakeWasmClient(options: FakeWasmClientOptions = {}): WasmClient {
  let disposed = false;
  let nextId = 1;
  let demoKeyCounter = 0;
  const pending = new Map<number, FakePendingEntry>();
  const latestByChannel = new Map<FakeCancellableChannel, number>();

  function runChannel<T>(
    compute: () => T,
    channel?: FakeCancellableChannel,
  ): Promise<T> {
    if (disposed) {
      return Promise.reject(new WasmCancelledError("FakeWasmClient has been disposed"));
    }

    const id = nextId++;

    if (channel) {
      const previousId = latestByChannel.get(channel);
      if (previousId !== undefined) {
        const previousEntry = pending.get(previousId);
        if (previousEntry && !previousEntry.settled) {
          previousEntry.settled = true;
          pending.delete(previousId);
          previousEntry.reject(
            new WasmCancelledError(`Superseded by newer ${channel} request`),
          );
        }
      }
      latestByChannel.set(channel, id);
    }

    return new Promise<T>((resolve, reject) => {
      const entry: FakePendingEntry = {
        ...(channel ? { channel } : {}),
        settled: false,
        reject,
      };
      pending.set(id, entry);

      queueMicrotask(() => {
        if (entry.settled) {
          return;
        }
        entry.settled = true;
        pending.delete(id);
        if (channel && latestByChannel.get(channel) === id) {
          latestByChannel.delete(channel);
        }
        if (disposed) {
          reject(new WasmCancelledError("FakeWasmClient has been disposed"));
          return;
        }
        try {
          resolve(compute());
        } catch (err) {
          reject(err);
        }
      });
    });
  }

  return {
    renderPreview(
      docJson: string,
      dataJson = "{}",
      previewOptions: PreviewOptions = {},
    ): Promise<PreviewFrameResult> {
      return runChannel(() => {
        const doc = parseLabelDoc(docJson);
        parseDataJson(dataJson);
        const dpi: SupportedDpi = previewOptions.dpi ?? 300;
        const widthDots = umToDots(doc.canvas.width_um, dpi);
        const heightDots = umToDots(doc.canvas.height_um, dpi);

        const media = previewOptions.media_rgba ?? [255, 255, 255, 255];
        const ink = previewOptions.ink_rgba ?? [0, 0, 0, 255];
        const rgba = new Uint8ClampedArray(widthDots * heightDots * 4);

        for (let i = 0; i < rgba.length; i += 4) {
          rgba[i] = media[0];
          rgba[i + 1] = media[1];
          rgba[i + 2] = media[2];
          rgba[i + 3] = media[3];
        }

        // Draw a deterministic 1-dot thermal border so canvas snapshots have visible ink.
        for (let x = 0; x < widthDots; x++) {
          const top = x * 4;
          const bottom = ((heightDots - 1) * widthDots + x) * 4;
          rgba[top] = ink[0];
          rgba[top + 1] = ink[1];
          rgba[top + 2] = ink[2];
          rgba[top + 3] = ink[3];
          rgba[bottom] = ink[0];
          rgba[bottom + 1] = ink[1];
          rgba[bottom + 2] = ink[2];
          rgba[bottom + 3] = ink[3];
        }

        const layers: AnyLabelLayer[] = doc.layers;
        const overlays: OverlayBox[] = layers.map((layer) => {
          if (layer.type === "polygon") {
            const xs = layer.points.map((p) => p.x_um);
            const ys = layer.points.map((p) => p.y_um);
            const minX = Math.min(...xs);
            const minY = Math.min(...ys);
            return {
              layer_id: layer.layer_id,
              kind: "polygon",
              bounds: {
                x: umToDots(minX, dpi),
                y: umToDots(minY, dpi),
                width: umToDots(Math.max(...xs) - minX, dpi),
                height: umToDots(Math.max(...ys) - minY, dpi),
              },
            };
          }
          if (layer.type === "line") {
            const x = umToDots(Math.min(layer.x1_um, layer.x2_um), dpi);
            const y = umToDots(Math.min(layer.y1_um, layer.y2_um), dpi);
            const w = Math.max(1, umToDots(Math.abs(layer.x2_um - layer.x1_um), dpi));
            const h = Math.max(1, umToDots(Math.abs(layer.y2_um - layer.y1_um), dpi));
            return {
              layer_id: layer.layer_id,
              kind: "line",
              bounds: { x, y, width: w, height: h },
            };
          }
          return {
            layer_id: layer.layer_id,
            kind:
              layer.type === "barcode_1d" || layer.type === "barcode_2d"
                ? "quiet_zone"
                : layer.type === "rich_text"
                  ? "text_box"
                  : "layer_bounds",
            bounds: {
              x: umToDots(layer.x_um, dpi),
              y: umToDots(layer.y_um, dpi),
              width: umToDots(layer.width_um, dpi),
              height: umToDots(layer.height_um, dpi),
            },
          };
        });

        return {
          widthDots,
          heightDots,
          pageCount: 1,
          rgba,
          overlays,
        };
      }, "renderPreview");
    },

    auditLabel(
      docJson: string,
      dataJson = "{}",
      auditOptions: AuditLabelOptions = {},
    ): Promise<LabelAuditReport> {
      return runChannel(() => {
        const doc = parseLabelDoc(docJson);
        parseDataJson(dataJson);
        if (options.overrideAuditLabel) {
          return options.overrideAuditLabel(doc, auditOptions);
        }

        const dpi: SupportedDpi = auditOptions.dpi ?? 300;
        const profile = auditOptions.validation_profile ?? "standard";
        const minIncoUm = profile === "small_package_inco_900um" ? 900 : 1_200;
        const diagnostics: IrDiagnostic[] = [];
        const barcodes: BarcodeAuditReport[] = [];

        for (const layer of doc.layers) {
          if (layer.type === "rich_text" && layer.inco_formatter) {
            if (layer.font_size_um < minIncoUm) {
              diagnostics.push({
                severity: "error",
                code: "inco_font_size_below_legal_floor",
                layer_id: layer.layer_id,
                path: `layers.${layer.layer_id}.font_size_um`,
                message: `EU INCO 1169/2011 requires >= ${minIncoUm} um, got ${layer.font_size_um} um`,
              });
            }
          }
          if (layer.type === "barcode_1d" || layer.type === "barcode_2d") {
            const pitchNm = DOT_PITCH_NM[dpi];
            const moduleDots = Math.max(1, Math.floor((layer.target_module_um * 1_000) / pitchNm));
            barcodes.push({
              layer_id: layer.layer_id,
              symbology: layer.symbology,
              module_dots: moduleDots,
              actual_module_nm: moduleDots * pitchNm,
              target_module_um: layer.target_module_um,
              jitter_nm: Math.abs(layer.target_module_um * 1_000 - moduleDots * pitchNm),
              promoted_to_ceil: false,
              quiet_zone_valid: layer.quiet_zone_modules >= 1,
              iso_grade: "A",
            });
          }
        }

        const hasError = diagnostics.some((d) => d.severity === "error");
        const isoGrade: IsoOpticalGrade = hasError ? "F" : "A";

        return {
          dpi,
          dot_pitch_nm: DOT_PITCH_NM[dpi],
          page_count: 1,
          is_valid: !hasError,
          iso_grade: isoGrade,
          ir_validation: {
            profile,
            diagnostics,
          },
          render_diagnostics: [],
          barcodes,
        };
      }, "auditLabel");
    },

    auditGs1String(
      rawInput: string,
      auditOptions: AuditStringOptions = {},
    ): Promise<Gs1AuditReport> {
      return runChannel(() => {
        const isDigitalLink =
          auditOptions.format === "digital_link" || /^https?:\/\//.test(rawInput);
        const isHri =
          auditOptions.format === "hri" || (!isDigitalLink && /^\(\d{2,4}\)/.test(rawInput));
        const format = isDigitalLink ? "DigitalLink" : isHri ? "Hri" : "RawElementString";

        const parsed = isDigitalLink
          ? parseDigitalLinkElements(rawInput)
          : isHri
            ? parseHriElements(rawInput)
            : parseRawElementString(rawInput);

        const syntaxErrors: Gs1AuditReport["syntax_errors"] = parsed
          .filter((e) => !hasValidCheckDigit(e))
          .map(({ ai, value }) => ({
            kind: "InvalidCheckDigit",
            ai,
            offset: null,
            message: `invalid Modulo-10 check digit for AI \`${ai}\`: expected ${gs1CheckDigit(value)}, got ${value.slice(-1)}`,
          }));
        if (parsed.length === 0) {
          syntaxErrors.push(unparsedGs1Error(rawInput, isDigitalLink));
        }

        const profile = auditOptions.regulatory_profile;
        const violations = profile ? gs1ProfileViolations(profile, rawInput, format, parsed) : [];

        return {
          format,
          symbology: null,
          elements: parsed.filter(hasValidCheckDigit),
          syntax_errors: syntaxErrors,
          relation_diagnostics: [],
          warnings: [],
          profile_result: profile
            ? { profile, compliant: violations.length === 0, violations }
            : null,
          auth_tag_status: null,
          optimized: null,
          digital_link: isDigitalLink && syntaxErrors.length === 0 ? rawInput : null,
        };
      }, "auditGs1String");
    },

    compile(
      docJson: string,
      dataJson: string,
      compileOptions: CompileOptions,
    ): Promise<Uint8Array> {
      return runChannel(() => {
        parseLabelDoc(docJson);
        parseDataJson(dataJson);
        const encoder = new TextEncoder();
        switch (compileOptions.target) {
          case "zpl2":
            return encoder.encode("^XA^FO40,40^FDZETIK^FS^XZ\n");
          case "tspl2":
            return encoder.encode("SIZE 100 mm,60 mm\r\nCLS\r\nPRINT 1\r\n");
          case "sbpl":
            return encoder.encode("\x1bA\x1bZ");
          case "dpl":
            return encoder.encode("\x02L\r\nE\r\n");
          case "pdf_a2b":
            return encoder.encode("%PDF-1.7\n%%EOF\n");
        }
      });
    },

    previewRfidEpc(docJson: string, dataJson = "{}"): Promise<EpcOutcome> {
      return runChannel(
        () => previewEpc(parseLabelDoc(docJson), parseDataJson(dataJson)),
        "previewRfidEpc",
      );
    },

    decodeEpc(hex: string): Promise<EpcOutcome> {
      // The fake decodes every valid hex string as a raw EPC; GS1 headers are not parsed.
      return runChannel(() => rawEpcOutcome(hex), "decodeEpc");
    },

    previewNdefUri(digitalLink: string): Promise<NdefOutcome> {
      return runChannel(() => previewNdef(digitalLink), "previewNdefUri");
    },

    structuralDiff(oldDocJson: string, newDocJson: string): Promise<StructuralDiffEntry[]> {
      return runChannel(() =>
        fakeStructuralDiff(parseLabelDoc(oldDocJson), parseLabelDoc(newDocJson)),
      );
    },

    migrateLegacyStream(
      streamBytes: Uint8Array,
      migrateOptions: MigrateStreamOptions = {},
    ): Promise<MigrationFrameResult> {
      return runChannel(() => fakeMigrateLegacyStream(streamBytes, migrateOptions));
    },

    signDemoApproval(request: DemoApprovalRequest): Promise<DemoApprovalSeal> {
      return runChannel(() => fakeSignDemoApproval(request, () => ++demoKeyCounter));
    },

    verifyDemoApproval(request: DemoApprovalVerifyRequest): Promise<DemoApprovalVerification> {
      return runChannel(() => fakeVerifyDemoApproval(request));
    },

    dispose(): void {
      disposed = true;
      for (const entry of pending.values()) {
        if (!entry.settled) {
          entry.settled = true;
          entry.reject(new WasmCancelledError("FakeWasmClient has been disposed"));
        }
      }
      pending.clear();
      latestByChannel.clear();
    },
  };
}

function fakeMigrateLegacyStream(
  streamBytes: Uint8Array,
  options: MigrateStreamOptions,
): MigrationFrameResult {
  if (streamBytes.byteLength > MAX_LEGACY_STREAM_BYTES) {
    throw new Error(
      `input exceeds maximum allowed size of ${MAX_LEGACY_STREAM_BYTES} bytes (got ${streamBytes.byteLength} bytes)`,
    );
  }

  const text = new TextDecoder().decode(streamBytes);
  const detectedLanguage: LegacyLanguage =
    options.language ?? detectFakeLegacyLanguage(text);
  const dpi = options.dpi ?? 203;
  const widthDots = 400;
  const heightDots = 240;

  const skippedCommands: MigrationSkippedCommand[] = [];
  if (/\^XX/i.test(text)) {
    skippedCommands.push({
      name: "^XX",
      offset: text.toUpperCase().indexOf("^XX"),
      line: 1,
      reason: "unsupported",
    });
  }

  const variables: MigrationImportedVariable[] = [];
  const fnMatch = /\^FN(\d+)/i.exec(text);
  if (fnMatch?.[1]) {
    variables.push({
      name: `fn_${fnMatch[1]}`,
      kind: "string",
      command: "^FN",
      field_number: Number(fnMatch[1]),
      sample: null,
      counter: null,
      layer_ids: ["layer_1"],
      offset: fnMatch.index,
      line: 1,
    });
  }

  const incomplete = skippedCommands.length > 0;
  const doc: LabelDocument = {
    ir_version: "1.1",
    id: options.document_id ?? "0195f2c0-7a1b-7000-8000-000000000188",
    canvas: {
      width_um: Math.round((widthDots * 25_400) / dpi),
      height_um: Math.round((heightDots * 25_400) / dpi),
      corner_radius_um: 0,
      gap_um: 3_000,
      media_type: "direct_thermal",
      orientation: 0,
    },
    layers: [
      {
        type: "shape_box",
        layer_id: "layer_1",
        x_um: 2_500,
        y_um: 2_500,
        width_um: 40_000,
        height_um: 20_000,
        stroke_um: 500,
      },
    ],
  };

  const referenceRgba = makeFakeThermalFrame(widthDots, heightDots);
  const reconstructedRgba = new Uint8ClampedArray(referenceRgba);

  return {
    report: {
      detected_language: detectedLanguage,
      dpi,
      width_dots: widthDots,
      height_dots: heightDots,
      incomplete,
      document_json: JSON.stringify(doc),
      variables,
      skipped_commands: skippedCommands,
      raster_fallbacks: [],
      embedded_images: [],
      native_elements: [{ kind: "box", layer_ids: ["layer_1"], offset: 0, line: 1 }],
      verdict: {
        outcome: incomplete ? "incomplete" : "equivalent",
        tolerances: { shape_dots: 1, text_dots: 2 },
        label_size_matches: true,
        stray_dots_outside_elements: 0,
        layers: [
          {
            kind: "box",
            rule: "dots",
            offset: 0,
            line: 1,
            layer_ids: ["layer_1"],
            passed: !incomplete,
            detail: "",
          },
        ],
      },
      matched_layers: incomplete ? 0 : 1,
      total_layers: 1,
      pixel_match_bps: 10_000,
      support_matrix_version: "1.0",
    },
    referenceWidthDots: widthDots,
    referenceHeightDots: heightDots,
    referenceRgba,
    reconstructedWidthDots: widthDots,
    reconstructedHeightDots: heightDots,
    reconstructedRgba,
  };
}

function detectFakeLegacyLanguage(text: string): LegacyLanguage {
  const zplAt = text.toUpperCase().indexOf("^XA");
  const tsplMatch = /^\s*(?:SIZE|CLS|BAR|TEXT|BARCODE|GAP|PRINT)\b/im.exec(text);
  const tsplAt = tsplMatch ? tsplMatch.index : -1;
  if (tsplAt >= 0 && (zplAt < 0 || tsplAt < zplAt)) {
    return "tspl";
  }
  if (zplAt >= 0) {
    return "zpl";
  }
  throw new Error("could not detect legacy printer language (expected ZPL II or TSPL stream)");
}

function makeFakeThermalFrame(width: number, height: number): Uint8ClampedArray {
  const rgba = new Uint8ClampedArray(width * height * 4).fill(255);
  for (let y = 10; y < Math.min(height - 10, 40); y += 1) {
    for (let x = 10; x < Math.min(width - 10, 80); x += 1) {
      const idx = (y * width + x) * 4;
      rgba[idx] = 17;
      rgba[idx + 1] = 17;
      rgba[idx + 2] = 17;
      rgba[idx + 3] = 255;
    }
  }
  return rgba;
}

function isHexOfByteLength(value: string, byteLen: number): boolean {
  const trimmed = value.trim();
  return trimmed.length === byteLen * 2 && /^[0-9a-fA-F]+$/.test(trimmed);
}

function deriveDeterministicFakeBytes(seedMaterial: string, length: number, prefixByte: number): string {
  const out = new Uint8Array(length);
  out[0] = prefixByte;
  let state = 0x811c9dc5;
  for (let i = 0; i < seedMaterial.length; i += 1) {
    state ^= seedMaterial.charCodeAt(i);
    state = Math.imul(state, 0x01000193) >>> 0;
  }
  for (let i = 1; i < length; i += 1) {
    state ^= i & 0xff;
    state = Math.imul(state, 0x01000193) >>> 0;
    state ^= state >>> 13;
    out[i] = state & 0xff;
  }
  return Array.from(out, (b) => b.toString(16).padStart(2, "0")).join("");
}

function fakeSignDemoApproval(
  request: DemoApprovalRequest,
  nextKeyId: () => number,
): DemoApprovalSeal {
  if (!isHexOfByteLength(request.revision_sha512, 64)) {
    throw new Error("invalid revision_sha512: expected 64 bytes (128 hex chars)");
  }
  const reviewerId = request.reviewer_id.trim();
  const regulatoryReason = request.regulatory_reason.trim();
  const signedAtIso = request.signed_at_iso.trim();
  if (!reviewerId || !regulatoryReason || !signedAtIso) {
    throw new Error("reviewer_id, regulatory_reason, and signed_at_iso must not be empty");
  }
  if (request.seed_hex !== undefined && !isHexOfByteLength(request.seed_hex, 64)) {
    throw new Error("invalid seed_hex: expected 64 bytes (128 hex chars)");
  }

  const payload: DemoApprovalPayload = {
    ephemeral_demo: true,
    regulatory_reason: regulatoryReason,
    reviewer_id: reviewerId,
    revision_sha512: request.revision_sha512.trim().toLowerCase(),
    signature_meaning: request.signature_meaning,
    signed_at_iso: signedAtIso,
  };
  const canonicalPayload = JSON.stringify(payload);
  const signedMessageDigest = deriveDeterministicFakeBytes(
    `sha512:${canonicalPayload}`,
    64,
    0x00,
  );
  const keySeed = request.seed_hex?.trim().toLowerCase() ?? `ephemeral-${nextKeyId()}`;
  const publicKeyHex = deriveDeterministicFakeBytes(`pk:${keySeed}`, FAKE_PK_BYTES, 0x01);
  const signatureHex = deriveDeterministicFakeBytes(
    `sig:${publicKeyHex}:${FAKE_DEMO_DOMAIN}:${canonicalPayload}`,
    FAKE_COMPOSITE_SIG_BYTES,
    0x01,
  );
  const verificationStatus = fakeVerifyDemoApproval({
    public_key_hex: publicKeyHex,
    canonical_payload: canonicalPayload,
    signature_hex: signatureHex,
  }).valid;

  return {
    suite: FAKE_DEMO_SUITE,
    domain: FAKE_DEMO_DOMAIN,
    ephemeral_demo: true,
    payload,
    canonical_payload: canonicalPayload,
    signed_message_digest: signedMessageDigest,
    verification_status: verificationStatus,
    public_key_hex: publicKeyHex,
    signature_hex: signatureHex,
    ed25519_sig_bytes: FAKE_ED_SIG_BYTES,
    ml_dsa_65_sig_bytes: FAKE_PQ_SIG_BYTES,
    composite_sig_bytes: FAKE_COMPOSITE_SIG_BYTES,
  };
}

function fakeVerifyDemoApproval(request: DemoApprovalVerifyRequest): DemoApprovalVerification {
  const pk = request.public_key_hex.trim().toLowerCase();
  if (!isHexOfByteLength(pk, FAKE_PK_BYTES) || !pk.startsWith("01")) {
    return {
      valid: false,
      suite: null,
      domain: FAKE_DEMO_DOMAIN,
      ephemeral_demo: false,
      reason: "invalid composite public key",
    };
  }
  const sig = request.signature_hex.trim().toLowerCase();
  if (!isHexOfByteLength(sig, FAKE_COMPOSITE_SIG_BYTES) || !sig.startsWith("01")) {
    return {
      valid: false,
      suite: FAKE_DEMO_SUITE,
      domain: FAKE_DEMO_DOMAIN,
      ephemeral_demo: false,
      reason: "invalid composite signature",
    };
  }

  let parsedPayload: Partial<DemoApprovalPayload> | null = null;
  try {
    parsedPayload = JSON.parse(request.canonical_payload) as Partial<DemoApprovalPayload>;
  } catch {
    parsedPayload = null;
  }
  const ephemeralDemo = parsedPayload?.ephemeral_demo === true;

  const expectedSig = deriveDeterministicFakeBytes(
    `sig:${pk}:${FAKE_DEMO_DOMAIN}:${request.canonical_payload}`,
    FAKE_COMPOSITE_SIG_BYTES,
    0x01,
  );
  if (sig !== expectedSig) {
    return {
      valid: false,
      suite: FAKE_DEMO_SUITE,
      domain: FAKE_DEMO_DOMAIN,
      ephemeral_demo: ephemeralDemo,
      reason: "composite signature verification failed",
    };
  }
  if (!ephemeralDemo) {
    return {
      valid: false,
      suite: FAKE_DEMO_SUITE,
      domain: FAKE_DEMO_DOMAIN,
      ephemeral_demo: false,
      reason: "canonical payload must set ephemeral_demo to true",
    };
  }
  return {
    valid: true,
    suite: FAKE_DEMO_SUITE,
    domain: FAKE_DEMO_DOMAIN,
    ephemeral_demo: true,
  };
}
