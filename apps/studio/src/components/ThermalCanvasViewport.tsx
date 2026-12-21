import { useEffect, useId, useRef, useState } from "react";
import { Copy, Magnet, Maximize2, Trash2, ZoomIn, ZoomOut } from "lucide-react";
import { Button, useI18n } from "@zetik/ui";
import type { LabelLayer, OverlayBox } from "@zetik/wasm-client";
import { STUDIO_DICTIONARY } from "../i18n/studio-dictionary.js";
import {
  DOMAIN_COMPONENTS,
  ZETIK_COMPONENT_MIME,
  buildDomainComponentInsertion,
  type DomainComponentId,
} from "../lib/domain-components.js";
import {
  UM_PER_MM,
  computeSnapGuides,
  formatUmAsMm,
  getLayerBoundsUm,
  resizeLayer,
  snapUm,
  translateLayer,
  type LayerBoundsUm,
  type ResizeHandle,
  type SnapGuide,
} from "../lib/geometry.js";
import { useStudioStore, useStudioStoreApi } from "../store/StudioStoreProvider.js";
import { isLayerLocked } from "../store/studio-store.js";

/** Base screen pixels per physical millimeter at 100% zoom. */
export const BASE_PX_PER_MM = 4;
const RULER_THICKNESS_PX = 24;

const RESIZE_HANDLES: readonly {
  handle: ResizeHandle;
  xRatio: number;
  yRatio: number;
  cursor: string;
}[] = [
  { handle: "nw", xRatio: 0, yRatio: 0, cursor: "nwse-resize" },
  { handle: "n", xRatio: 0.5, yRatio: 0, cursor: "ns-resize" },
  { handle: "ne", xRatio: 1, yRatio: 0, cursor: "nesw-resize" },
  { handle: "e", xRatio: 1, yRatio: 0.5, cursor: "ew-resize" },
  { handle: "se", xRatio: 1, yRatio: 1, cursor: "nwse-resize" },
  { handle: "s", xRatio: 0.5, yRatio: 1, cursor: "ns-resize" },
  { handle: "sw", xRatio: 0, yRatio: 1, cursor: "nesw-resize" },
  { handle: "w", xRatio: 0, yRatio: 0.5, cursor: "ew-resize" },
];

type PointerInteraction =
  | {
      kind: "drag";
      pointerId: number;
      startClientX: number;
      startClientY: number;
      primaryLayerId: string;
      baseLayers: LabelLayer[];
      basePrimaryBounds: LayerBoundsUm;
      otherBounds: LayerBoundsUm[];
    }
  | {
      kind: "resize";
      pointerId: number;
      startClientX: number;
      startClientY: number;
      layerId: string;
      handle: ResizeHandle;
      baseLayers: LabelLayer[];
      baseLayer: LabelLayer;
    };

function buildRulerTicks(lengthMm: number, zoom: number): number[] {
  const step = zoom < 0.5 ? 20 : zoom < 0.8 ? 10 : 5;
  const ticks: number[] = [];
  for (let mm = 0; mm <= lengthMm; mm += step) {
    ticks.push(mm);
  }
  return ticks;
}

/**
 * Hybrid 2D millimeter thermal canvas viewport:
 * - Renders live 1-bit RGBA thermal bitmap from zetik-wasm on an HTML <canvas> over Paper White (#FFFFFF)
 * - Mounts graduated millimeter rulers, smooth zoom, snap-to-grid magnetism guides,
 *   unalterable hatched Quiet Zones (from overlays_json), and 60 fps SVG/HTML selection/drag/resize handles.
 */
export function ThermalCanvasViewport() {
  const { t } = useI18n(STUDIO_DICTIONARY);
  const storeApi = useStudioStoreApi();
  const document = useStudioStore((s) => s.document);
  const masterFragments = useStudioStore((s) => s.masterFragments);
  const lockedFragmentAliases = useStudioStore((s) => s.lockedFragmentAliases);
  const dpi = useStudioStore((s) => s.dpi);
  const zoom = useStudioStore((s) => s.zoom);
  const snapToGrid = useStudioStore((s) => s.snapToGrid);
  const gridSizeUm = useStudioStore((s) => s.gridSizeUm);
  const selectedLayerIds = useStudioStore((s) => s.selectedLayerIds);
  const previewFrame = useStudioStore((s) => s.previewFrame);
  const engineError = useStudioStore((s) => s.engineError);

  const selectLayer = useStudioStore((s) => s.selectLayer);
  const clearSelection = useStudioStore((s) => s.clearSelection);
  const zoomIn = useStudioStore((s) => s.zoomIn);
  const zoomOut = useStudioStore((s) => s.zoomOut);
  const resetViewport = useStudioStore((s) => s.resetViewport);
  const toggleSnapToGrid = useStudioStore((s) => s.toggleSnapToGrid);
  const duplicateSelectedLayers = useStudioStore((s) => s.duplicateSelectedLayers);
  const deleteSelectedLayers = useStudioStore((s) => s.deleteSelectedLayers);

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const interactionRef = useRef<PointerInteraction | null>(null);
  const [snapGuides, setSnapGuides] = useState<SnapGuide[]>([]);
  const hatchPatternId = useId();

  const pxPerMm = BASE_PX_PER_MM * zoom;
  const pxPerUm = pxPerMm / UM_PER_MM;
  const widthMm = document.canvas.width_um / UM_PER_MM;
  const heightMm = document.canvas.height_um / UM_PER_MM;
  const surfaceWidthPx = Math.max(1, Math.round(widthMm * pxPerMm));
  const surfaceHeightPx = Math.max(1, Math.round(heightMm * pxPerMm));
  const cornerRadiusPx = Math.round(((document.canvas.corner_radius_um ?? 0) / UM_PER_MM) * pxPerMm);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !previewFrame) {
      return;
    }
    canvas.width = previewFrame.widthDots;
    canvas.height = previewFrame.heightDots;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      return;
    }
    const imageData = ctx.createImageData(previewFrame.widthDots, previewFrame.heightDots);
    imageData.data.set(previewFrame.rgba);
    ctx.putImageData(imageData, 0, 0);
  }, [previewFrame]);

  useEffect(() => {
    const handlePointerMove = (event: PointerEvent) => {
      const interaction = interactionRef.current;
      if (!interaction) {
        return;
      }

      const rawDxUm = (event.clientX - interaction.startClientX) / pxPerUm;
      const rawDyUm = (event.clientY - interaction.startClientY) / pxPerUm;
      const state = storeApi.getState();

      if (interaction.kind === "drag") {
        const snap = computeSnapGuides(
          interaction.basePrimaryBounds,
          rawDxUm,
          rawDyUm,
          interaction.otherBounds,
          state.document.canvas.width_um,
          state.document.canvas.height_um,
          state.gridSizeUm,
          state.snapToGrid,
        );
        setSnapGuides(snap.guides);

        const selectedSet = new Set(
          state.selectedLayerIds.filter((id) => !isLayerLocked(state, id)),
        );
        state.updateDocumentTransient((doc) => ({
          ...doc,
          layers: interaction.baseLayers.map((layer) =>
            selectedSet.has(layer.layer_id) ? translateLayer(layer, snap.dxUm, snap.dyUm) : layer,
          ),
        }));
      } else {
        const dxUm = state.snapToGrid ? snapUm(rawDxUm, state.gridSizeUm) : Math.round(rawDxUm);
        const dyUm = state.snapToGrid ? snapUm(rawDyUm, state.gridSizeUm) : Math.round(rawDyUm);
        const resized = resizeLayer(interaction.baseLayer, interaction.handle, dxUm, dyUm);
        state.updateDocumentTransient((doc) => ({
          ...doc,
          layers: interaction.baseLayers.map((layer) =>
            layer.layer_id === interaction.layerId ? resized : layer,
          ),
        }));
      }
    };

    const handlePointerEnd = () => {
      if (!interactionRef.current) {
        return;
      }
      interactionRef.current = null;
      setSnapGuides([]);
      storeApi.getState().commitGesture();
    };

    window.addEventListener("pointermove", handlePointerMove);
    window.addEventListener("pointerup", handlePointerEnd);
    window.addEventListener("pointercancel", handlePointerEnd);
    return () => {
      window.removeEventListener("pointermove", handlePointerMove);
      window.removeEventListener("pointerup", handlePointerEnd);
      window.removeEventListener("pointercancel", handlePointerEnd);
    };
  }, [pxPerUm, storeApi]);

  useEffect(() => {
    return () => {
      storeApi.getState().setPointerCoordsUm(null);
    };
  }, [storeApi]);

  const startLayerDrag = (event: React.PointerEvent, layer: LabelLayer) => {
    event.stopPropagation();
    const state = storeApi.getState();
    const clickedLocked = isLayerLocked(state, layer.layer_id);
    const alreadySelected = state.selectedLayerIds.includes(layer.layer_id);
    if (!alreadySelected || event.shiftKey || (clickedLocked && state.selectedLayerIds.length > 1)) {
      selectLayer(layer.layer_id, event.shiftKey);
    }

    const updatedState = storeApi.getState();
    if (clickedLocked) {
      return;
    }
    const movableIds = updatedState.selectedLayerIds.filter(
      (id) => !isLayerLocked(updatedState, id),
    );
    if (movableIds.length === 0) {
      return;
    }
    const selectedSet = new Set(movableIds);
    const otherBounds = updatedState.document.layers
      .filter((item) => !selectedSet.has(item.layer_id))
      .map((item) => getLayerBoundsUm(item));

    updatedState.beginGesture();
    interactionRef.current = {
      kind: "drag",
      pointerId: event.pointerId,
      startClientX: event.clientX,
      startClientY: event.clientY,
      primaryLayerId: layer.layer_id,
      baseLayers: structuredClone(updatedState.document.layers),
      basePrimaryBounds: getLayerBoundsUm(layer),
      otherBounds,
    };
  };

  const startLayerResize = (
    event: React.PointerEvent,
    layer: LabelLayer,
    handle: ResizeHandle,
  ) => {
    event.stopPropagation();
    const state = storeApi.getState();
    if (isLayerLocked(state, layer.layer_id)) {
      return;
    }
    state.beginGesture();
    interactionRef.current = {
      kind: "resize",
      pointerId: event.pointerId,
      startClientX: event.clientX,
      startClientY: event.clientY,
      layerId: layer.layer_id,
      handle,
      baseLayers: structuredClone(state.document.layers),
      baseLayer: structuredClone(layer),
    };
  };

  const lockState = { document, masterFragments, lockedFragmentAliases };
  const allSelectedLocked =
    selectedLayerIds.length > 0 &&
    selectedLayerIds.every((id) => isLayerLocked(lockState, id));

  const quietZones: OverlayBox[] = (previewFrame?.overlays ?? []).filter(
    (overlay) => overlay.kind === "quiet_zone",
  );
  const horizontalTicks = buildRulerTicks(Math.ceil(widthMm), zoom);
  const verticalTicks = buildRulerTicks(Math.ceil(heightMm), zoom);

  return (
    <section className="flex min-w-0 flex-1 flex-col bg-[var(--surface-0)]">
      {/* Canvas viewport toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-xs">
        <div className="flex items-center gap-1.5">
          <Button
            type="button"
            size="sm"
            variant="secondary"
            aria-label={t("zoomOut")}
            onClick={zoomOut}
            className="h-7 px-2"
          >
            <ZoomOut className="h-3.5 w-3.5" strokeWidth={1.75} />
          </Button>
          <span
            data-testid="studio-zoom-readout"
            className="min-w-12 text-center font-mono text-xs font-medium"
          >
            {Math.round(zoom * 100)}%
          </span>
          <Button
            type="button"
            size="sm"
            variant="secondary"
            aria-label={t("zoomIn")}
            onClick={zoomIn}
            className="h-7 px-2"
          >
            <ZoomIn className="h-3.5 w-3.5" strokeWidth={1.75} />
          </Button>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            aria-label={t("zoomReset")}
            onClick={resetViewport}
            className="h-7 px-2"
          >
            <Maximize2 className="h-3.5 w-3.5" strokeWidth={1.75} />
          </Button>

          <div className="mx-1 h-4 w-px bg-[var(--border-subtle)]" />

          <Button
            type="button"
            size="sm"
            variant={snapToGrid ? "primary" : "secondary"}
            aria-pressed={snapToGrid}
            data-testid="studio-snap-toggle"
            onClick={toggleSnapToGrid}
            className="h-7 gap-1.5 px-2.5"
          >
            <Magnet className="h-3.5 w-3.5" strokeWidth={1.75} />
            <span className="font-mono text-[11px]">
              {snapToGrid ? t("snapOn") : t("snapOff")}
            </span>
          </Button>
        </div>

        <div className="flex items-center gap-1.5">
          {selectedLayerIds.length > 0 && (
            <>
              <Button
                type="button"
                size="sm"
                variant="secondary"
                onClick={duplicateSelectedLayers}
                className="h-7 gap-1 px-2"
              >
                <Copy className="h-3.5 w-3.5" strokeWidth={1.75} />
                <span>{t("duplicateLayer")}</span>
              </Button>
              <Button
                type="button"
                size="sm"
                variant="secondary"
                disabled={allSelectedLocked}
                onClick={deleteSelectedLayers}
                className="h-7 gap-1 px-2"
              >
                <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} />
                <span>{t("deleteLayer")}</span>
              </Button>
            </>
          )}
          <span className="hidden items-center gap-1.5 font-mono text-[11px] text-[var(--text-muted)] md:inline-flex">
            <span
              className="inline-block h-2.5 w-2.5 rounded-[2px] border border-[#f59e0b]"
              style={{
                backgroundImage:
                  "repeating-linear-gradient(45deg, rgba(245,158,11,0.35), rgba(245,158,11,0.35) 2px, transparent 2px, transparent 4px)",
              }}
            />
            {t("quietZoneLegend")}
          </span>
        </div>
      </div>

      {engineError && (
        <div
          role="alert"
          className="mx-4 mt-3 rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-3 py-2 text-xs text-[var(--color-safety-red)]"
        >
          {t("engineError", { message: engineError })}
        </div>
      )}

      {/* Main scrollable stage with graduated millimeter rulers & Paper White thermal surface */}
      <div
        className="zetik-hero-grid relative flex flex-1 items-center justify-center overflow-auto p-8"
        onPointerDown={(event) => {
          if (event.target === event.currentTarget) {
            clearSelection();
          }
        }}
      >
        <div
          className="relative inline-grid select-none"
          style={{
            gridTemplateColumns: `${RULER_THICKNESS_PX}px ${surfaceWidthPx}px`,
            gridTemplateRows: `${RULER_THICKNESS_PX}px ${surfaceHeightPx}px`,
          }}
        >
          {/* Ruler origin corner */}
          <div className="flex items-center justify-center border-b border-r border-[var(--border-strong)] bg-[var(--surface-1)] font-mono text-[9px] text-[var(--text-muted)]">
            mm
          </div>

          {/* Horizontal millimeter ruler */}
          <div
            data-testid="studio-ruler-x"
            data-length-mm={widthMm}
            className="relative overflow-hidden border-b border-[var(--border-strong)] bg-[var(--surface-1)]"
            style={{ width: surfaceWidthPx, height: RULER_THICKNESS_PX }}
          >
            {horizontalTicks.map((mm) => (
              <div
                key={`x-${mm}`}
                className="absolute bottom-0 flex flex-col items-start"
                style={{ left: `${mm * pxPerMm}px` }}
              >
                <span className="pl-0.5 font-mono text-[9px] leading-none text-[var(--text-muted)]">
                  {mm}
                </span>
                <span className="mt-0.5 h-2 w-px bg-[var(--border-strong)]" />
              </div>
            ))}
          </div>

          {/* Vertical millimeter ruler */}
          <div
            data-testid="studio-ruler-y"
            data-length-mm={heightMm}
            className="relative overflow-hidden border-r border-[var(--border-strong)] bg-[var(--surface-1)]"
            style={{ width: RULER_THICKNESS_PX, height: surfaceHeightPx }}
          >
            {verticalTicks.map((mm) => (
              <div
                key={`y-${mm}`}
                className="absolute right-0 flex items-center"
                style={{ top: `${mm * pxPerMm}px` }}
              >
                <span className="pr-0.5 font-mono text-[9px] leading-none text-[var(--text-muted)]">
                  {mm}
                </span>
                <span className="h-px w-2 bg-[var(--border-strong)]" />
              </div>
            ))}
          </div>

          {/* Paper White (#FFFFFF) physical label surface */}
          <div
            data-testid="studio-label-surface"
            className="antigravity-canvas-paper relative border border-[var(--border-strong)] shadow-sm"
            style={{
              width: surfaceWidthPx,
              height: surfaceHeightPx,
              borderRadius: cornerRadiusPx,
              backgroundColor: "#FFFFFF",
              color: "#000000",
            }}
            onPointerMove={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              if (
                !Number.isFinite(event.clientX) ||
                !Number.isFinite(event.clientY) ||
                rect.width <= 0 ||
                rect.height <= 0 ||
                pxPerUm <= 0
              ) {
                return;
              }
              const xUm = Math.min(
                document.canvas.width_um,
                Math.max(0, Math.round((event.clientX - rect.left) / pxPerUm)),
              );
              const yUm = Math.min(
                document.canvas.height_um,
                Math.max(0, Math.round((event.clientY - rect.top) / pxPerUm)),
              );
              storeApi.getState().setPointerCoordsUm({ x_um: xUm, y_um: yUm });
            }}
            onPointerLeave={() => {
              storeApi.getState().setPointerCoordsUm(null);
            }}
            onPointerDown={(event) => {
              if (event.target === event.currentTarget) {
                clearSelection();
              }
            }}
            onDragOver={(event) => {
              event.preventDefault();
            }}
            onDrop={(event) => {
              event.preventDefault();
              const rawId =
                event.dataTransfer.getData(ZETIK_COMPONENT_MIME) ||
                event.dataTransfer.getData("text/plain");
              const match = DOMAIN_COMPONENTS.find((c) => c.id === rawId);
              if (!match) {
                return;
              }
              const rect = event.currentTarget.getBoundingClientRect();
              const hasCoords =
                Number.isFinite(event.clientX) &&
                Number.isFinite(event.clientY) &&
                rect.width > 0 &&
                rect.height > 0;
              const positionUm = hasCoords
                ? {
                    x_um: (event.clientX - rect.left) / pxPerUm,
                    y_um: (event.clientY - rect.top) / pxPerUm,
                  }
                : undefined;
              const state = storeApi.getState();
              const result = buildDomainComponentInsertion(
                match.id as DomainComponentId,
                state.document,
                state.sampleData,
                positionUm,
              );
              state.setSampleData(result.nextSampleData);
              state.setDocument(result.nextDocument);
              state.selectLayer(result.layer.layer_id);
            }}
          >
            {/* 1-bit monochrome thermal bitmap rendered by zetik-wasm */}
            {previewFrame ? (
              <canvas
                ref={canvasRef}
                data-testid="studio-preview-canvas"
                className="pointer-events-none block h-full w-full"
                style={{
                  imageRendering: "pixelated",
                  borderRadius: cornerRadiusPx,
                }}
              />
            ) : (
              <div className="flex h-full w-full items-center justify-center font-mono text-xs text-[#475569]">
                {t("loadingPreview")}
              </div>
            )}

            {/* Crisp SVG overlay: unalterable hatched Quiet Zones + snap-to-grid guides + layer bounds */}
            <svg
              data-testid="studio-interactive-overlay"
              className="absolute inset-0 h-full w-full overflow-visible"
              viewBox={`0 0 ${document.canvas.width_um} ${document.canvas.height_um}`}
              preserveAspectRatio="none"
            >
              <defs>
                <pattern
                  id={hatchPatternId}
                  width={Math.max(800, gridSizeUm)}
                  height={Math.max(800, gridSizeUm)}
                  patternTransform="rotate(45)"
                  patternUnits="userSpaceOnUse"
                >
                  <line
                    x1="0"
                    y1="0"
                    x2="0"
                    y2={Math.max(800, gridSizeUm)}
                    stroke="#f59e0b"
                    strokeOpacity="0.45"
                    strokeWidth={Math.max(180, gridSizeUm * 0.22)}
                  />
                </pattern>
              </defs>

              {/* Unalterable hatched Quiet Zones driven by overlays_json */}
              {previewFrame &&
                quietZones.map((overlay, idx) => {
                  const xUm = (overlay.bounds.x / previewFrame.widthDots) * document.canvas.width_um;
                  const yUm =
                    (overlay.bounds.y / previewFrame.heightDots) * document.canvas.height_um;
                  const wUm =
                    (overlay.bounds.width / previewFrame.widthDots) * document.canvas.width_um;
                  const hUm =
                    (overlay.bounds.height / previewFrame.heightDots) * document.canvas.height_um;

                  return (
                    <g
                      key={`qz-${overlay.layer_id}-${idx}`}
                      data-testid="quiet-zone-overlay"
                      data-layer-id={overlay.layer_id}
                      style={{ pointerEvents: "none" }}
                    >
                      <rect
                        x={xUm}
                        y={yUm}
                        width={wUm}
                        height={hUm}
                        fill={`url(#${hatchPatternId})`}
                        stroke="#f59e0b"
                        strokeOpacity="0.85"
                        strokeWidth={Math.max(150, 1 / pxPerUm)}
                        strokeDasharray={`${Math.max(600, 4 / pxPerUm)} ${Math.max(400, 3 / pxPerUm)}`}
                      />
                    </g>
                  );
                })}

              {/* Snap-to-grid magnetism guides during drag */}
              {snapGuides.map((guide, idx) =>
                guide.axis === "x" ? (
                  <line
                    key={`guide-x-${idx}`}
                    data-testid="snap-guide"
                    x1={guide.positionUm}
                    y1={0}
                    x2={guide.positionUm}
                    y2={document.canvas.height_um}
                    stroke="#f97316"
                    strokeWidth={Math.max(180, 1.5 / pxPerUm)}
                    strokeDasharray={`${Math.max(700, 4 / pxPerUm)} ${Math.max(450, 3 / pxPerUm)}`}
                    style={{ pointerEvents: "none" }}
                  />
                ) : (
                  <line
                    key={`guide-y-${idx}`}
                    data-testid="snap-guide"
                    x1={0}
                    y1={guide.positionUm}
                    x2={document.canvas.width_um}
                    y2={guide.positionUm}
                    stroke="#f97316"
                    strokeWidth={Math.max(180, 1.5 / pxPerUm)}
                    strokeDasharray={`${Math.max(700, 4 / pxPerUm)} ${Math.max(450, 3 / pxPerUm)}`}
                    style={{ pointerEvents: "none" }}
                  />
                ),
              )}
            </svg>

            {/* HTML interactive layer hitboxes & resize handles (60 fps pointer tracking) */}
            <div className="pointer-events-none absolute inset-0">
              {document.layers.map((layer) => {
                const bounds = getLayerBoundsUm(layer);
                const isSelected = selectedLayerIds.includes(layer.layer_id);
                const isLocked = isLayerLocked(lockState, layer.layer_id);
                const leftPx = bounds.x_um * pxPerUm;
                const topPx = bounds.y_um * pxPerUm;
                const widthPx = Math.max(8, bounds.width_um * pxPerUm);
                const heightPx = Math.max(8, bounds.height_um * pxPerUm);

                return (
                  <div
                    key={layer.layer_id}
                    data-testid={`layer-overlay-${layer.layer_id}`}
                    data-layer-id={layer.layer_id}
                    data-selected={isSelected ? "true" : "false"}
                    data-locked={isLocked ? "true" : "false"}
                    data-x-um={bounds.x_um}
                    data-y-um={bounds.y_um}
                    data-width-um={bounds.width_um}
                    data-height-um={bounds.height_um}
                    role="button"
                    tabIndex={0}
                    aria-label={layer.layer_id}
                    aria-pressed={isSelected}
                    onPointerDown={(event) => startLayerDrag(event, layer)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" || event.key === " ") {
                        event.preventDefault();
                        selectLayer(layer.layer_id, event.shiftKey);
                      }
                    }}
                    className={`pointer-events-auto absolute ${
                      isLocked ? "cursor-not-allowed" : "cursor-move"
                    } ${
                      isSelected
                        ? isLocked
                          ? "border-2 border-[var(--color-industrial-amber)] bg-[var(--color-industrial-amber)]/10"
                          : "border-2 border-[var(--color-thermal-orange)] bg-[var(--color-thermal-orange)]/5"
                        : "border border-transparent hover:border-[#0f172a]/35"
                    }`}
                    style={{
                      left: `${leftPx}px`,
                      top: `${topPx}px`,
                      width: `${widthPx}px`,
                      height: `${heightPx}px`,
                    }}
                  >
                    {isSelected && (
                      <>
                        <span
                          className={`pointer-events-none absolute -top-5 left-0 rounded-[var(--radius-control)] px-1.5 py-0.5 font-mono text-[10px] font-semibold leading-none text-[var(--color-thermal-orange-ink)] ${
                            isLocked
                              ? "bg-[var(--color-industrial-amber)]"
                              : "bg-[var(--color-thermal-orange)]"
                          }`}
                        >
                          {isLocked ? `LOCKED: ${layer.layer_id}` : layer.layer_id}
                        </span>
                        {!isLocked &&
                          RESIZE_HANDLES.map(({ handle, xRatio, yRatio, cursor }) => (
                            <div
                              key={handle}
                              data-testid={`resize-handle-${handle}`}
                              onPointerDown={(event) => startLayerResize(event, layer, handle)}
                              className="absolute h-2.5 w-2.5 -translate-x-1/2 -translate-y-1/2 rounded-[2px] border border-[var(--color-thermal-orange)] bg-white"
                              style={{
                                left: `${xRatio * 100}%`,
                                top: `${yRatio * 100}%`,
                                cursor,
                              }}
                            />
                          ))}
                      </>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      </div>

      {/* Compact canvas frame telemetry strip */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border-subtle)] bg-[var(--surface-1)] px-4 py-1 font-mono text-[11px] text-[var(--text-secondary)]">
        <span data-testid="studio-frame-meta">
          {previewFrame
            ? `${previewFrame.widthDots} × ${previewFrame.heightDots} dots @ ${dpi} DPI`
            : "—"}
        </span>
        <span>
          {formatUmAsMm(document.canvas.width_um)} × {formatUmAsMm(document.canvas.height_um)} mm ·{" "}
          {t("layersCount", { count: document.layers.length })} ·{" "}
          {t("overlaysCount", { count: previewFrame?.overlays.length ?? 0 })}
        </span>
      </div>
    </section>
  );
}
