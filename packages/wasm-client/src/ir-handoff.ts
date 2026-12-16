import type { LabelDocument } from "./types.js";

/** Prefix for zero-cloud compressed IR URL fragment handoffs (`#ir=<base64url(deflate-raw(json))>`). */
export const IR_HANDOFF_PREFIX = "#ir=";

/** Conservative URL fragment length ceiling before falling back to `.zetik.json` download. */
export const MAX_HANDOFF_FRAGMENT_LENGTH = 32_768;

const BASE64URL_PATTERN = /^[A-Za-z0-9_-]+$/;

export interface IrHandoffEnvelope {
  document: LabelDocument;
  sampleData?: Record<string, unknown>;
  name?: string;
}

export interface EncodeIrHandoffOptions {
  /** Override maximum allowed `#ir=...` fragment length in characters. */
  maxFragmentLength?: number;
}

export interface EncodedIrHandoff {
  /** Full URL fragment including `#ir=` prefix. */
  fragment: string;
  /** Encoded fragment character length. */
  length: number;
  /** True when `length` exceeds `maxFragmentLength` and callers should fall back to `.zetik.json` download. */
  exceedsLimit: boolean;
}

/** Extracts the raw `ir` value from a URL fragment like `#ir=<payload>` or `#a=1&ir=<payload>&b=2`. */
export function extractIrHashParam(hash: string): string | null {
  const trimmed = hash.trim();
  if (!trimmed.startsWith("#")) {
    return null;
  }
  const body = trimmed.slice(1);
  if (body.length === 0) {
    return null;
  }
  for (const segment of body.split("&")) {
    const eqIndex = segment.indexOf("=");
    if (eqIndex <= 0) {
      continue;
    }
    const key = segment.slice(0, eqIndex);
    if (key === "ir") {
      const value = segment.slice(eqIndex + 1);
      return value.length > 0 ? value : null;
    }
  }
  return null;
}

function bytesToBase64Url(bytes: Uint8Array): string {
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function base64UrlToBytes(input: string): Uint8Array {
  if (!BASE64URL_PATTERN.test(input)) {
    throw new Error("Invalid base64url characters in #ir= fragment.");
  }
  const normalized = input.replace(/-/g, "+").replace(/_/g, "/");
  const paddingLength = (4 - (normalized.length % 4)) % 4;
  const padded = normalized + "=".repeat(paddingLength);
  const binary = atob(padded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

async function runTransformStream(
  input: Uint8Array,
  stream: {
    writable: WritableStream<BufferSource>;
    readable: ReadableStream<Uint8Array>;
  },
): Promise<Uint8Array> {
  const writer = stream.writable.getWriter();
  const payload = new Uint8Array(input);
  const writePromise = (async () => {
    await writer.write(payload);
    await writer.close();
  })();

  const reader = stream.readable.getReader();
  const chunks: Uint8Array[] = [];
  let totalLength = 0;

  const readPromise = (async () => {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) {
        break;
      }
      if (value) {
        chunks.push(value);
        totalLength += value.byteLength;
      }
    }
  })();

  await Promise.all([writePromise, readPromise]);

  const merged = new Uint8Array(totalLength);
  let offset = 0;
  for (const chunk of chunks) {
    merged.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return merged;
}

async function deflateRaw(data: Uint8Array): Promise<Uint8Array> {
  if (typeof CompressionStream === "undefined") {
    throw new Error("CompressionStream('deflate-raw') is not available in this runtime.");
  }
  return runTransformStream(data, new CompressionStream("deflate-raw"));
}

async function inflateRaw(data: Uint8Array): Promise<Uint8Array> {
  if (typeof DecompressionStream === "undefined") {
    throw new Error("DecompressionStream('deflate-raw') is not available in this runtime.");
  }
  return runTransformStream(data, new DecompressionStream("deflate-raw"));
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isLabelDocument(value: unknown): value is LabelDocument {
  if (!isPlainRecord(value)) {
    return false;
  }
  const candidate = value as Partial<LabelDocument>;
  return (
    (candidate.ir_version === "1.0" || candidate.ir_version === "1.1") &&
    typeof candidate.id === "string" &&
    typeof candidate.canvas === "object" &&
    candidate.canvas !== null &&
    Array.isArray(candidate.layers)
  );
}

/**
 * Encodes a Zetik IR `LabelDocument`, `{ document, sampleData?, name? }` envelope,
 * or pre-serialized JSON string into a compressed `#ir=<base64url(deflate-raw(json))>`
 * URL fragment for zero-cloud Checker-to-Studio handoff.
 */
export async function encodeIrHandoffFragment(
  payloadOrJson: LabelDocument | IrHandoffEnvelope | string,
  options: EncodeIrHandoffOptions = {},
): Promise<EncodedIrHandoff> {
  const maxFragmentLength = options.maxFragmentLength ?? MAX_HANDOFF_FRAGMENT_LENGTH;
  const json = typeof payloadOrJson === "string" ? payloadOrJson : JSON.stringify(payloadOrJson);
  const rawBytes = new TextEncoder().encode(json);
  const compressed = await deflateRaw(rawBytes);
  const fragment = `${IR_HANDOFF_PREFIX}${bytesToBase64Url(compressed)}`;
  return {
    fragment,
    length: fragment.length,
    exceedsLimit: fragment.length > maxFragmentLength,
  };
}

/**
 * Extracts, base64url-decodes, and `deflate-raw`-inflates the `#ir=` parameter from a URL fragment
 * into its UTF-8 JSON string without making any network requests.
 */
export async function decodeIrHandoffRawJson(fragment: string): Promise<string> {
  const encodedPayload = extractIrHashParam(fragment);
  if (!encodedPayload) {
    throw new Error(`Expected URL fragment containing "${IR_HANDOFF_PREFIX}"`);
  }
  const compressed = base64UrlToBytes(encodedPayload);
  const inflated = await inflateRaw(compressed);
  return new TextDecoder("utf-8", { fatal: true }).decode(inflated);
}

/**
 * Decodes a `#ir=<base64url(deflate-raw(json))>` URL fragment (including multi-parameter hashes)
 * into a validated `IrHandoffEnvelope` preserving optional `sampleData` and `name`.
 */
export async function decodeIrHandoffEnvelope(fragment: string): Promise<IrHandoffEnvelope> {
  const json = await decodeIrHandoffRawJson(fragment);
  const parsed: unknown = JSON.parse(json);

  if (isLabelDocument(parsed)) {
    return { document: parsed };
  }

  if (isPlainRecord(parsed) && "document" in parsed && isLabelDocument(parsed.document)) {
    const sampleData = isPlainRecord(parsed.sampleData) ? parsed.sampleData : undefined;
    const name =
      typeof parsed.name === "string" && parsed.name.trim().length > 0
        ? parsed.name.trim()
        : undefined;
    return {
      document: parsed.document,
      ...(sampleData !== undefined ? { sampleData } : {}),
      ...(name !== undefined ? { name } : {}),
    };
  }

  throw new Error("Decoded #ir= payload is not a valid Zetik IR LabelDocument");
}

/**
 * Decodes a `#ir=<base64url(deflate-raw(json))>` URL fragment back into a validated Zetik IR
 * `LabelDocument`. Shared between Web Portal (#38) and Studio (#41).
 */
export async function decodeIrHandoffFragment(fragment: string): Promise<LabelDocument> {
  const envelope = await decodeIrHandoffEnvelope(fragment);
  return envelope.document;
}

/** Appends an `#ir=...` fragment to a Studio base URL, replacing any existing hash. */
export function buildStudioHandoffUrl(studioBaseUrl: string, fragment: string): string {
  const hashIndex = studioBaseUrl.indexOf("#");
  const cleanBase = hashIndex >= 0 ? studioBaseUrl.slice(0, hashIndex) : studioBaseUrl;
  const normalizedFragment = fragment.startsWith("#") ? fragment : `#${fragment}`;
  return `${cleanBase}${normalizedFragment}`;
}
