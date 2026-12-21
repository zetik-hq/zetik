import { useEffect, useMemo, useRef, useState, type CSSProperties, type UIEvent } from "react";
import { Minus, Plus } from "lucide-react";
import { Badge, Button, cn, createTranslator, useOptionalLocale } from "@zetik/ui";
import {
  isWasmCancelledError,
  type DotBounds,
  type LabelDocument,
  type PreviewFrameResult,
  type PreviewOptions,
  type SupportedDpi,
  type WasmClient,
} from "@zetik/wasm-client";
import { classifyStructuralDiff, highlightBoxesUm, type ComplianceChange } from "./classify.js";
import { COMPARATOR_DICTIONARY } from "./dictionary.js";
import { boxUmToDots, diffFrames, type FrameDiff } from "./frames.js";

/** Comparison layout: two synchronized panes, a blended overlay, or a curtain slider. */
export type ComparatorMode = "side_by_side" | "overlay" | "curtain";

export interface FourEyesComparatorProps {
  /**
   * Wasm client used to render both revisions and, without `changes`, to diff
   * them. Renders run one after the other on the latest-wins preview channel,
   * so give the comparator a client no other view renders on at the same time.
   */
  client: WasmClient;
  /** Resolved IR JSON of the approved (reference) revision. */
  beforeDocJson: string;
  /** Resolved IR JSON of the revision under review. */
  afterDocJson: string;
  /** Sample ERP record rendered into both revisions. */
  dataJson?: string;
  /** Thermal resolution of both renders. Defaults to 300 dpi. */
  dpi?: SupportedDpi;
  /** ISO date (`YYYY-MM-DD`) that date expressions such as a DLC resolve against. */
  referenceDate?: string;
  /** ISO 3166 country whose public holidays date expressions skip, such as `FR`. */
  holidayCountry?: string;
  /**
   * Classified changes from the Hub (`GET /api/v1/templates/{id}/diff`). When
   * omitted, the comparator diffs locally through `client.structuralDiff`.
   */
  changes?: readonly ComplianceChange[];
  initialMode?: ComparatorMode;
  /** Called once both revisions are rendered and diffed. */
  onResolved?: (result: ComparatorResult) => void;
  className?: string;
}

/** Outcome of one comparison, reported through `onResolved`. */
export interface ComparatorResult {
  changes: ComplianceChange[];
  changedDots: number;
}

type Source = "structural" | "pixel";

interface Outline {
  key: string;
  source: Source;
  path: string;
  changeIndex: number | null;
  bounds: DotBounds;
}

interface Comparison {
  before: PreviewFrameResult;
  after: PreviewFrameResult;
  changes: ComplianceChange[];
  pixel: FrameDiff;
  outlines: Outline[];
}

type Status = { state: "loading" } | { state: "ready"; comparison: Comparison } | { state: "error"; reason: string };

const ZOOM_STEPS = [0.5, 0.75, 1, 1.5, 2, 3, 4] as const;
const BASE_PX_PER_MM = 4;
const MM_PER_INCH = 25.4;
const SPOT_RED = "#D62828";
const OUTLINE_STYLE: CSSProperties = {
  outline: "2px solid #ff2a2a",
  boxShadow: "0 0 6px 2px rgba(255, 42, 42, 0.85), inset 0 0 4px rgba(255, 42, 42, 0.6)",
};

function parseDoc(json: string): LabelDocument {
  return JSON.parse(json) as LabelDocument;
}

async function compare(
  client: WasmClient,
  beforeJson: string,
  afterJson: string,
  dataJson: string,
  options: PreviewOptions & { dpi: SupportedDpi },
  external: readonly ComplianceChange[] | undefined,
): Promise<Comparison> {
  const { dpi } = options;
  const beforeDoc = parseDoc(beforeJson);
  const afterDoc = parseDoc(afterJson);
  const changes = external
    ? [...external]
    : classifyStructuralDiff(await client.structuralDiff(beforeJson, afterJson), beforeDoc, afterDoc);
  // Sequential on purpose: a second concurrent render would cancel the first.
  const before = await client.renderPreview(beforeJson, dataJson, options);
  const after = await client.renderPreview(afterJson, dataJson, options);
  const pixel = diffFrames(before, after);

  const outlines: Outline[] = highlightBoxesUm(changes, beforeDoc, afterDoc).map((highlight, i) => ({
    key: `s${i}`,
    source: "structural",
    path: highlight.change.path,
    changeIndex: changes.indexOf(highlight.change),
    bounds: boxUmToDots(highlight.box, dpi),
  }));
  pixel.regions.forEach((bounds, i) => {
    outlines.push({ key: `p${i}`, source: "pixel", path: "", changeIndex: null, bounds });
  });
  return { before, after, changes, pixel, outlines };
}

function FrameCanvas({ frame, label }: { frame: PreviewFrameResult; label: string }) {
  const ref = useRef<HTMLCanvasElement | null>(null);
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) {
      return;
    }
    canvas.width = frame.widthDots;
    canvas.height = frame.heightDots;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      return;
    }
    const image = ctx.createImageData(frame.widthDots, frame.heightDots);
    image.data.set(frame.rgba);
    ctx.putImageData(image, 0, 0);
  }, [frame]);
  return (
    <canvas
      ref={ref}
      aria-label={label}
      data-testid="comparator-canvas"
      className="absolute inset-0 h-full w-full [image-rendering:pixelated]"
    />
  );
}

function Outlines({
  outlines,
  frame,
  active,
}: {
  outlines: readonly Outline[];
  frame: PreviewFrameResult;
  active: number | null;
}) {
  return (
    <>
      {outlines.map((outline) => {
        const isActive = active !== null && outline.changeIndex === active;
        return (
          <div
            key={outline.key}
            data-testid="diff-highlight"
            data-source={outline.source}
            data-path={outline.path}
            data-active={isActive ? "true" : "false"}
            className={cn(
              "pointer-events-none absolute min-h-[3px] min-w-[3px] rounded-[1px] transition-opacity",
              active !== null && !isActive && "opacity-40",
            )}
            style={{
              ...OUTLINE_STYLE,
              ...(isActive ? { outlineWidth: "3px" } : {}),
              left: `${(outline.bounds.x / frame.widthDots) * 100}%`,
              top: `${(outline.bounds.y / frame.heightDots) * 100}%`,
              width: `${(outline.bounds.width / frame.widthDots) * 100}%`,
              height: `${(outline.bounds.height / frame.heightDots) * 100}%`,
            }}
          />
        );
      })}
    </>
  );
}

function frameSize(frame: PreviewFrameResult, dpi: SupportedDpi, zoom: number): CSSProperties {
  const pxPerDot = (BASE_PX_PER_MM * MM_PER_INCH * zoom) / dpi;
  return {
    width: `${Math.round(frame.widthDots * pxPerDot)}px`,
    height: `${Math.round(frame.heightDots * pxPerDot)}px`,
  };
}

/**
 * Four-Eyes visual comparator: renders two label revisions through the Wasm
 * worker and shows them side by side, blended, or behind a curtain slider,
 * with luminous red outlines on every structural and pixel change and a
 * structural delta panel. Runs fully offline: frames never leave the page.
 */
export function FourEyesComparator({
  client,
  beforeDocJson,
  afterDocJson,
  dataJson = "{}",
  dpi = 300,
  referenceDate,
  holidayCountry,
  changes,
  initialMode = "side_by_side",
  onResolved,
  className,
}: FourEyesComparatorProps) {
  const locale = useOptionalLocale();
  const t = useMemo(() => createTranslator(COMPARATOR_DICTIONARY, locale), [locale]);
  const [status, setStatus] = useState<Status>({ state: "loading" });
  const [mode, setMode] = useState<ComparatorMode>(initialMode);
  const [zoomIndex, setZoomIndex] = useState(ZOOM_STEPS.indexOf(1));
  const [opacity, setOpacity] = useState(50);
  const [curtain, setCurtain] = useState(50);
  const [active, setActive] = useState<number | null>(null);
  const beforePaneRef = useRef<HTMLDivElement | null>(null);
  const afterPaneRef = useRef<HTMLDivElement | null>(null);
  const onResolvedRef = useRef(onResolved);
  onResolvedRef.current = onResolved;

  // Callers often pass a fresh array each render; key the effect on content.
  const changesKey = changes ? JSON.stringify(changes) : null;
  const changesRef = useRef(changes);
  changesRef.current = changes;

  useEffect(() => {
    let stale = false;
    setStatus({ state: "loading" });
    setActive(null);
    const options: PreviewOptions & { dpi: SupportedDpi } = {
      dpi,
      ...(referenceDate !== undefined ? { reference_date: referenceDate } : {}),
      ...(holidayCountry !== undefined ? { holiday_country: holidayCountry } : {}),
    };
    compare(client, beforeDocJson, afterDocJson, dataJson, options, changesRef.current).then(
      (comparison) => {
        if (stale) {
          return;
        }
        setStatus({ state: "ready", comparison });
        onResolvedRef.current?.({
          changes: comparison.changes,
          changedDots: comparison.pixel.changedDots,
        });
      },
      (err: unknown) => {
        if (stale || isWasmCancelledError(err)) {
          return;
        }
        setStatus({ state: "error", reason: err instanceof Error ? err.message : String(err) });
      },
    );
    return () => {
      stale = true;
    };
  }, [client, beforeDocJson, afterDocJson, dataJson, dpi, referenceDate, holidayCountry, changesKey]);

  const zoom = ZOOM_STEPS[zoomIndex] ?? 1;

  const syncScroll = (from: "before" | "after") => (event: UIEvent<HTMLDivElement>) => {
    const target = from === "before" ? afterPaneRef.current : beforePaneRef.current;
    const source = event.currentTarget;
    if (!target) {
      return;
    }
    if (target.scrollTop !== source.scrollTop) {
      target.scrollTop = source.scrollTop;
    }
    if (target.scrollLeft !== source.scrollLeft) {
      target.scrollLeft = source.scrollLeft;
    }
  };

  const modes: [ComparatorMode, string][] = [
    ["side_by_side", t("sideBySide")],
    ["overlay", t("overlay")],
    ["curtain", t("curtain")],
  ];

  const comparison = status.state === "ready" ? status.comparison : null;
  const identical =
    comparison !== null && comparison.changes.length === 0 && comparison.pixel.changedDots === 0;

  return (
    <section
      data-testid="four-eyes-comparator"
      data-mode={mode}
      className={cn("flex min-h-0 flex-col gap-3 text-[var(--text-primary)]", className)}
    >
      <header className="flex flex-wrap items-center gap-2">
        <div role="group" aria-label={t("modeGroup")} className="inline-flex gap-1">
          {modes.map(([value, label]) => (
            <Button
              key={value}
              size="sm"
              variant={mode === value ? "primary" : "secondary"}
              aria-pressed={mode === value}
              onClick={() => setMode(value)}
            >
              {label}
            </Button>
          ))}
        </div>
        <div className="inline-flex items-center gap-1">
          <Button
            size="sm"
            variant="ghost"
            aria-label={t("zoomOut")}
            disabled={zoomIndex === 0}
            onClick={() => setZoomIndex((i) => Math.max(0, i - 1))}
          >
            <Minus className="h-3.5 w-3.5" />
          </Button>
          <span data-testid="comparator-zoom" className="font-mono w-12 text-center text-xs">
            {Math.round(zoom * 100)}%
          </span>
          <Button
            size="sm"
            variant="ghost"
            aria-label={t("zoomIn")}
            disabled={zoomIndex === ZOOM_STEPS.length - 1}
            onClick={() => setZoomIndex((i) => Math.min(ZOOM_STEPS.length - 1, i + 1))}
          >
            <Plus className="h-3.5 w-3.5" />
          </Button>
        </div>
        {mode === "overlay" && (
          <label className="inline-flex items-center gap-2 text-xs text-[var(--text-secondary)]">
            {t("afterOpacity")}
            <input
              type="range"
              min={0}
              max={100}
              value={opacity}
              onChange={(event) => setOpacity(Number(event.target.value))}
            />
          </label>
        )}
        {mode === "curtain" && (
          <label className="inline-flex items-center gap-2 text-xs text-[var(--text-secondary)]">
            {t("curtainPosition")}
            <input
              type="range"
              min={0}
              max={100}
              value={curtain}
              onChange={(event) => setCurtain(Number(event.target.value))}
            />
          </label>
        )}
        <ul className="ml-auto flex items-center gap-3 text-xs text-[var(--text-secondary)]">
          <li className="inline-flex items-center gap-1">
            <span className="inline-block h-3 w-3 rounded-sm bg-black" aria-hidden="true" />
            {t("legendBlack")}
          </li>
          <li className="inline-flex items-center gap-1">
            <span className="inline-block h-3 w-3 rounded-sm" style={{ background: SPOT_RED }} aria-hidden="true" />
            {t("legendSpotRed")}
          </li>
          <li className="inline-flex items-center gap-1">
            <span className="inline-block h-3 w-3 rounded-sm" style={OUTLINE_STYLE} aria-hidden="true" />
            {t("legendOutline")}
          </li>
        </ul>
      </header>

      <p
        data-testid="comparator-status"
        data-state={status.state}
        role={status.state === "error" ? "alert" : "status"}
        className={cn(
          "text-xs",
          status.state === "error" ? "text-[var(--color-safety-red-text)]" : "text-[var(--text-muted)]",
        )}
      >
        {status.state === "loading" && t("loading")}
        {status.state === "error" && t("error", { reason: status.reason })}
        {comparison && (
          <span data-testid="comparator-pixel-count">
            {t("changedDots", { count: comparison.pixel.changedDots })}
          </span>
        )}
      </p>

      <div className="grid min-h-0 flex-1 gap-3 lg:grid-cols-[minmax(0,1fr)_20rem]">
        {comparison ? (
          mode === "side_by_side" ? (
            <div className="grid min-h-0 grid-cols-2 gap-3">
              {(["before", "after"] as const).map((side) => {
                const frame = comparison[side];
                return (
                  <figure key={side} className="flex min-h-0 flex-col gap-1">
                    <figcaption className="text-xs font-semibold text-[var(--text-secondary)]">
                      {t(side)}
                    </figcaption>
                    <div
                      ref={side === "before" ? beforePaneRef : afterPaneRef}
                      data-testid={`comparator-pane-${side}`}
                      onScroll={syncScroll(side)}
                      className="max-h-[60vh] overflow-auto rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-canvas)] p-3"
                    >
                      <div
                        data-testid="comparator-frame"
                        className="relative bg-white"
                        style={frameSize(frame, dpi, zoom)}
                      >
                        <FrameCanvas frame={frame} label={t(side)} />
                        <Outlines outlines={comparison.outlines} frame={frame} active={active} />
                      </div>
                    </div>
                  </figure>
                );
              })}
            </div>
          ) : (
            <div className="max-h-[60vh] min-h-0 overflow-auto rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-canvas)] p-3">
              <div
                data-testid="comparator-frame"
                className="relative bg-white"
                style={frameSize(comparison.after, dpi, zoom)}
              >
                <FrameCanvas frame={comparison.before} label={t("before")} />
                <div
                  data-testid="comparator-after-layer"
                  className="absolute inset-0"
                  style={
                    mode === "overlay"
                      ? { opacity: opacity / 100 }
                      : { clipPath: `inset(0 0 0 ${curtain}%)` }
                  }
                >
                  <FrameCanvas frame={comparison.after} label={t("after")} />
                </div>
                {mode === "curtain" && (
                  <div
                    aria-hidden="true"
                    className="pointer-events-none absolute inset-y-0 w-0.5 bg-[var(--color-thermal-orange)]"
                    style={{ left: `${curtain}%` }}
                  />
                )}
                <Outlines outlines={comparison.outlines} frame={comparison.after} active={active} />
              </div>
            </div>
          )
        ) : (
          <div className="min-h-40 rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)]" />
        )}

        <aside
          data-testid="structural-delta-panel"
          aria-label={t("deltaTitle")}
          className="flex min-h-0 flex-col gap-2 overflow-auto rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3"
        >
          <h3 className="text-sm font-semibold">
            {t("deltaTitle")}
            {comparison && <span className="font-mono ml-2 text-xs text-[var(--text-muted)]">{comparison.changes.length}</span>}
          </h3>
          {identical && (
            <p data-testid="comparator-identical" className="text-xs text-[var(--text-muted)]">
              {t("identical")}
            </p>
          )}
          <ul className="flex flex-col gap-1.5">
            {comparison?.changes.map((change, index) => (
              <li key={`${change.path}-${index}`}>
                <button
                  type="button"
                  data-testid="delta-row"
                  data-category={change.category}
                  aria-pressed={active === index}
                  onClick={() => setActive((current) => (current === index ? null : index))}
                  className={cn(
                    "flex w-full cursor-pointer flex-col gap-1 rounded-[var(--radius-control)] border p-2 text-left text-xs transition-colors",
                    active === index
                      ? "border-[#ff2a2a] bg-[#ff2a2a]/10"
                      : "border-[var(--border-subtle)] bg-[var(--surface-2)] hover:border-[var(--border-strong)]",
                  )}
                >
                  <span className="flex items-center gap-2">
                    <Badge variant="safety">{t(`category.${change.category}`)}</Badge>
                    <span className="text-[var(--text-muted)]">{t(`kind.${change.kind}`)}</span>
                  </span>
                  <code className="font-mono break-all text-[var(--text-secondary)]">{change.path}</code>
                  {(change.before !== undefined || change.after !== undefined) && (
                    <span className="font-mono break-all">
                      <del className="text-[var(--text-muted)]">{change.before ?? "∅"}</del>
                      {" → "}
                      <ins className="no-underline">{change.after ?? "∅"}</ins>
                    </span>
                  )}
                </button>
              </li>
            ))}
          </ul>
        </aside>
      </div>
    </section>
  );
}
