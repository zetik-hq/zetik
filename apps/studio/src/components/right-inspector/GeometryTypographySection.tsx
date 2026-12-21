import { useId } from "react";
import { Calculator } from "lucide-react";
import { Button, useI18n } from "@zetik/ui";
import type {
  LabelLayer,
  MediaType,
  OrthogonalRotation,
  RichTextLayer,
} from "@zetik/wasm-client";
import { RIGHT_INSPECTOR_DICTIONARY } from "../../i18n/right-inspector-dictionary.js";
import { getLayerBoundsUm } from "../../lib/geometry.js";
import { formatUmToMmInput } from "../../lib/mm-units.js";
import { useStudioStore } from "../../store/StudioStoreProvider.js";
import { MmNumberInput } from "./MmNumberInput.js";

const EMBEDDED_FONTS = [
  "Inter",
  "JetBrains Mono",
  "Liberation Sans Narrow",
  "OCR-B",
] as const;

const ROTATIONS: readonly OrthogonalRotation[] = [0, 90, 180, 270];

const TEXT_ALIGNMENTS: readonly NonNullable<RichTextLayer["align"]>[] = [
  "left",
  "center",
  "right",
  "justify",
];

const MEDIA_TYPES: readonly MediaType[] = [
  "direct_thermal",
  "thermal_transfer",
  "continuous_film",
  "die_cut_bicolor_ghs",
];

export interface GeometryTypographySectionProps {
  selectedLayer: LabelLayer | undefined;
  selectedCount: number;
  onOpenFormulaWizard: () => void;
}

/** Exact physical millimeter geometry, rotation, typography, and barcode property editor. */
export function GeometryTypographySection({
  selectedLayer,
  selectedCount,
  onOpenFormulaWizard,
}: GeometryTypographySectionProps) {
  const { t } = useI18n(RIGHT_INSPECTOR_DICTIONARY);
  const canvas = useStudioStore((s) => s.document.canvas);
  const updateCanvas = useStudioStore((s) => s.updateCanvas);
  const updateLayer = useStudioStore((s) => s.updateLayer);

  const rotationId = useId();
  const fontFamilyId = useId();
  const alignId = useId();
  const textExprId = useId();
  const quietZoneId = useId();
  const showHriId = useId();
  const digitalLinkId = useId();
  const filledId = useId();
  const mediaTypeId = useId();
  const canvasOrientationId = useId();

  if (selectedCount > 1) {
    return (
      <div className="rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5 text-xs text-[var(--text-muted)]">
        {t("multiSelectionNotice", { count: selectedCount })}
      </div>
    );
  }

  if (!selectedLayer) {
    return (
      <section className="flex flex-col gap-2.5">
        <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
          {t("sectionCanvas")}
        </h3>
        <div className="rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
          <div className="grid grid-cols-2 items-end gap-2">
            <MmNumberInput
              label={t("labelCanvasWidthMm")}
              valueUm={canvas.width_um}
              minUm={10_000}
              onCommitUm={(width_um) => updateCanvas({ width_um })}
            />
            <MmNumberInput
              label={t("labelCanvasHeightMm")}
              valueUm={canvas.height_um}
              minUm={10_000}
              onCommitUm={(height_um) => updateCanvas({ height_um })}
            />
            <MmNumberInput
              label={t("labelCornerRadiusMm")}
              valueUm={canvas.corner_radius_um ?? 0}
              minUm={0}
              onCommitUm={(corner_radius_um) => updateCanvas({ corner_radius_um })}
            />
            <MmNumberInput
              label={t("labelGapMm")}
              valueUm={canvas.gap_um ?? 0}
              minUm={0}
              onCommitUm={(gap_um) => updateCanvas({ gap_um })}
            />
          </div>

          <div className="mt-2 grid grid-cols-2 gap-2">
            <label htmlFor={mediaTypeId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">{t("labelMediaType")}</span>
              <select
                id={mediaTypeId}
                value={canvas.media_type}
                onChange={(e) => updateCanvas({ media_type: e.target.value as MediaType })}
                className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-1.5 text-xs text-[var(--text-primary)]"
              >
                {MEDIA_TYPES.map((media) => (
                  <option key={media} value={media}>
                    {media}
                  </option>
                ))}
              </select>
            </label>

            <label htmlFor={canvasOrientationId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">{t("labelRotation")}</span>
              <select
                id={canvasOrientationId}
                value={String(canvas.orientation ?? 0)}
                onChange={(e) =>
                  updateCanvas({
                    orientation: Number(e.target.value) as OrthogonalRotation,
                  })
                }
                className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-1.5 text-xs text-[var(--text-primary)]"
              >
                {ROTATIONS.map((deg) => (
                  <option key={deg} value={deg}>
                    {deg}°
                  </option>
                ))}
              </select>
            </label>
          </div>
        </div>
      </section>
    );
  }

  const bounds = getLayerBoundsUm(selectedLayer);
  const patchSelectedLayer = (updater: (layer: LabelLayer) => LabelLayer) => {
    updateLayer(selectedLayer.layer_id, updater);
  };

  return (
    <div className="flex flex-col gap-3">
      {/* Exact Millimeter Geometry */}
      <section className="flex flex-col gap-2">
        <div className="flex items-center justify-between">
          <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
            {t("sectionGeometry")}
          </h3>
          <span className="font-mono text-[11px] font-semibold text-[var(--text-primary)]">
            {selectedLayer.layer_id}
          </span>
        </div>

        <div className="rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
          {/* Compact readout preserved for live coordinate inspection */}
          <dl
            data-testid="inspector-layer-geometry"
            className="mb-2 grid grid-cols-4 gap-1 border-b border-[var(--border-subtle)] pb-1.5 font-mono text-[10px] text-[var(--text-muted)]"
          >
            <div>
              <dt className="sr-only">X</dt>
              <dd data-testid="inspector-x-mm">{formatUmToMmInput(bounds.x_um)} mm</dd>
            </div>
            <div>
              <dt className="sr-only">Y</dt>
              <dd data-testid="inspector-y-mm">{formatUmToMmInput(bounds.y_um)} mm</dd>
            </div>
            <div>
              <dt className="sr-only">W</dt>
              <dd data-testid="inspector-w-mm">{formatUmToMmInput(bounds.width_um)} mm</dd>
            </div>
            <div>
              <dt className="sr-only">H</dt>
              <dd data-testid="inspector-h-mm">{formatUmToMmInput(bounds.height_um)} mm</dd>
            </div>
          </dl>

          {selectedLayer.type === "line" ? (
            <div className="grid grid-cols-2 items-end gap-2">
              <MmNumberInput
                label={t("labelX1Mm")}
                valueUm={selectedLayer.x1_um}
                onCommitUm={(x1_um) =>
                  patchSelectedLayer((l) => (l.type === "line" ? { ...l, x1_um } : l))
                }
              />
              <MmNumberInput
                label={t("labelY1Mm")}
                valueUm={selectedLayer.y1_um}
                onCommitUm={(y1_um) =>
                  patchSelectedLayer((l) => (l.type === "line" ? { ...l, y1_um } : l))
                }
              />
              <MmNumberInput
                label={t("labelX2Mm")}
                valueUm={selectedLayer.x2_um}
                onCommitUm={(x2_um) =>
                  patchSelectedLayer((l) => (l.type === "line" ? { ...l, x2_um } : l))
                }
              />
              <MmNumberInput
                label={t("labelY2Mm")}
                valueUm={selectedLayer.y2_um}
                onCommitUm={(y2_um) =>
                  patchSelectedLayer((l) => (l.type === "line" ? { ...l, y2_um } : l))
                }
              />
              <MmNumberInput
                label={t("labelStrokeMm")}
                valueUm={selectedLayer.stroke_um}
                minUm={100}
                onCommitUm={(stroke_um) =>
                  patchSelectedLayer((l) => (l.type === "line" ? { ...l, stroke_um } : l))
                }
              />
            </div>
          ) : (
            <div className="grid grid-cols-2 items-end gap-2">
              <MmNumberInput
                label={t("labelXMm")}
                valueUm={selectedLayer.x_um}
                testId="inspector-input-x-mm"
                onCommitUm={(x_um) =>
                  patchSelectedLayer((l) => (l.type !== "line" ? { ...l, x_um } : l))
                }
              />
              <MmNumberInput
                label={t("labelYMm")}
                valueUm={selectedLayer.y_um}
                testId="inspector-input-y-mm"
                onCommitUm={(y_um) =>
                  patchSelectedLayer((l) => (l.type !== "line" ? { ...l, y_um } : l))
                }
              />
              <MmNumberInput
                label={t("labelWidthMm")}
                valueUm={selectedLayer.width_um}
                minUm={1_000}
                testId="inspector-input-w-mm"
                onCommitUm={(width_um) =>
                  patchSelectedLayer((l) => (l.type !== "line" ? { ...l, width_um } : l))
                }
              />
              <MmNumberInput
                label={t("labelHeightMm")}
                valueUm={selectedLayer.height_um}
                minUm={1_000}
                testId="inspector-input-h-mm"
                onCommitUm={(height_um) =>
                  patchSelectedLayer((l) => (l.type !== "line" ? { ...l, height_um } : l))
                }
              />
            </div>
          )}

          {(selectedLayer.type === "rich_text" ||
            selectedLayer.type === "barcode_1d" ||
            selectedLayer.type === "barcode_2d" ||
            selectedLayer.type === "monochrome_graphic") && (
            <label htmlFor={rotationId} className="mt-2 flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">{t("labelRotation")}</span>
              <select
                id={rotationId}
                value={String(selectedLayer.rotation ?? 0)}
                onChange={(e) => {
                  const rotation = Number(e.target.value) as OrthogonalRotation;
                  patchSelectedLayer((l) => {
                    if (
                      l.type === "rich_text" ||
                      l.type === "barcode_1d" ||
                      l.type === "barcode_2d" ||
                      l.type === "monochrome_graphic"
                    ) {
                      return { ...l, rotation };
                    }
                    return l;
                  });
                }}
                className="font-mono h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
              >
                {ROTATIONS.map((deg) => (
                  <option key={deg} value={deg}>
                    {deg}°
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
      </section>

      {/* Rich Text Typography */}
      {selectedLayer.type === "rich_text" && (
        <section className="flex flex-col gap-2">
          <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
            {t("sectionTypography")}
          </h3>
          <div className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
            <label htmlFor={fontFamilyId} className="flex flex-col gap-1">
              <span className="text-[11px] text-[var(--text-muted)]">{t("labelFontFamily")}</span>
              <select
                id={fontFamilyId}
                value={selectedLayer.font_family}
                onChange={(e) =>
                  patchSelectedLayer((l) =>
                    l.type === "rich_text" ? { ...l, font_family: e.target.value } : l,
                  )
                }
                className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
              >
                {EMBEDDED_FONTS.map((font) => (
                  <option key={font} value={font}>
                    {font}
                  </option>
                ))}
              </select>
            </label>

            <div className="grid grid-cols-2 items-end gap-2">
              <MmNumberInput
                label={t("labelFontSizeMm")}
                valueUm={selectedLayer.font_size_um}
                minUm={400}
                stepMm="0.1"
                testId="inspector-input-font-size-mm"
                onCommitUm={(font_size_um) =>
                  patchSelectedLayer((l) =>
                    l.type === "rich_text" ? { ...l, font_size_um } : l,
                  )
                }
              />

              <label htmlFor={alignId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("labelAlignment")}
                </span>
                <select
                  id={alignId}
                  value={selectedLayer.align ?? "left"}
                  onChange={(e) =>
                    patchSelectedLayer((l) =>
                      l.type === "rich_text"
                        ? { ...l, align: e.target.value as NonNullable<RichTextLayer["align"]> }
                        : l,
                    )
                  }
                  className="h-7 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                >
                  {TEXT_ALIGNMENTS.map((align) => (
                    <option key={align} value={align}>
                      {align}
                    </option>
                  ))}
                </select>
              </label>
            </div>

            <div className="flex flex-col gap-1">
              <div className="flex items-center justify-between">
                <label htmlFor={textExprId} className="text-[11px] text-[var(--text-muted)]">
                  {t("labelTextExpr")}
                </label>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={onOpenFormulaWizard}
                  className="h-6 px-1.5 text-[11px]"
                >
                  <Calculator className="h-3 w-3" strokeWidth={1.75} />
                  {t("openFormulaWizard")}
                </Button>
              </div>
              <input
                id={textExprId}
                type="text"
                value={selectedLayer.text_expr}
                onChange={(e) =>
                  patchSelectedLayer((l) =>
                    l.type === "rich_text" ? { ...l, text_expr: e.target.value } : l,
                  )
                }
                className="font-mono h-7 w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
              />
            </div>
          </div>
        </section>
      )}

      {/* Barcode 1D & 2D */}
      {(selectedLayer.type === "barcode_1d" || selectedLayer.type === "barcode_2d") && (
        <section className="flex flex-col gap-2">
          <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
            {t("sectionBarcode")}
          </h3>
          <div className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
            <div className="grid grid-cols-2 items-end gap-2">
              <MmNumberInput
                label={t("labelModuleWidthMm")}
                valueUm={selectedLayer.target_module_um}
                minUm={100}
                stepMm="0.025"
                testId="inspector-input-module-width-mm"
                onCommitUm={(target_module_um) =>
                  patchSelectedLayer((l) =>
                    l.type === "barcode_1d" || l.type === "barcode_2d"
                      ? { ...l, target_module_um }
                      : l,
                  )
                }
              />

              <label htmlFor={quietZoneId} className="flex flex-col gap-1">
                <span className="text-[11px] text-[var(--text-muted)]">
                  {t("labelQuietZoneModules")}
                </span>
                <input
                  id={quietZoneId}
                  type="number"
                  min={1}
                  max={30}
                  value={selectedLayer.quiet_zone_modules}
                  onChange={(e) => {
                    const parsed = Number.parseInt(e.target.value, 10);
                    if (!Number.isNaN(parsed) && parsed >= 1) {
                      patchSelectedLayer((l) =>
                        l.type === "barcode_1d" || l.type === "barcode_2d"
                          ? { ...l, quiet_zone_modules: parsed }
                          : l,
                      );
                    }
                  }}
                  className="font-mono h-7 w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                />
              </label>
            </div>

            {selectedLayer.type === "barcode_1d" && (
              <label htmlFor={showHriId} className="flex items-center gap-2 text-xs">
                <input
                  id={showHriId}
                  type="checkbox"
                  checked={selectedLayer.show_human_readable ?? true}
                  onChange={(e) =>
                    patchSelectedLayer((l) =>
                      l.type === "barcode_1d"
                        ? { ...l, show_human_readable: e.target.checked }
                        : l,
                    )
                  }
                />
                <span>{t("labelShowHri")}</span>
              </label>
            )}

            {selectedLayer.type === "barcode_2d" &&
              selectedLayer.symbology === "gs1_digital_link_qr" && (
                <label htmlFor={digitalLinkId} className="flex flex-col gap-1">
                  <span className="text-[11px] text-[var(--text-muted)]">
                    {t("labelDigitalLinkDomain")}
                  </span>
                  <input
                    id={digitalLinkId}
                    type="text"
                    value={selectedLayer.digital_link_domain ?? ""}
                    onChange={(e) =>
                      patchSelectedLayer((l) =>
                        l.type === "barcode_2d"
                          ? { ...l, digital_link_domain: e.target.value }
                          : l,
                      )
                    }
                    className="font-mono h-7 w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 text-xs text-[var(--text-primary)]"
                  />
                </label>
              )}
          </div>
        </section>
      )}

      {/* Shape Box */}
      {selectedLayer.type === "shape_box" && (
        <section className="flex flex-col gap-2">
          <h3 className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
            {t("sectionShape")}
          </h3>
          <div className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-2.5">
            <div className="grid grid-cols-2 items-end gap-2">
              <MmNumberInput
                label={t("labelStrokeMm")}
                valueUm={selectedLayer.stroke_um}
                minUm={100}
                onCommitUm={(stroke_um) =>
                  patchSelectedLayer((l) =>
                    l.type === "shape_box" ? { ...l, stroke_um } : l,
                  )
                }
              />
              <MmNumberInput
                label={t("labelCornerRadiusMm")}
                valueUm={selectedLayer.corner_radius_um ?? 0}
                minUm={0}
                onCommitUm={(corner_radius_um) =>
                  patchSelectedLayer((l) =>
                    l.type === "shape_box" ? { ...l, corner_radius_um } : l,
                  )
                }
              />
            </div>

            <label htmlFor={filledId} className="flex items-center gap-2 text-xs">
              <input
                id={filledId}
                type="checkbox"
                checked={selectedLayer.filled ?? false}
                onChange={(e) =>
                  patchSelectedLayer((l) =>
                    l.type === "shape_box" ? { ...l, filled: e.target.checked } : l,
                  )
                }
              />
              <span>{t("labelFilled")}</span>
            </label>
          </div>
        </section>
      )}
    </div>
  );
}
