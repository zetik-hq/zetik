import type { LabelDocument } from "./types.js";

/** Prefix for zero-cloud compressed IR URL fragment handoffs (`#ir=<base64url(deflate-raw(json))>`). */
export const IR_HANDOFF_PREFIX = "#ir=";

/** Conservative URL fragment length ceiling before falling back to `.zetik.json` download. */
export const MAX_HANDOFF_FRAGMENT_LENGTH = 32_768;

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
  const writePromise = writer.write(payload).then(() => writer.close());

  const reader = stream.readable.getReader();
  const chunks: Uint8Array[] = [];
  let totalLength = 0;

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

  await writePromise;

  const merged = new Uint8Array(totalLength);
  let offset = 0;
  for (const chunk of chunks) {
    merged.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return merged;
}

async function deflateRaw(data: Uint8Array): Promise<Uint8Array> {
  return runTransformStream(data, new CompressionStream("deflate-raw"));
}

async function inflateRaw(data: Uint8Array): Promise<Uint8Array> {
  return runTransformStream(data, new DecompressionStream("deflate-raw"));
}

function isLabelDocument(value: unknown): value is LabelDocument {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const candidate = value as Partial<LabelDocument>;
  return (
    candidate.ir_version === "1.0" &&
    typeof candidate.id === "string" &&
    typeof candidate.canvas === "object" &&
    candidate.canvas !== null &&
    Array.isArray(candidate.layers)
  );
}

/**
 * Encodes a Zetik IR `LabelDocument` (or pre-serialized IR JSON string) into a compressed
 * `#ir=<base64url(deflate-raw(json))>` URL fragment for zero-cloud Checker-to-Studio handoff.
 */
export async function encodeIrHandoffFragment(
  documentOrJson: LabelDocument | string,
  options: EncodeIrHandoffOptions = {},
): Promise<EncodedIrHandoff> {
  const maxFragmentLength = options.maxFragmentLength ?? MAX_HANDOFF_FRAGMENT_LENGTH;
  const json = typeof documentOrJson === "string" ? documentOrJson : JSON.stringify(documentOrJson);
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
 * Decodes a `#ir=<base64url(deflate-raw(json))>` URL fragment back into a validated Zetik IR
 * `LabelDocument`. Shared between Web Portal (#38) and Studio (#41).
 */
export async function decodeIrHandoffFragment(fragment: string): Promise<LabelDocument> {
  const trimmed = fragment.trim();
  if (!trimmed.startsWith(IR_HANDOFF_PREFIX)) {
    throw new Error(`Expected URL fragment starting with "${IR_HANDOFF_PREFIX}"`);
  }
  const encodedPayload = trimmed.slice(IR_HANDOFF_PREFIX.length);
  if (encodedPayload.length === 0) {
    throw new Error("Empty #ir= handoff payload");
  }
  const compressed = base64UrlToBytes(encodedPayload);
  const inflated = await inflateRaw(compressed);
  const json = new TextDecoder().decode(inflated);
  const parsed: unknown = JSON.parse(json);

  if (isLabelDocument(parsed)) {
    return parsed;
  }

  // Also accept `{ document: LabelDocument }` envelopes for forward compatibility.
  if (
    typeof parsed === "object" &&
    parsed !== null &&
    "document" in parsed &&
    isLabelDocument((parsed as { document: unknown }).document)
  ) {
    return (parsed as { document: LabelDocument }).document;
  }

  throw new Error("Decoded #ir= payload is not a valid Zetik IR LabelDocument");
}

/** Appends an `#ir=...` fragment to a Studio base URL, replacing any existing hash. */
export function buildStudioHandoffUrl(studioBaseUrl: string, fragment: string): string {
  const hashIndex = studioBaseUrl.indexOf("#");
  const cleanBase = hashIndex >= 0 ? studioBaseUrl.slice(0, hashIndex) : studioBaseUrl;
  const normalizedFragment = fragment.startsWith("#") ? fragment : `#${fragment}`;
  return `${cleanBase}${normalizedFragment}`;
}
