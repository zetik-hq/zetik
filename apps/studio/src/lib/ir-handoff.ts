import {
  decodeIrHandoffRawJson,
  encodeIrHandoffFragment,
  extractIrHashParam,
  type IrHandoffEnvelope,
  type LabelDocument,
} from "@zetik/wasm-client";
import { parseZetikJsonPayload } from "./zetik-file.js";

export { extractIrHashParam, type IrHandoffEnvelope };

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

/** Encodes a LabelDocument or handoff envelope into `#ir=<base64url(deflate-raw(json))>`. */
export async function encodeIrHandoffPayload(
  payload: LabelDocument | IrHandoffEnvelope,
): Promise<string> {
  const { fragment } = await encodeIrHandoffFragment(payload);
  return fragment;
}

/**
 * Decodes and strictly validates a `#ir=<base64url(deflate-raw(json))>` URL fragment.
 * Zero network requests: delegates deflate-raw + base64url decoding to `@zetik/wasm-client`.
 */
export async function decodeIrHandoffHash(hash: string): Promise<IrHandoffDecodeResult> {
  if (!extractIrHashParam(hash)) {
    return { ok: false, error: "Missing #ir= payload in URL hash." };
  }

  let jsonText: string;
  try {
    jsonText = await decodeIrHandoffRawJson(hash);
  } catch (err) {
    return {
      ok: false,
      error:
        err instanceof Error
          ? `Failed to decode #ir= payload: ${err.message}`
          : "Failed to decode #ir= payload.",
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
