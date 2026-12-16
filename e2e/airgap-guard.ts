import { expect, type BrowserContext, type Page } from "@playwright/test";

const STUDIO_PORT = process.env["ZETIK_E2E_STUDIO_PORT"] || "4173";
const WEB_PORTAL_PORT = process.env["ZETIK_E2E_WEB_PORTAL_PORT"] || "4174";

export const STUDIO_ORIGIN = `http://127.0.0.1:${STUDIO_PORT}`;
export const WEB_PORTAL_ORIGIN = `http://127.0.0.1:${WEB_PORTAL_PORT}`;

const ALLOWED_ORIGINS = new Set([
  STUDIO_ORIGIN,
  WEB_PORTAL_ORIGIN,
  `http://localhost:${STUDIO_PORT}`,
  `http://localhost:${WEB_PORTAL_PORT}`,
]);

function isAllowedAirGapUrl(rawUrl: string, allowedOrigins: ReadonlySet<string>): boolean {
  if (
    rawUrl.startsWith("data:") ||
    rawUrl.startsWith("blob:") ||
    rawUrl.startsWith("about:")
  ) {
    return true;
  }
  try {
    const parsed = new URL(rawUrl);
    return allowedOrigins.has(parsed.origin);
  } catch {
    return false;
  }
}

export interface AirGapGuard {
  externalRequests: string[];
  assertZeroExternalRequests: () => void;
}

/**
 * Installs strict browser-context network interception across all tabs and workers.
 * Aborts and records any HTTP/HTTPS request outside the local loopback origins.
 */
export async function installAirGapGuard(
  context: BrowserContext,
  extraAllowedOrigins: readonly string[] = [],
): Promise<AirGapGuard> {
  const allowedOrigins = new Set<string>([
    ...ALLOWED_ORIGINS,
    ...extraAllowedOrigins,
  ]);
  const externalRequests: string[] = [];

  await context.route("**/*", async (route) => {
    const url = route.request().url();
    if (isAllowedAirGapUrl(url, allowedOrigins)) {
      await route.continue();
      return;
    }
    externalRequests.push(`${route.request().method()} ${url}`);
    await route.abort("blockedbyclient");
  });

  return {
    externalRequests,
    assertZeroExternalRequests() {
      expect(
        externalRequests,
        `Air-gap violation: unexpected external requests detected: ${externalRequests.join(", ")}`,
      ).toEqual([]);
    },
  };
}

export interface CanvasPixelStats {
  width: number;
  height: number;
  darkPixels: number;
  lightPixels: number;
  opaquePixels: number;
  sampleSignature: string;
}

/**
 * Reads RGBA pixels directly from an HTML <canvas> and verifies that real 1-bit
 * monochrome thermal bitmap data (both ink and paper media) has been painted.
 */
export async function readThermalCanvasStats(
  page: Page,
  selector: string,
): Promise<CanvasPixelStats> {
  return page.locator(selector).evaluate((node) => {
    if (!(node instanceof HTMLCanvasElement)) {
      throw new Error(`Expected HTMLCanvasElement for selector ${selector}`);
    }
    const { width, height } = node;
    const ctx = node.getContext("2d");
    if (!ctx || width === 0 || height === 0) {
      return {
        width,
        height,
        darkPixels: 0,
        lightPixels: 0,
        opaquePixels: 0,
        sampleSignature: "",
      };
    }
    const data = ctx.getImageData(0, 0, width, height).data;
    let darkPixels = 0;
    let lightPixels = 0;
    let opaquePixels = 0;
    let checksum = 2166136261;

    for (let i = 0; i < data.length; i += 4) {
      const r = data[i] ?? 0;
      const g = data[i + 1] ?? 0;
      const b = data[i + 2] ?? 0;
      const a = data[i + 3] ?? 0;
      if (a > 0) {
        opaquePixels += 1;
      }
      if (r < 128 && g < 128 && b < 128 && a > 0) {
        darkPixels += 1;
      } else if (r > 200 && g > 200 && b > 200 && a > 0) {
        lightPixels += 1;
      }
      // Sample every 64th pixel for a fast deterministic FNV-1a signature.
      if ((i & 255) === 0) {
        checksum ^= r;
        checksum = Math.imul(checksum, 16777619) >>> 0;
      }
    }

    return {
      width,
      height,
      darkPixels,
      lightPixels,
      opaquePixels,
      sampleSignature: `${width}x${height}:${darkPixels}:${checksum.toString(16)}`,
    };
  });
}
