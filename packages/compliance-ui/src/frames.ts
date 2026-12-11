import type { DotBounds, SupportedDpi } from "@zetik/wasm-client";
import type { BoundingBoxUm } from "./classify.js";

/** RGBA thermal frame as returned by `WasmClient.renderPreview`. */
export interface RgbaFrame {
  widthDots: number;
  heightDots: number;
  rgba: Uint8ClampedArray;
}

/** Ink plane a preview dot belongs to. */
export type DotClass = "media" | "black" | "spot_red";

/** Result of a dot-level comparison of two frames. */
export interface FrameDiff {
  /** Number of dots whose ink plane differs. */
  changedDots: number;
  /** Tight boxes around clusters of changed dots, in reading order. */
  regions: DotBounds[];
}

/** Dot pitch in nanometers, matching zetik-core thermal profiles. */
const DOT_PITCH_NM: Record<SupportedDpi, number> = {
  203: 125_000,
  300: 84_667,
  600: 42_333,
};

/** Changed dots closer than this many tiles merge into one region. */
const TILE_DOTS = 32;

/**
 * Classifies one preview dot by ink plane. SpotRed renders as #D62828: a red
 * channel well above green and blue. Anything else dark is black ink.
 */
export function classifyDot(r: number, g: number, b: number): DotClass {
  if (r - g > 64 && r - b > 64) {
    return "spot_red";
  }
  return r + g + b < 384 ? "black" : "media";
}

function dotClassAt(frame: RgbaFrame, x: number, y: number): DotClass {
  if (x >= frame.widthDots || y >= frame.heightDots) {
    return "media";
  }
  const i = (y * frame.widthDots + x) * 4;
  return classifyDot(frame.rgba[i] ?? 255, frame.rgba[i + 1] ?? 255, frame.rgba[i + 2] ?? 255);
}

interface TileBox {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
}

/**
 * Compares two frames dot by dot on ink planes (media, black, SpotRed) and
 * groups changed dots into regions. Frames of different sizes are compared
 * over their union; dots outside a frame count as media. Pure and synchronous,
 * so the comparator never sends a frame anywhere.
 */
export function diffFrames(before: RgbaFrame, after: RgbaFrame): FrameDiff {
  const width = Math.max(before.widthDots, after.widthDots);
  const height = Math.max(before.heightDots, after.heightDots);
  const tilesX = Math.ceil(width / TILE_DOTS);
  const tilesY = Math.ceil(height / TILE_DOTS);
  const tiles = new Map<number, TileBox>();
  let changedDots = 0;

  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      if (dotClassAt(before, x, y) === dotClassAt(after, x, y)) {
        continue;
      }
      changedDots++;
      const key = Math.floor(y / TILE_DOTS) * tilesX + Math.floor(x / TILE_DOTS);
      const tile = tiles.get(key);
      if (tile) {
        tile.minX = Math.min(tile.minX, x);
        tile.minY = Math.min(tile.minY, y);
        tile.maxX = Math.max(tile.maxX, x);
        tile.maxY = Math.max(tile.maxY, y);
      } else {
        tiles.set(key, { minX: x, minY: y, maxX: x, maxY: y });
      }
    }
  }

  const seen = new Set<number>();
  const regions: DotBounds[] = [];
  const keys = [...tiles.keys()].sort((a, b) => a - b);
  for (const start of keys) {
    if (seen.has(start)) {
      continue;
    }
    seen.add(start);
    const stack = [start];
    let box: TileBox | undefined;
    while (stack.length > 0) {
      const key = stack.pop() as number;
      const tile = tiles.get(key) as TileBox;
      box = box
        ? {
            minX: Math.min(box.minX, tile.minX),
            minY: Math.min(box.minY, tile.minY),
            maxX: Math.max(box.maxX, tile.maxX),
            maxY: Math.max(box.maxY, tile.maxY),
          }
        : { ...tile };
      const tx = key % tilesX;
      const ty = Math.floor(key / tilesX);
      for (let dy = -1; dy <= 1; dy++) {
        for (let dx = -1; dx <= 1; dx++) {
          const nx = tx + dx;
          const ny = ty + dy;
          if (nx < 0 || ny < 0 || nx >= tilesX || ny >= tilesY) {
            continue;
          }
          const next = ny * tilesX + nx;
          if (tiles.has(next) && !seen.has(next)) {
            seen.add(next);
            stack.push(next);
          }
        }
      }
    }
    if (box) {
      regions.push({
        x: box.minX,
        y: box.minY,
        width: box.maxX - box.minX + 1,
        height: box.maxY - box.minY + 1,
      });
    }
  }
  return { changedDots, regions };
}

/**
 * Converts a micrometer box to the dots it touches at `dpi`: the start rounds
 * down, the end rounds up, and each side spans at least one dot, so a 100 um
 * shift stays visible at 203 dpi.
 */
export function boxUmToDots(box: BoundingBoxUm, dpi: SupportedDpi): DotBounds {
  const pitchNm = DOT_PITCH_NM[dpi];
  const toStart = (um: number) => Math.floor((um * 1_000) / pitchNm);
  const toEnd = (um: number) => Math.ceil((um * 1_000) / pitchNm);
  const x = toStart(box.x_um);
  const y = toStart(box.y_um);
  return {
    x,
    y,
    width: Math.max(1, toEnd(box.x_um + box.width_um) - x),
    height: Math.max(1, toEnd(box.y_um + box.height_um) - y),
  };
}
