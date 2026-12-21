import zlib from "node:zlib";
import { describe, expect, it } from "vitest";
import { compressPngDeterministic } from "../../../e2e/docs-capture/png-compress.js";

const PNG_SIG = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

function crc32(buf: Buffer): number {
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    crc ^= buf[i] ?? 0;
    for (let j = 0; j < 8; j += 1) {
      crc = (crc >>> 1) ^ ((crc & 1) !== 0 ? 0xedb88320 : 0);
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function makeChunk(type: string, data: Buffer): Buffer {
  const typeBuf = Buffer.from(type, "ascii");
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

function encodeTestRgbaPng(
  width: number,
  height: number,
  pixels: Uint8Array,
  extraChunks: Buffer[] = [],
): Buffer {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const rowBytes = width * 4;
  const raw = Buffer.alloc((rowBytes + 1) * height);
  for (let y = 0; y < height; y += 1) {
    raw[y * (rowBytes + 1)] = 0; // filter None
    Buffer.from(pixels.buffer, pixels.byteOffset + y * rowBytes, rowBytes).copy(
      raw,
      y * (rowBytes + 1) + 1,
    );
  }
  const idat = zlib.deflateSync(raw, { level: 0 });
  return Buffer.concat([
    PNG_SIG,
    makeChunk("IHDR", ihdr),
    ...extraChunks,
    makeChunk("IDAT", idat),
    makeChunk("IEND", Buffer.alloc(0)),
  ]);
}

function listChunkTypes(png: Buffer): string[] {
  const types: string[] = [];
  let offset = 8;
  while (offset < png.length) {
    const length = png.readUInt32BE(offset);
    types.push(png.subarray(offset + 4, offset + 8).toString("ascii"));
    offset += 12 + length;
  }
  return types;
}

describe("compressPngDeterministic", () => {
  it("strips non-essential metadata chunks and produces byte-identical output", () => {
    const pixels = new Uint8Array(8 * 8 * 4);
    for (let i = 0; i < 8 * 8; i += 1) {
      pixels[i * 4] = i % 2 === 0 ? 12 : 249;
      pixels[i * 4 + 1] = i % 2 === 0 ? 13 : 115;
      pixels[i * 4 + 2] = i % 2 === 0 ? 14 : 22;
      pixels[i * 4 + 3] = 255;
    }

    const withMetaA = encodeTestRgbaPng(8, 8, pixels, [
      makeChunk("tEXt", Buffer.from("Software\0run-A", "latin1")),
      makeChunk("tIME", Buffer.from([7, 234, 12, 20, 10, 0, 0])),
    ]);
    const withMetaB = encodeTestRgbaPng(8, 8, pixels, [
      makeChunk("tEXt", Buffer.from("Software\0run-B-different", "latin1")),
    ]);

    const outA = compressPngDeterministic(withMetaA);
    const outB = compressPngDeterministic(withMetaB);

    expect(outA.equals(outB)).toBe(true);
    expect(listChunkTypes(outA)).not.toContain("tEXt");
    expect(listChunkTypes(outA)).not.toContain("tIME");
    expect(outA.length).toBeLessThan(withMetaA.length);
  });

  it("uses lossless indexed palette when <= 256 unique colors and RGB when opaque with > 256 colors", () => {
    const smallPixels = new Uint8Array(4 * 4 * 4);
    for (let i = 0; i < 16; i += 1) {
      smallPixels[i * 4] = (i % 4) * 50;
      smallPixels[i * 4 + 1] = 20;
      smallPixels[i * 4 + 2] = 40;
      smallPixels[i * 4 + 3] = 255;
    }
    const indexed = compressPngDeterministic(encodeTestRgbaPng(4, 4, smallPixels));
    expect(listChunkTypes(indexed)).toContain("PLTE");
    expect(indexed[25]).toBe(3); // IHDR colorType = indexed

    const widePixels = new Uint8Array(20 * 20 * 4);
    for (let i = 0; i < 400; i += 1) {
      widePixels[i * 4] = i % 256;
      widePixels[i * 4 + 1] = Math.floor(i / 256) * 100;
      widePixels[i * 4 + 2] = (i * 7) % 256;
      widePixels[i * 4 + 3] = 255;
    }
    const rgb = compressPngDeterministic(encodeTestRgbaPng(20, 20, widePixels));
    expect(listChunkTypes(rgb)).not.toContain("PLTE");
    expect(rgb[25]).toBe(2); // IHDR colorType = RGB
  });

  it("rejects non-PNG input", () => {
    expect(() => compressPngDeterministic(Buffer.from("not a png"))).toThrow(/PNG/);
  });

  it("rejects oversized dimensions before inflating", () => {
    const makeDimPng = (width: number, height: number): Buffer => {
      const ihdr = Buffer.alloc(13);
      ihdr.writeUInt32BE(width, 0);
      ihdr.writeUInt32BE(height, 4);
      ihdr[8] = 8;
      ihdr[9] = 6;
      const idat = zlib.deflateSync(Buffer.alloc(5));
      return Buffer.concat([
        PNG_SIG,
        makeChunk("IHDR", ihdr),
        makeChunk("IDAT", idat),
        makeChunk("IEND", Buffer.alloc(0)),
      ]);
    };

    expect(() => compressPngDeterministic(makeDimPng(16_385, 1))).toThrow(/dimension|limit|unsupported/i);
    expect(() => compressPngDeterministic(makeDimPng(1, 16_385))).toThrow(/dimension|limit|unsupported/i);
    expect(() => compressPngDeterministic(makeDimPng(8_000, 8_000))).toThrow(/pixel|limit|unsupported/i);
  });

  it("rejects decompression-bomb IDAT payloads exceeding expected scanline bytes", () => {
    const ihdr = Buffer.alloc(13);
    ihdr.writeUInt32BE(1, 0);
    ihdr.writeUInt32BE(1, 4);
    ihdr[8] = 8;
    ihdr[9] = 6; // RGBA => expectedScanlineBytes = 1 * (1 * 4 + 1) = 5

    const oneByteOver = Buffer.concat([
      PNG_SIG,
      makeChunk("IHDR", ihdr),
      makeChunk("IDAT", zlib.deflateSync(Buffer.alloc(6))),
      makeChunk("IEND", Buffer.alloc(0)),
    ]);
    expect(() => compressPngDeterministic(oneByteOver)).toThrow();

    const bomb = Buffer.concat([
      PNG_SIG,
      makeChunk("IHDR", ihdr),
      makeChunk("IDAT", zlib.deflateSync(Buffer.alloc(1024 * 1024))),
      makeChunk("IEND", Buffer.alloc(0)),
    ]);
    expect(() => compressPngDeterministic(bomb)).toThrow();
  });
});
