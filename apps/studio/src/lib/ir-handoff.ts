import type { LabelDocument } from "@zetik/wasm-client";
import { parseZetikJsonPayload } from "./zetik-file.js";

const BASE64URL_PATTERN = /^[A-Za-z0-9_-]+$/;

export interface IrHandoffEnvelope {
  document: LabelDocument;
  sampleData?: Record<string, unknown>;
  name?: string;
}

export interface IrHandoffDecodeSuccess {
  ok: true;
  document: LabelDocument;
  sampleData?: Record<string, unknown>;
  name?: string;
}

export interface IrHandoffDecodeFailure {
  ok: false;
  error: string;
}

export type IrHandoffDecodeResult = IrHandoffDecodeSuccess | IrHandoffDecodeFailure;

/** Extracts the raw `ir` value from a URL fragment like `#ir=<payload>` or `#a=1&ir=<payload>`. */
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

function encodeBase64Url(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    const byte = bytes[i];
    if (byte !== undefined) {
      binary += String.fromCharCode(byte);
    }
  }
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function decodeBase64Url(encoded: string): Uint8Array {
  if (!BASE64URL_PATTERN.test(encoded)) {
    throw new Error("Invalid base64url characters in #ir= fragment.");
  }
  const base64 = encoded.replace(/-/g, "+").replace(/_/g, "/");
  const padLength = (4 - (base64.length % 4)) % 4;
  const padded = `${base64}${"=".repeat(padLength)}`;
  const binary = atob(padded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

async function runTransformStream(
  input: Uint8Array,
  stream: TransformStream<BufferSource, Uint8Array>,
): Promise<Uint8Array> {
  const writer = stream.writable.getWriter();
  const reader = stream.readable.getReader();

  const writePromise = (async () => {
    await writer.write(input as BufferSource);
    await writer.close();
  })();

  const chunks: Uint8Array[] = [];
  let totalLength = 0;
  const readPromise = (async () => {
    while (true) {
      const { value, done } = await reader.read();
      if (done) {
        break;
      }
      if (value) {
        const chunk = new Uint8Array(value);
        chunks.push(chunk);
        totalLength += chunk.byteLength;
      }
    }
  })();

  await Promise.all([writePromise, readPromise]);

  const output = new Uint8Array(totalLength);
  let offset = 0;
  for (const chunk of chunks) {
    output.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return output;
}

async function deflateRaw(bytes: Uint8Array): Promise<Uint8Array> {
  if (typeof CompressionStream === "undefined") {
    throw new Error("CompressionStream('deflate-raw') is not available in this runtime.");
  }
  return runTransformStream(
    bytes,
    new CompressionStream("deflate-raw") as unknown as TransformStream<BufferSource, Uint8Array>,
  );
}

async function inflateRaw(bytes: Uint8Array): Promise<Uint8Array> {
  if (typeof DecompressionStream === "undefined") {
    throw new Error("DecompressionStream('deflate-raw') is not available in this runtime.");
  }
  return runTransformStream(
    bytes,
    new DecompressionStream("deflate-raw") as unknown as TransformStream<BufferSource, Uint8Array>,
  );
}

/** Encodes a LabelDocument or handoff envelope into `#ir=<base64url(deflate-raw(json))>`. */
export async function encodeIrHandoffPayload(
  payload: LabelDocument | IrHandoffEnvelope,
): Promise<string> {
  const jsonBytes = new TextEncoder().encode(JSON.stringify(payload));
  const compressed = await deflateRaw(jsonBytes);
  return `#ir=${encodeBase64Url(compressed)}`;
}

/**
 * Decodes and strictly validates a `#ir=<base64url(deflate-raw(json))>` URL fragment.
 * Zero network requests: all decoding happens locally via Web DecompressionStream.
 */
export async function decodeIrHandoffHash(hash: string): Promise<IrHandoffDecodeResult> {
  const encoded = extractIrHashParam(hash);
  if (!encoded) {
    return { ok: false, error: "Missing #ir= payload in URL hash." };
  }

  let compressedBytes: Uint8Array;
  try {
    compressedBytes = decodeBase64Url(encoded);
  } catch (err) {
    return {
      ok: false,
      error: err instanceof Error ? err.message : "Malformed base64url #ir= payload.",
    };
  }

  let jsonText: string;
  try {
    const rawBytes = await inflateRaw(compressedBytes);
    jsonText = new TextDecoder("utf-8", { fatal: true }).decode(rawBytes);
  } catch (err) {
    return {
      ok: false,
      error:
        err instanceof Error
          ? `Failed to decompress #ir= deflate-raw payload: ${err.message}`
          : "Failed to decompress #ir= deflate-raw payload.",
    };
  }

  const parsed = parseZetikJsonPayload(jsonText);
  if (!parsed.ok) {
    return {
      ok: false,
      error: `Invalid Zetik IR payload in #ir=: ${parsed.errors.join(" ")}`,
    };
  }

  return {
    ok: true,
    document: parsed.document,
    ...(parsed.sampleData !== undefined ? { sampleData: parsed.sampleData } : {}),
    ...(parsed.name !== undefined ? { name: parsed.name } : {}),
  };
}
