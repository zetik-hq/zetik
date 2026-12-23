export interface ImageSize {
  width: number;
  height: number;
}

function ascii(bytes: Uint8Array, offset: number, length: number): string {
  return String.fromCharCode(...bytes.subarray(offset, offset + length));
}

function readPngSize(view: DataView): ImageSize {
  return { width: view.getUint32(16), height: view.getUint32(20) };
}

/** Walks the JPEG segments up to the first frame header (`SOF0` to `SOF15`). */
function readJpegSize(view: DataView): ImageSize | null {
  let offset = 2;
  for (;;) {
    if (view.getUint8(offset) !== 0xff) {
      return null;
    }
    const marker = view.getUint8(offset + 1);
    if (marker === 0xff) {
      offset += 1; // Fill byte before a marker.
      continue;
    }
    const isFrameHeader =
      marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc;
    if (isFrameHeader) {
      return { width: view.getUint16(offset + 7), height: view.getUint16(offset + 5) };
    }
    offset += 2 + view.getUint16(offset + 2);
  }
}

function readWebpSize(bytes: Uint8Array, view: DataView): ImageSize | null {
  const uint24 = (offset: number): number =>
    view.getUint16(offset, true) | (view.getUint8(offset + 2) << 16);
  switch (ascii(bytes, 12, 4)) {
    case "VP8X":
      return { width: uint24(24) + 1, height: uint24(27) + 1 };
    case "VP8L": {
      const packed = view.getUint32(21, true);
      return { width: (packed & 0x3fff) + 1, height: ((packed >>> 14) & 0x3fff) + 1 };
    }
    case "VP8 ":
      return {
        width: view.getUint16(26, true) & 0x3fff,
        height: view.getUint16(28, true) & 0x3fff,
      };
    default:
      return null;
  }
}

/**
 * Reads the stored size of a PNG, JPEG or WebP image from its header.
 *
 * Returns `null` for any other content. The file name and the MIME type are not trusted,
 * and nothing is decompressed, so a small file cannot expand before its size is known.
 */
export function readImageSize(bytes: Uint8Array): ImageSize | null {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  try {
    if (ascii(bytes, 0, 8) === "\x89PNG\r\n\x1a\n") {
      return readPngSize(view);
    }
    if (bytes[0] === 0xff && bytes[1] === 0xd8) {
      return readJpegSize(view);
    }
    if (ascii(bytes, 0, 4) === "RIFF" && ascii(bytes, 8, 4) === "WEBP") {
      return readWebpSize(bytes, view);
    }
  } catch (error: unknown) {
    if (!(error instanceof RangeError)) {
      throw error;
    }
    // The file ends inside its header.
  }
  return null;
}
