import { describe, expect, it } from "vitest";
import {
  ImageDecodeError,
  MAX_IMAGE_FILE_BYTES,
  MAX_IMAGE_PIXELS,
  createImageDecodeClient,
  type DecodedSymbol,
} from "./decode.js";
import { createFakeImageDecodeClient } from "./testing-decode.js";
import { isWasmCancelledError } from "./errors.js";

const SYMBOL: DecodedSymbol = {
  symbology: "gs1_128",
  payload: "010950600013435210LOT42",
  bounds: { x: 10, y: 20, width: 300, height: 80 },
};

/** Header of a PNG: signature, IHDR length and type, then width and height (big endian). */
function pngHeader(width: number, height: number): Uint8Array<ArrayBuffer> {
  const bytes = new Uint8Array(33);
  bytes.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52]);
  const view = new DataView(bytes.buffer);
  view.setUint32(16, width);
  view.setUint32(20, height);
  return bytes;
}

/** JPEG with an APP1 segment before the baseline frame header. */
function jpegHeader(width: number, height: number): Uint8Array<ArrayBuffer> {
  return new Uint8Array([
    0xff, 0xd8, 0xff, 0xe1, 0, 6, 1, 2, 3, 4, 0xff, 0xc0, 0, 11, 8,
    height >> 8, height & 0xff, width >> 8, width & 0xff, 1, 1, 0x11, 0, 0xff, 0xd9,
  ]);
}

/** Extended WebP (`VP8X`): canvas size minus one on 24 bits, little endian. */
function webpHeader(width: number, height: number): Uint8Array<ArrayBuffer> {
  const w = width - 1;
  const h = height - 1;
  return new Uint8Array([
    0x52, 0x49, 0x46, 0x46, 22, 0, 0, 0, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x58, 10, 0, 0,
    0, 0, 0, 0, 0, w & 0xff, (w >> 8) & 0xff, w >> 16, h & 0xff, (h >> 8) & 0xff, h >> 16,
  ]);
}

async function errorCode(run: Promise<unknown>): Promise<string> {
  try {
    await run;
  } catch (error: unknown) {
    return error instanceof ImageDecodeError ? error.code : `unexpected: ${String(error)}`;
  }
  return "resolved";
}

describe("image decode client", () => {
  it.each([
    ["PNG", pngHeader(800, 600)],
    ["JPEG", jpegHeader(800, 600)],
    ["WebP", webpHeader(800, 600)],
  ])("returns the symbols of a %s image", async (_format, bytes) => {
    const client = createFakeImageDecodeClient(() => [SYMBOL]);
    await expect(client.decode(new Blob([bytes]))).resolves.toEqual([SYMBOL]);
  });

  it("refuses other content whatever its declared type, without starting the decoder", async () => {
    let started = 0;
    const client = createImageDecodeClient(() => {
      started += 1;
      throw new Error("the decoder must not start");
    });
    const gif = new Blob(["GIF89a......................."], { type: "image/png" });
    expect(await errorCode(client.decode(gif))).toBe("unsupported_type");
    expect(started).toBe(0);
  });

  it.each([
    ["PNG", pngHeader(800, 600).slice(0, 20)],
    ["JPEG", jpegHeader(800, 600).slice(0, 14)],
    ["WebP", webpHeader(800, 600).slice(0, 26)],
  ])("refuses a %s file that ends inside its header", async (_format, bytes) => {
    const client = createFakeImageDecodeClient(() => [SYMBOL]);
    expect(await errorCode(client.decode(new Blob([bytes])))).toBe("unsupported_type");
  });

  it("accepts a file of exactly the size cap and refuses one byte more", async () => {
    const client = createFakeImageDecodeClient(() => []);
    const header = pngHeader(10, 10);
    const atCap = new Blob([header, new Uint8Array(MAX_IMAGE_FILE_BYTES - header.length)]);
    const overCap = new Blob([atCap, new Uint8Array(1)]);
    await expect(client.decode(atCap)).resolves.toEqual([]);
    expect(await errorCode(client.decode(overCap))).toBe("file_too_large");
  });

  it.each([
    ["PNG", pngHeader],
    ["JPEG", jpegHeader],
    ["WebP", webpHeader],
  ])("bounds the pixel count of a %s image from its header", async (_format, header) => {
    const client = createFakeImageDecodeClient(() => []);
    const side = Math.sqrt(MAX_IMAGE_PIXELS);
    await expect(client.decode(new Blob([header(side, side)]))).resolves.toEqual([]);
    expect(await errorCode(client.decode(new Blob([header(side + 1, side)])))).toBe(
      "too_many_pixels",
    );
  });

  it("drops the running decode when another image arrives", async () => {
    let releaseFirst: (symbols: DecodedSymbol[]) => void = () => undefined;
    const second: DecodedSymbol = { ...SYMBOL, payload: "second" };
    const answers = [
      new Promise<DecodedSymbol[]>((resolve) => {
        releaseFirst = resolve;
      }),
      [second],
    ];
    let markStarted: () => void = () => undefined;
    const firstStarted = new Promise<void>((resolve) => {
      markStarted = resolve;
    });
    const client = createFakeImageDecodeClient(() => {
      markStarted();
      return answers.shift() ?? [];
    });
    const image = new Blob([pngHeader(10, 10)]);

    const stale = client.decode(image).catch((error: unknown) => error);
    await firstStarted;
    const fresh = client.decode(image);

    await expect(fresh).resolves.toEqual([second]);
    releaseFirst([SYMBOL]);
    expect(isWasmCancelledError(await stale)).toBe(true);
  });

  it("rejects the running decode on cancel, then accepts a new image", async () => {
    const client = createFakeImageDecodeClient(() => [SYMBOL]);
    const image = new Blob([pngHeader(10, 10)]);
    const cancelled = client.decode(image).catch((error: unknown) => error);
    client.cancel();
    expect(isWasmCancelledError(await cancelled)).toBe(true);
    await expect(client.decode(image)).resolves.toEqual([SYMBOL]);
  });

  it("reports that the decoder is unavailable when its worker script does not load", async () => {
    let terminated = 0;
    const client = createImageDecodeClient(() => {
      // A browser reports a failed worker script with a plain event that has no message.
      let onError: (event: { message?: string }) => void = () => undefined;
      return {
        postMessage: () => queueMicrotask(() => onError({})),
        terminate: () => {
          terminated += 1;
        },
        addEventListener: (type: string, listener: unknown) => {
          if (type === "error") {
            onError = listener as typeof onError;
          }
        },
      };
    });
    const image = new Blob([pngHeader(10, 10)]);
    expect(await errorCode(client.decode(image))).toBe("decoder_unavailable");
    expect(terminated).toBe(1);
  });

  it("reports the failure code of the decoder and recovers on the next image", async () => {
    const answers: (() => DecodedSymbol[])[] = [
      () => {
        throw new ImageDecodeError("unreadable");
      },
      () => {
        throw new Error("unreachable executed");
      },
      () => [SYMBOL],
    ];
    const client = createFakeImageDecodeClient(() => (answers.shift() ?? (() => []))());
    const image = new Blob([pngHeader(10, 10)]);
    expect(await errorCode(client.decode(image))).toBe("unreadable");
    expect(await errorCode(client.decode(image))).toBe("decoder_failed");
    await expect(client.decode(image)).resolves.toEqual([SYMBOL]);
  });
});
