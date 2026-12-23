/// <reference lib="webworker" />
/**
 * Decodes one image, then answers once. The client terminates the worker afterwards.
 *
 * The whole pipeline runs here, so neither the image nor the search blocks the page.
 * Contrast stretch and the 90/180/270 degree retries are done by `zetik-decode-wasm`.
 */
import initDecoder, { decode_rgba_json, max_dimension_px } from "../pkg/decode/zetik_decode_wasm.js";
import type { DecodeWorkerResponse, DecodedSymbol } from "./decode.js";

declare const self: DedicatedWorkerGlobalScope;

/** Draws the image upright (EXIF orientation) on white, scaled down to the decoder limit. */
async function rasterize(image: Blob, maxSide: number): Promise<ImageData> {
  const bitmap = await createImageBitmap(image, { imageOrientation: "from-image" });
  try {
    const scale = Math.min(1, maxSide / Math.max(bitmap.width, bitmap.height));
    const width = Math.max(1, Math.round(bitmap.width * scale));
    const height = Math.max(1, Math.round(bitmap.height * scale));
    const context = new OffscreenCanvas(width, height).getContext("2d", {
      willReadFrequently: true,
    });
    if (!context) {
      throw new Error("No 2D canvas context");
    }
    // Transparent pixels would read as black bars.
    context.fillStyle = "#ffffff";
    context.fillRect(0, 0, width, height);
    context.imageSmoothingQuality = "high";
    context.drawImage(bitmap, 0, 0, width, height);
    return context.getImageData(0, 0, width, height);
  } finally {
    bitmap.close();
  }
}

async function decode(image: Blob): Promise<DecodeWorkerResponse> {
  try {
    await initDecoder();
  } catch (error: unknown) {
    return { ok: false, code: "decoder_unavailable", message: String(error) };
  }
  let raster: ImageData;
  try {
    raster = await rasterize(image, max_dimension_px());
  } catch (error: unknown) {
    return { ok: false, code: "unreadable", message: String(error) };
  }
  try {
    const pixels = new Uint8Array(raster.data.buffer);
    const json = decode_rgba_json(pixels, raster.width, raster.height);
    return { ok: true, symbols: JSON.parse(json) as DecodedSymbol[] };
  } catch (error: unknown) {
    return { ok: false, code: "decoder_failed", message: String(error) };
  }
}

self.addEventListener("message", (event: MessageEvent<Blob>) => {
  void decode(event.data).then((response) => self.postMessage(response));
});
