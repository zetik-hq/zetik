import type { LabelLayer, SupportedDpi } from "@zetik/wasm-client";

export const UM_PER_MM = 1_000;
export const MIN_LAYER_SIZE_UM = 1_000;
export const DEFAULT_DUPLICATE_OFFSET_UM = 2_000;
export const DEFAULT_SNAP_THRESHOLD_UM = 1_000;

export const DOT_PITCH_NM: Record<SupportedDpi, number> = {
  203: 125_000,
  300: 84_667,
  600: 42_333,
};

export interface LayerBoundsUm {
  x_um: number;
  y_um: number;
  width_um: number;
  height_um: number;
}

export type ResizeHandle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";

export interface SnapGuide {
  axis: "x" | "y";
  positionUm: number;
}

export interface SnapResult {
  dxUm: number;
  dyUm: number;
  guides: SnapGuide[];
}

/** Converts integer micrometers to millimeters for display. */
export function umToMm(um: number): number {
  return um / UM_PER_MM;
}

/** Converts millimeters to integer micrometers (Zetik IR unit). */
export function mmToUm(mm: number): number {
  return Math.round(mm * UM_PER_MM);
}

/** Formats micrometers as a clean millimeter string (e.g. "12.5 mm"). */
export function formatUmAsMm(um: number, decimals = 1): string {
  const mm = um / UM_PER_MM;
  const fixed = mm.toFixed(decimals);
  return fixed.endsWith(".0") ? fixed.slice(0, -2) : fixed;
}

/** Converts integer micrometers to integer thermal dots at a given DPI. */
export function umToDots(um: number, dpi: SupportedDpi): number {
  return Math.round((um * 1_000) / DOT_PITCH_NM[dpi]);
}

/** Converts thermal dots to integer micrometers at a given DPI. */
export function dotsToUm(dots: number, dpi: SupportedDpi): number {
  return Math.round((dots * DOT_PITCH_NM[dpi]) / 1_000);
}

/** Snaps a micrometer coordinate to the nearest integer multiple of gridUm. */
export function snapUm(valueUm: number, gridUm: number): number {
  if (gridUm <= 0) {
    return Math.round(valueUm);
  }
  return Math.round(valueUm / gridUm) * gridUm;
}

/** Returns the bounding box of any Zetik IR layer in integer micrometers. */
export function getLayerBoundsUm(layer: LabelLayer): LayerBoundsUm {
  if (layer.type === "line") {
    const minX = Math.min(layer.x1_um, layer.x2_um);
    const minY = Math.min(layer.y1_um, layer.y2_um);
    return {
      x_um: minX,
      y_um: minY,
      width_um: Math.max(MIN_LAYER_SIZE_UM, Math.abs(layer.x2_um - layer.x1_um)),
      height_um: Math.max(MIN_LAYER_SIZE_UM, Math.abs(layer.y2_um - layer.y1_um)),
    };
  }
  return {
    x_um: layer.x_um,
    y_um: layer.y_um,
    width_um: layer.width_um,
    height_um: layer.height_um,
  };
}

/** Translates a layer by integer micrometer deltas without mutating the input. */
export function translateLayer(layer: LabelLayer, dxUm: number, dyUm: number): LabelLayer {
  const intDx = Math.round(dxUm);
  const intDy = Math.round(dyUm);
  if (layer.type === "line") {
    return {
      ...layer,
      x1_um: layer.x1_um + intDx,
      y1_um: layer.y1_um + intDy,
      x2_um: layer.x2_um + intDx,
      y2_um: layer.y2_um + intDy,
    };
  }
  return {
    ...layer,
    x_um: layer.x_um + intDx,
    y_um: layer.y_um + intDy,
  };
}

/** Resizes a layer from one of 8 handles in integer micrometers. */
export function resizeLayer(
  layer: LabelLayer,
  handle: ResizeHandle,
  dxUm: number,
  dyUm: number,
  minSizeUm = MIN_LAYER_SIZE_UM,
): LabelLayer {
  const intDx = Math.round(dxUm);
  const intDy = Math.round(dyUm);
  const affectsLeft = handle === "nw" || handle === "w" || handle === "sw";
  const affectsRight = handle === "ne" || handle === "e" || handle === "se";
  const affectsTop = handle === "nw" || handle === "n" || handle === "ne";
  const affectsBottom = handle === "sw" || handle === "s" || handle === "se";

  if (layer.type === "line") {
    let x1 = layer.x1_um;
    let y1 = layer.y1_um;
    let x2 = layer.x2_um;
    let y2 = layer.y2_um;

    if (affectsLeft) {
      if (x1 <= x2) x1 += intDx;
      else x2 += intDx;
    }
    if (affectsRight) {
      if (x2 >= x1) x2 += intDx;
      else x1 += intDx;
    }
    if (affectsTop) {
      if (y1 <= y2) y1 += intDy;
      else y2 += intDy;
    }
    if (affectsBottom) {
      if (y2 >= y1) y2 += intDy;
      else y1 += intDy;
    }

    if (x1 === x2 && y1 === y2) {
      x2 += minSizeUm;
    }

    return {
      ...layer,
      x1_um: x1,
      y1_um: y1,
      x2_um: x2,
      y2_um: y2,
    };
  }

  let nextX = layer.x_um;
  let nextY = layer.y_um;
  let nextW = layer.width_um;
  let nextH = layer.height_um;

  if (affectsRight) {
    nextW = Math.max(minSizeUm, layer.width_um + intDx);
  }
  if (affectsLeft) {
    const clampedDx = Math.min(intDx, layer.width_um - minSizeUm);
    nextX = layer.x_um + clampedDx;
    nextW = layer.width_um - clampedDx;
  }
  if (affectsBottom) {
    nextH = Math.max(minSizeUm, layer.height_um + intDy);
  }
  if (affectsTop) {
    const clampedDy = Math.min(intDy, layer.height_um - minSizeUm);
    nextY = layer.y_um + clampedDy;
    nextH = layer.height_um - clampedDy;
  }

  return {
    ...layer,
    x_um: nextX,
    y_um: nextY,
    width_um: nextW,
    height_um: nextH,
  };
}

/** Generates a deterministic unique layer_id for duplicated layers. */
export function nextUniqueLayerId(baseId: string, existingIds: ReadonlySet<string>): string {
  const firstCandidate = `${baseId}_copy`;
  if (!existingIds.has(firstCandidate)) {
    return firstCandidate;
  }
  let suffix = 2;
  while (existingIds.has(`${baseId}_copy_${suffix}`)) {
    suffix += 1;
  }
  return `${baseId}_copy_${suffix}`;
}

/** Clones and offsets a layer with a unique layer_id. */
export function duplicateLayer(
  layer: LabelLayer,
  existingIds: ReadonlySet<string>,
  offsetUm = DEFAULT_DUPLICATE_OFFSET_UM,
): LabelLayer {
  const cloned = structuredClone(layer);
  cloned.layer_id = nextUniqueLayerId(layer.layer_id, existingIds);
  return translateLayer(cloned, offsetUm, offsetUm);
}

/**
 * Computes magnetic snap-to-grid and alignment guides (canvas edges/center + sibling layers)
 * for a moving bounding box, returning adjusted micrometer deltas and active guide lines.
 */
export function computeSnapGuides(
  baseBounds: LayerBoundsUm,
  rawDxUm: number,
  rawDyUm: number,
  otherBounds: readonly LayerBoundsUm[],
  canvasWidthUm: number,
  canvasHeightUm: number,
  gridUm: number,
  snapEnabled: boolean,
  thresholdUm = DEFAULT_SNAP_THRESHOLD_UM,
): SnapResult {
  if (!snapEnabled) {
    return {
      dxUm: Math.round(rawDxUm),
      dyUm: Math.round(rawDyUm),
      guides: [],
    };
  }

  const candidateX = baseBounds.x_um + rawDxUm;
  const candidateY = baseBounds.y_um + rawDyUm;
  const guides: SnapGuide[] = [];

  const targetXs = new Set<number>([0, Math.round(canvasWidthUm / 2), canvasWidthUm]);
  const targetYs = new Set<number>([0, Math.round(canvasHeightUm / 2), canvasHeightUm]);

  for (const other of otherBounds) {
    targetXs.add(other.x_um);
    targetXs.add(other.x_um + Math.round(other.width_um / 2));
    targetXs.add(other.x_um + other.width_um);

    targetYs.add(other.y_um);
    targetYs.add(other.y_um + Math.round(other.height_um / 2));
    targetYs.add(other.y_um + other.height_um);
  }

  // Check left, center, and right edges of moving layer against magnetic targets.
  const movingXOffsets = [0, Math.round(baseBounds.width_um / 2), baseBounds.width_um];
  let bestSnapX: { delta: number; guidePos: number; dist: number } | null = null;
  for (const offset of movingXOffsets) {
    const edge = candidateX + offset;
    for (const target of targetXs) {
      const dist = Math.abs(target - edge);
      if (dist <= thresholdUm && (!bestSnapX || dist < bestSnapX.dist)) {
        bestSnapX = {
          delta: target - (baseBounds.x_um + offset),
          guidePos: target,
          dist,
        };
      }
    }
  }

  const movingYOffsets = [0, Math.round(baseBounds.height_um / 2), baseBounds.height_um];
  let bestSnapY: { delta: number; guidePos: number; dist: number } | null = null;
  for (const offset of movingYOffsets) {
    const edge = candidateY + offset;
    for (const target of targetYs) {
      const dist = Math.abs(target - edge);
      if (dist <= thresholdUm && (!bestSnapY || dist < bestSnapY.dist)) {
        bestSnapY = {
          delta: target - (baseBounds.y_um + offset),
          guidePos: target,
          dist,
        };
      }
    }
  }

  let finalDxUm: number;
  if (bestSnapX) {
    finalDxUm = Math.round(bestSnapX.delta);
    guides.push({ axis: "x", positionUm: bestSnapX.guidePos });
  } else {
    finalDxUm = snapUm(candidateX, gridUm) - baseBounds.x_um;
  }

  let finalDyUm: number;
  if (bestSnapY) {
    finalDyUm = Math.round(bestSnapY.delta);
    guides.push({ axis: "y", positionUm: bestSnapY.guidePos });
  } else {
    finalDyUm = snapUm(candidateY, gridUm) - baseBounds.y_um;
  }

  return {
    dxUm: finalDxUm,
    dyUm: finalDyUm,
    guides,
  };
}
