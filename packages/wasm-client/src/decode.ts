/**
 * Lazy entry point of the barcode image decoder (`@zetik/wasm-client/decode`).
 *
 * The main entry point must never import this file: the decoder worker and its
 * WebAssembly module are fetched on the first `decode()` call only.
 */
import { WasmCancelledError } from "./errors.js";
import { readImageSize } from "./image-header.js";

/** Longest accepted image file: 10 MiB. */
export const MAX_IMAGE_FILE_BYTES = 10 * 1024 * 1024;

/** Largest accepted raster: 64 megapixels, checked before the browser expands the file. */
export const MAX_IMAGE_PIXELS = 64_000_000;

export type DecodedSymbology =
  | "gs1_128"
  | "code128"
  | "gs1_data_matrix"
  | "data_matrix"
  | "qr_code"
  | "ean13"
  | "ean8"
  | "upc_a"
  | "upc_e"
  | "itf";

/** One barcode read from an image, as the `zetik-decode-wasm` crate serializes it. */
export interface DecodedSymbol {
  symbology: DecodedSymbology;
  /** Decoded text. GS1 separators are kept as `0x1D`, and the leading FNC1 is removed. */
  payload: string;
  /** Position in the decoded raster, which can be smaller than the source image. */
  bounds: { x: number; y: number; width: number; height: number } | null;
}

export type ImageDecodeErrorCode =
  | "unsupported_type"
  | "file_too_large"
  | "too_many_pixels"
  | "unreadable"
  /** The worker script or the WebAssembly module did not load: the image was never read. */
  | "decoder_unavailable"
  | "decoder_failed";

export class ImageDecodeError extends Error {
  constructor(
    readonly code: ImageDecodeErrorCode,
    message: string = code,
  ) {
    super(message);
    this.name = "ImageDecodeError";
  }
}

export type DecodeWorkerResponse =
  | { ok: true; symbols: DecodedSymbol[] }
  | { ok: false; code: ImageDecodeErrorCode; message: string };

/** Subset of `Worker` that the client needs, so that tests can replace it. */
export interface DecodeWorkerLike {
  postMessage(image: Blob): void;
  terminate(): void;
  addEventListener(
    type: "message",
    listener: (event: { data: DecodeWorkerResponse }) => void,
  ): void;
  addEventListener(type: "error", listener: (event: { message?: string }) => void): void;
}

export interface ImageDecodeClient {
  /**
   * Reads every barcode of a PNG, JPEG or WebP image, or `[]` if it has none.
   *
   * A new call drops the running one, which rejects with `WasmCancelledError`.
   * Every other failure is an `ImageDecodeError`.
   */
  decode(image: Blob): Promise<DecodedSymbol[]>;
  /** Drops the running decode, if there is one. */
  cancel(): void;
}

function defaultWorkerFactory(): DecodeWorkerLike {
  return new Worker(new URL("./decode-worker.ts", import.meta.url), {
    type: "module",
  }) as unknown as DecodeWorkerLike;
}

/**
 * Creates a decode client that runs each image in its own worker.
 *
 * Decoding is synchronous and can last seconds, so terminating the worker is the only way
 * to stop it. A worker per image also returns the raster memory, and it never reuses a
 * WebAssembly instance that has trapped.
 */
export function createImageDecodeClient(
  workerFactory: () => DecodeWorkerLike = defaultWorkerFactory,
): ImageDecodeClient {
  let dropCurrent: (() => void) | null = null;

  const cancel = (): void => {
    dropCurrent?.();
    dropCurrent = null;
  };

  const start = async (image: Blob, signal: AbortSignal): Promise<DecodedSymbol[]> => {
    if (image.size > MAX_IMAGE_FILE_BYTES) {
      throw new ImageDecodeError("file_too_large");
    }
    let bytes: Uint8Array;
    try {
      bytes = new Uint8Array(await image.arrayBuffer());
    } catch {
      throw new ImageDecodeError("unreadable");
    }
    signal.throwIfAborted();
    const size = readImageSize(bytes);
    if (size === null) {
      throw new ImageDecodeError("unsupported_type");
    }
    if (size.width * size.height > MAX_IMAGE_PIXELS) {
      throw new ImageDecodeError("too_many_pixels");
    }

    const worker = workerFactory();
    signal.addEventListener("abort", () => worker.terminate());
    try {
      const response = await new Promise<DecodeWorkerResponse>((resolve, reject) => {
        worker.addEventListener("message", (event) => resolve(event.data));
        // The worker answers its own failures, so this event means that its script did not load.
        worker.addEventListener("error", (event) =>
          reject(new ImageDecodeError("decoder_unavailable", event.message)),
        );
        worker.postMessage(image);
      });
      if (!response.ok) {
        throw new ImageDecodeError(response.code, response.message);
      }
      return response.symbols;
    } finally {
      worker.terminate();
    }
  };

  return {
    cancel,
    decode(image) {
      cancel();
      const controller = new AbortController();
      return new Promise((resolve, reject) => {
        dropCurrent = () => {
          const reason = new WasmCancelledError("Image decode dropped");
          controller.abort(reason);
          reject(reason);
        };
        start(image, controller.signal).then(resolve, reject);
      });
    },
  };
}
