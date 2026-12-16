import { describe, expect, it } from "vitest";
import { boxUmToDots, classifyDot, diffFrames, type RgbaFrame } from "./frames.js";

const WHITE = [255, 255, 255, 255] as const;
const BLACK = [0, 0, 0, 255] as const;
const SPOT_RED = [0xd6, 0x28, 0x28, 255] as const;

function frame(width: number, height: number, paint: [number, number, readonly number[]][] = []): RgbaFrame {
  const rgba = new Uint8ClampedArray(width * height * 4);
  for (let i = 0; i < rgba.length; i += 4) {
    rgba.set(WHITE, i);
  }
  for (const [x, y, color] of paint) {
    rgba.set(color, (y * width + x) * 4);
  }
  return { widthDots: width, heightDots: height, rgba };
}

describe("classifyDot", () => {
  it("tells media, black ink and SpotRed #D62828 apart", () => {
    expect(classifyDot(255, 255, 255)).toBe("media");
    expect(classifyDot(0, 0, 0)).toBe("black");
    expect(classifyDot(0xd6, 0x28, 0x28)).toBe("spot_red");
  });
});

describe("diffFrames", () => {
  it("reports no region for identical frames", () => {
    const a = frame(40, 20, [[3, 3, BLACK]]);
    expect(diffFrames(a, frame(40, 20, [[3, 3, BLACK]]))).toEqual({ changedDots: 0, regions: [] });
  });

  it("boxes a single moved dot even at 203 dpi scale", () => {
    const result = diffFrames(frame(40, 20, [[3, 3, BLACK]]), frame(40, 20, [[4, 3, BLACK]]));
    expect(result.changedDots).toBe(2);
    expect(result.regions).toEqual([{ x: 3, y: 3, width: 2, height: 1 }]);
  });

  it("counts a black-to-SpotRed ink swap as a change and keeps distant regions apart", () => {
    const result = diffFrames(
      frame(200, 50, [
        [1, 1, BLACK],
        [180, 40, BLACK],
      ]),
      frame(200, 50, [
        [1, 1, SPOT_RED],
        [180, 40, WHITE],
      ]),
    );
    expect(result.changedDots).toBe(2);
    expect(result.regions).toEqual([
      { x: 1, y: 1, width: 1, height: 1 },
      { x: 180, y: 40, width: 1, height: 1 },
    ]);
  });

  it("treats dots outside the smaller frame as media", () => {
    const result = diffFrames(frame(10, 10), frame(12, 10, [[11, 0, BLACK]]));
    expect(result.regions).toEqual([{ x: 11, y: 0, width: 1, height: 1 }]);
  });
});

describe("boxUmToDots", () => {
  it("never collapses a 100 um box below one dot at 203 dpi", () => {
    // 100 um is 0.8 dot at 203 dpi (125 um pitch).
    expect(boxUmToDots({ x_um: 1_000, y_um: 2_000, width_um: 100, height_um: 100 }, 203)).toEqual({
      x: 8,
      y: 16,
      width: 1,
      height: 1,
    });
  });

  it("rounds the start down and the end up so the box covers every touched dot", () => {
    expect(boxUmToDots({ x_um: 1_000, y_um: 0, width_um: 20_100, height_um: 4_000 }, 203)).toEqual({
      x: 8,
      y: 0,
      width: 161,
      height: 32,
    });
  });
});
