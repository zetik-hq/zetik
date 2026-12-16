/**
 * Zero-dependency pure-TypeScript RGBA8888-to-PNG encoder for embedding Wasm thermal
 * bitmaps into client-side PDFs without relying on HTMLCanvasElement.toDataURL.
 */

const PNG_SIGNATURE = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) {
    const byte = bytes[i] ?? 0;
    crc = (CRC_TABLE[(crc ^ byte) & 0xff] ?? 0) ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function writeUint32BE(target: Uint8Array, offset: number, value: number): void {
  target[offset] = (value >>> 24) & 0xff;
  target[offset + 1] = (value >>> 16) & 0xff;
  target[offset + 2] = (value >>> 8) & 0xff;
  target[offset + 3] = value & 0xff;
}

function makeChunk(type: string, data: Uint8Array): Uint8Array {
  const chunk = new Uint8Array(12 + data.byteLength);
  writeUint32BE(chunk, 0, data.byteLength);
  chunk[4] = type.charCodeAt(0);
  chunk[5] = type.charCodeAt(1);
  chunk[6] = type.charCodeAt(2);
  chunk[7] = type.charCodeAt(3);
  chunk.set(data, 8);
  const crc = crc32(chunk.subarray(4, 8 + data.byteLength));
  writeUint32BE(chunk, 8 + data.byteLength, crc);
  return chunk;
}

async function zlibDeflate(raw: Uint8Array): Promise<Uint8Array> {
  const stream = new CompressionStream("deflate");
  const writer = stream.writable.getWriter();
  const payload = new Uint8Array(raw);
  const writePromise = writer.write(payload).then(() => writer.close());

  const reader = stream.readable.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) {
      break;
    }
    if (value) {
      chunks.push(value);
      total += value.byteLength;
    }
  }
  await writePromise;

  const merged = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    merged.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return merged;
}

/**
 * Nearest-neighbor downscale to keep embedded PDF bitmaps crisp and compact.
 */
function downsampleRgba(
  rgba: Uint8ClampedArray,
  width: number,
  height: number,
  maxWidth: number,
): { rgba: Uint8ClampedArray; width: number; height: number } {
  if (width <= maxWidth) {
    return { rgba, width, height };
  }
  const scale = maxWidth / width;
  const outWidth = Math.max(1, Math.round(width * scale));
  const outHeight = Math.max(1, Math.round(height * scale));
  const out = new Uint8ClampedArray(outWidth * outHeight * 4);

  for (let y = 0; y < outHeight; y++) {
    const srcY = Math.min(height - 1, Math.floor(y / scale));
    for (let x = 0; x < outWidth; x++) {
      const srcX = Math.min(width - 1, Math.floor(x / scale));
      const srcIdx = (srcY * width + srcX) * 4;
      const dstIdx = (y * outWidth + x) * 4;
      out[dstIdx] = rgba[srcIdx] ?? 255;
      out[dstIdx + 1] = rgba[srcIdx + 1] ?? 255;
      out[dstIdx + 2] = rgba[srcIdx + 2] ?? 255;
      out[dstIdx + 3] = rgba[srcIdx + 3] ?? 255;
    }
  }
  return { rgba: out, width: outWidth, height: outHeight };
}

/** Encodes an RGBA8888 thermal preview buffer into a valid PNG byte stream. */
export async function encodeRgbaToPng(
  rgba: Uint8ClampedArray,
  width: number,
  height: number,
  maxWidth = 420,
): Promise<Uint8Array> {
  const scaled = downsampleRgba(rgba, width, height, maxWidth);
  const ihdr = new Uint8Array(13);
  writeUint32BE(ihdr, 0, scaled.width);
  writeUint32BE(ihdr, 4, scaled.height);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // color type: RGBA
  ihdr[10] = 0; // compression: deflate
  ihdr[11] = 0; // filter: adaptive
  ihdr[12] = 0; // interlace: none

  const stride = scaled.width * 4;
  const scanlines = new Uint8Array(scaled.height * (stride + 1));
  for (let y = 0; y < scaled.height; y++) {
    const rowStart = y * (stride + 1);
    scanlines[rowStart] = 0; // filter type 0 (None)
    scanlines.set(scaled.rgba.subarray(y * stride, (y + 1) * stride), rowStart + 1);
  }

  const compressed = await zlibDeflate(scanlines);
  const ihdrChunk = makeChunk("IHDR", ihdr);
  const idatChunk = makeChunk("IDAT", compressed);
  const iendChunk = makeChunk("IEND", new Uint8Array(0));

  const out = new Uint8Array(
    PNG_SIGNATURE.byteLength +
      ihdrChunk.byteLength +
      idatChunk.byteLength +
      iendChunk.byteLength,
  );
  let offset = 0;
  out.set(PNG_SIGNATURE, offset);
  offset += PNG_SIGNATURE.byteLength;
  out.set(ihdrChunk, offset);
  offset += ihdrChunk.byteLength;
  out.set(idatChunk, offset);
  offset += idatChunk.byteLength;
  out.set(iendChunk, offset);
  return out;
}
