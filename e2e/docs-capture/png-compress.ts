import zlib from "node:zlib";

const PNG_SIGNATURE = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

/** Maximum accepted PNG width or height in pixels before scanline allocation. */
export const MAX_PNG_DIMENSION = 16_384;
/** Maximum accepted total pixel count (`width * height`) before inflation. */
export const MAX_PNG_PIXELS = 32 * 1024 * 1024;
/** Maximum accepted concatenated compressed `IDAT` byte length. */
export const MAX_PNG_IDAT_BYTES = 64 * 1024 * 1024;

const CRC32_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(data: Buffer): number {
  let crc = 0xffffffff;
  for (let i = 0; i < data.length; i += 1) {
    const byte = data[i] ?? 0;
    const entry = CRC32_TABLE[(crc ^ byte) & 0xff] ?? 0;
    crc = entry ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function makeChunk(type: string, data: Buffer): Buffer {
  const typeBuf = Buffer.from(type, "ascii");
  const lengthBuf = Buffer.alloc(4);
  lengthBuf.writeUInt32BE(data.length, 0);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([lengthBuf, typeBuf, data, crcBuf]);
}

function paethPredictor(a: number, b: number, c: number): number {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);
  if (pa <= pb && pa <= pc) {
    return a;
  }
  if (pb <= pc) {
    return b;
  }
  return c;
}

function unfilterScanlines(
  raw: Buffer,
  width: number,
  height: number,
  bpp: number,
): Uint8Array {
  const stride = width * bpp;
  const expected = height * (stride + 1);
  if (raw.length < expected) {
    throw new Error(`Invalid PNG image data length: got ${raw.length}, expected ${expected}`);
  }
  const out = new Uint8Array(height * stride);
  for (let y = 0; y < height; y += 1) {
    const filter = raw[y * (stride + 1)] ?? 0;
    const srcOffset = y * (stride + 1) + 1;
    const dstOffset = y * stride;
    for (let x = 0; x < stride; x += 1) {
      const byte = raw[srcOffset + x] ?? 0;
      const a = x >= bpp ? (out[dstOffset + x - bpp] ?? 0) : 0;
      const b = y > 0 ? (out[dstOffset - stride + x] ?? 0) : 0;
      const c = y > 0 && x >= bpp ? (out[dstOffset - stride + x - bpp] ?? 0) : 0;
      let val = byte;
      switch (filter) {
        case 0:
          break;
        case 1:
          val = (byte + a) & 0xff;
          break;
        case 2:
          val = (byte + b) & 0xff;
          break;
        case 3:
          val = (byte + ((a + b) >> 1)) & 0xff;
          break;
        case 4:
          val = (byte + paethPredictor(a, b, c)) & 0xff;
          break;
        default:
          throw new Error(`Unsupported PNG scanline filter type: ${filter}`);
      }
      out[dstOffset + x] = val;
    }
  }
  return out;
}

function applyAdaptiveFilters(
  pixels: Uint8Array,
  width: number,
  height: number,
  bpp: number,
): Buffer {
  const stride = width * bpp;
  const out = Buffer.alloc(height * (stride + 1));
  const candidates: Uint8Array[] = [
    new Uint8Array(stride),
    new Uint8Array(stride),
    new Uint8Array(stride),
    new Uint8Array(stride),
    new Uint8Array(stride),
  ];

  for (let y = 0; y < height; y += 1) {
    const rowOffset = y * stride;
    let bestFilter = 0;
    let bestScore = Number.POSITIVE_INFINITY;

    for (let filter = 0; filter < 5; filter += 1) {
      const buf = candidates[filter];
      if (!buf) continue;
      let score = 0;
      for (let x = 0; x < stride; x += 1) {
        const cur = pixels[rowOffset + x] ?? 0;
        const a = x >= bpp ? (pixels[rowOffset + x - bpp] ?? 0) : 0;
        const b = y > 0 ? (pixels[rowOffset - stride + x] ?? 0) : 0;
        const c = y > 0 && x >= bpp ? (pixels[rowOffset - stride + x - bpp] ?? 0) : 0;
        let predicted = 0;
        if (filter === 1) predicted = a;
        else if (filter === 2) predicted = b;
        else if (filter === 3) predicted = (a + b) >> 1;
        else if (filter === 4) predicted = paethPredictor(a, b, c);
        const diff = (cur - predicted) & 0xff;
        buf[x] = diff;
        score += diff < 128 ? diff : 256 - diff;
      }
      if (score < bestScore) {
        bestScore = score;
        bestFilter = filter;
      }
    }

    const outOffset = y * (stride + 1);
    out[outOffset] = bestFilter;
    const chosen = candidates[bestFilter];
    if (chosen) {
      out.set(chosen, outOffset + 1);
    }
  }
  return out;
}

function packRgbaKey(r: number, g: number, b: number, a: number): number {
  return (((r << 24) | (g << 16) | (b << 8) | a) >>> 0);
}

/**
 * Deterministically strips metadata chunks and losslessly recompresses an 8-bit
 * non-interlaced PNG buffer (RGB, RGBA, or indexed palette) using Node zlib.
 *
 * Zero external tools or npm dependencies are required, guaranteeing identical
 * output bytes across repeated runs and machines running the same Node version.
 */
export function compressPngDeterministic(input: Buffer): Buffer {
  if (input.length < 8 || !input.subarray(0, 8).equals(PNG_SIGNATURE)) {
    throw new Error("Input buffer is not a valid PNG file");
  }

  let offset = 8;
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = -1;
  let interlace = 0;
  let palette: Buffer | null = null;
  let trns: Buffer | null = null;
  const idatChunks: Buffer[] = [];
  let totalIdatBytes = 0;

  while (offset < input.length) {
    if (offset + 12 > input.length) {
      throw new Error("Truncated PNG chunk header");
    }
    const length = input.readUInt32BE(offset);
    const type = input.subarray(offset + 4, offset + 8).toString("ascii");
    const dataStart = offset + 8;
    const dataEnd = dataStart + length;
    if (dataEnd + 4 > input.length) {
      throw new Error(`Truncated PNG chunk payload for ${type}`);
    }
    const data = input.subarray(dataStart, dataEnd);
    if (type === "IHDR") {
      if (length !== 13) {
        throw new Error(`Invalid PNG IHDR length: ${length}`);
      }
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8] ?? 0;
      colorType = data[9] ?? -1;
      interlace = data[12] ?? 0;
    } else if (type === "PLTE") {
      palette = Buffer.from(data);
    } else if (type === "tRNS") {
      trns = Buffer.from(data);
    } else if (type === "IDAT") {
      totalIdatBytes += data.length;
      if (totalIdatBytes > MAX_PNG_IDAT_BYTES) {
        throw new Error(
          `PNG IDAT payload exceeds limit: ${totalIdatBytes} bytes > ${MAX_PNG_IDAT_BYTES} bytes`,
        );
      }
      idatChunks.push(data);
    } else if (type === "IEND") {
      break;
    }
    offset = dataEnd + 4;
  }

  if (width === 0 || height === 0 || bitDepth !== 8 || interlace !== 0) {
    throw new Error(
      `Unsupported PNG format (${width}x${height}, bitDepth=${bitDepth}, colorType=${colorType}, interlace=${interlace})`,
    );
  }
  if (width > MAX_PNG_DIMENSION || height > MAX_PNG_DIMENSION) {
    throw new Error(
      `PNG dimensions ${width}x${height} exceed limit (${MAX_PNG_DIMENSION}px per side)`,
    );
  }
  const pixelCount = width * height;
  if (pixelCount > MAX_PNG_PIXELS) {
    throw new Error(`PNG pixel count ${pixelCount} exceeds limit (${MAX_PNG_PIXELS} pixels)`);
  }

  const bpp = colorType === 6 ? 4 : colorType === 2 ? 3 : colorType === 3 ? 1 : 0;
  if (bpp === 0) {
    throw new Error(`Unsupported PNG colorType: ${colorType}`);
  }

  const expectedScanlineBytes = height * (width * bpp + 1);
  const raw = zlib.inflateSync(Buffer.concat(idatChunks), {
    maxOutputLength: expectedScanlineBytes,
  });
  const decoded = unfilterScanlines(raw, width, height, bpp);

  const rgba = new Uint8Array(pixelCount * 4);
  let hasAlpha = false;
  const uniqueColors = new Set<number>();
  let paletteEligible = true;

  for (let i = 0; i < pixelCount; i += 1) {
    let r = 0;
    let g = 0;
    let b = 0;
    let a = 255;
    if (colorType === 6) {
      r = decoded[i * 4] ?? 0;
      g = decoded[i * 4 + 1] ?? 0;
      b = decoded[i * 4 + 2] ?? 0;
      a = decoded[i * 4 + 3] ?? 255;
    } else if (colorType === 2) {
      r = decoded[i * 3] ?? 0;
      g = decoded[i * 3 + 1] ?? 0;
      b = decoded[i * 3 + 2] ?? 0;
    } else if (palette !== null) {
      const idx = decoded[i] ?? 0;
      r = palette[idx * 3] ?? 0;
      g = palette[idx * 3 + 1] ?? 0;
      b = palette[idx * 3 + 2] ?? 0;
      a = trns && idx < trns.length ? (trns[idx] ?? 255) : 255;
    } else {
      throw new Error("Indexed PNG is missing PLTE chunk");
    }

    if (a < 255) {
      hasAlpha = true;
    }
    rgba[i * 4] = r;
    rgba[i * 4 + 1] = g;
    rgba[i * 4 + 2] = b;
    rgba[i * 4 + 3] = a;

    if (paletteEligible) {
      uniqueColors.add(packRgbaKey(r, g, b, a));
      if (uniqueColors.size > 256) {
        paletteEligible = false;
      }
    }
  }

  const outIhdr = Buffer.alloc(13);
  outIhdr.writeUInt32BE(width, 0);
  outIhdr.writeUInt32BE(height, 4);
  outIhdr[8] = 8;
  outIhdr[10] = 0;
  outIhdr[11] = 0;
  outIhdr[12] = 0;

  const chunks: Buffer[] = [PNG_SIGNATURE];

  if (paletteEligible) {
    const sorted = Array.from(uniqueColors).sort((a, b) => a - b);
    const indexByColor = new Map<number, number>();
    const outPalette = Buffer.alloc(sorted.length * 3);
    const outTrns = hasAlpha ? Buffer.alloc(sorted.length, 255) : null;

    for (let i = 0; i < sorted.length; i += 1) {
      const key = sorted[i] ?? 0;
      indexByColor.set(key, i);
      outPalette[i * 3] = (key >>> 24) & 0xff;
      outPalette[i * 3 + 1] = (key >>> 16) & 0xff;
      outPalette[i * 3 + 2] = (key >>> 8) & 0xff;
      if (outTrns) {
        outTrns[i] = key & 0xff;
      }
    }

    const indexedRaw = Buffer.alloc(height * (width + 1));
    for (let y = 0; y < height; y += 1) {
      indexedRaw[y * (width + 1)] = 0;
      for (let x = 0; x < width; x += 1) {
        const px = y * width + x;
        const key = packRgbaKey(
          rgba[px * 4] ?? 0,
          rgba[px * 4 + 1] ?? 0,
          rgba[px * 4 + 2] ?? 0,
          rgba[px * 4 + 3] ?? 255,
        );
        indexedRaw[y * (width + 1) + 1 + x] = indexByColor.get(key) ?? 0;
      }
    }

    outIhdr[9] = 3; // Indexed palette
    chunks.push(makeChunk("IHDR", outIhdr));
    chunks.push(makeChunk("PLTE", outPalette));
    if (outTrns) {
      chunks.push(makeChunk("tRNS", outTrns));
    }
    chunks.push(makeChunk("IDAT", zlib.deflateSync(indexedRaw, { level: 9 })));
  } else if (!hasAlpha) {
    const rgb = new Uint8Array(pixelCount * 3);
    for (let i = 0; i < pixelCount; i += 1) {
      rgb[i * 3] = rgba[i * 4] ?? 0;
      rgb[i * 3 + 1] = rgba[i * 4 + 1] ?? 0;
      rgb[i * 3 + 2] = rgba[i * 4 + 2] ?? 0;
    }
    outIhdr[9] = 2; // RGB
    chunks.push(makeChunk("IHDR", outIhdr));
    chunks.push(
      makeChunk("IDAT", zlib.deflateSync(applyAdaptiveFilters(rgb, width, height, 3), { level: 9 })),
    );
  } else {
    outIhdr[9] = 6; // RGBA
    chunks.push(makeChunk("IHDR", outIhdr));
    chunks.push(
      makeChunk("IDAT", zlib.deflateSync(applyAdaptiveFilters(rgba, width, height, 4), { level: 9 })),
    );
  }

  chunks.push(makeChunk("IEND", Buffer.alloc(0)));
  return Buffer.concat(chunks);
}
