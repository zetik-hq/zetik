import "@testing-library/jest-dom/vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LabelDocument, PreviewFrameResult, WasmClient } from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { I18nProvider } from "@zetik/ui";
import { FourEyesComparator } from "./FourEyesComparator.js";
import type { ComplianceChange } from "./classify.js";

const title = {
  type: "rich_text",
  layer_id: "title",
  x_um: 1_000,
  y_um: 2_000,
  width_um: 20_000,
  height_um: 4_000,
  font_family: "Inter",
  font_size_um: 2_000,
  text_expr: '"Milk"',
};

const allergens = {
  type: "rich_text",
  layer_id: "inco_ingredients",
  x_um: 1_000,
  y_um: 8_000,
  width_um: 40_000,
  height_um: 10_000,
  font_family: "Inter",
  font_size_um: 1_500,
  text_expr: "ingredients",
  inco_formatter: { language: "fr", emphasis: "bold" },
};

const dlc = {
  type: "rich_text",
  layer_id: "dlc_text",
  x_um: 1_000,
  y_um: 20_000,
  width_um: 20_000,
  height_um: 3_000,
  font_family: "Inter",
  font_size_um: 2_000,
  text_expr: "dlc",
};

function doc(layers: unknown[], computed: Record<string, string> = { dlc: "add_days(prod_date, 14)" }): string {
  const value = {
    ir_version: "1.1",
    id: "0195f2c0-7a1b-7000-8000-000000000135",
    canvas: {
      width_um: 50_000,
      height_um: 30_000,
      corner_radius_um: 0,
      gap_um: 3_000,
      media_type: "direct_thermal",
      orientation: 0,
    },
    computed,
    layers,
  };
  return JSON.stringify(value as unknown as LabelDocument);
}

const BEFORE = doc([title, allergens, dlc]);

afterEach(() => {
  vi.restoreAllMocks();
});

function deltaRows() {
  return within(screen.getByTestId("structural-delta-panel")).queryAllByTestId("delta-row");
}

describe("FourEyesComparator", () => {
  it("outlines a 100 um shift at 203 dpi and lists it in the structural delta panel", async () => {
    const after = doc([{ ...title, x_um: 1_100 }, allergens, dlc]);
    render(<FourEyesComparator client={createFakeWasmClient()} beforeDocJson={BEFORE} afterDocJson={after} dpi={203} />);

    await waitFor(() => expect(deltaRows()).toHaveLength(1));
    const row = deltaRows()[0] as HTMLElement;
    expect(row).toHaveAttribute("data-category", "geometry");
    expect(row).toHaveTextContent("layers.title.x_um");
    expect(row).toHaveTextContent("1000");
    expect(row).toHaveTextContent("1100");

    const outlines = screen
      .getAllByTestId("diff-highlight")
      .filter((el) => el.getAttribute("data-path") === "layers.title.x_um");
    // One outline per pane in side-by-side mode.
    expect(outlines).toHaveLength(2);
    expect(outlines[0]).toHaveAttribute("data-source", "structural");
    expect(outlines[0]?.style.width).not.toBe("0%");
  });

  it("flags a one-character edit, an allergen emphasis change and a formula change", async () => {
    const after = doc(
      [
        { ...title, text_expr: '"Mild"' },
        { ...allergens, inco_formatter: { language: "fr", emphasis: "uppercase" } },
        dlc,
      ],
      { dlc: "add_days(prod_date, 15)" },
    );
    render(<FourEyesComparator client={createFakeWasmClient()} beforeDocJson={BEFORE} afterDocJson={after} />);

    await waitFor(() => expect(deltaRows()).toHaveLength(3));
    expect(deltaRows().map((row) => row.getAttribute("data-category"))).toEqual([
      "formula",
      "allergen_emphasis",
      "text",
    ]);
    const paths = screen.getAllByTestId("diff-highlight").map((el) => el.getAttribute("data-path"));
    expect(paths).toEqual(
      expect.arrayContaining([
        "computed.dlc",
        "layers.inco_ingredients.inco_formatter",
        "layers.title.text_expr",
      ]),
    );
  });

  it("renders before and after frames one after the other on the latest-wins preview channel", async () => {
    const client = createFakeWasmClient();
    const renderPreview = vi.spyOn(client, "renderPreview");
    render(<FourEyesComparator client={client} beforeDocJson={BEFORE} afterDocJson={BEFORE} />);

    await waitFor(() => expect(screen.getByTestId("comparator-status")).toHaveAttribute("data-state", "ready"));
    expect(renderPreview).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId("comparator-identical")).toBeVisible();
    expect(deltaRows()).toHaveLength(0);
  });

  it("renders both revisions with the caller's reference date and holiday calendar", async () => {
    const client = createFakeWasmClient();
    const renderPreview = vi.spyOn(client, "renderPreview");
    render(
      <FourEyesComparator
        client={client}
        beforeDocJson={BEFORE}
        afterDocJson={BEFORE}
        dpi={203}
        referenceDate="2026-12-11"
        holidayCountry="FR"
      />,
    );

    await waitFor(() => expect(screen.getByTestId("comparator-status")).toHaveAttribute("data-state", "ready"));
    for (const call of renderPreview.mock.calls) {
      expect(call[2]).toEqual({ dpi: 203, reference_date: "2026-12-11", holiday_country: "FR" });
    }
  });

  it("outlines pixel-only differences such as a SpotRed ink swap", async () => {
    const base = createFakeWasmClient();
    const frame = (red: boolean): PreviewFrameResult => {
      const rgba = new Uint8ClampedArray(64 * 32 * 4).fill(255);
      rgba.set(red ? [0xd6, 0x28, 0x28, 255] : [0, 0, 0, 255], (5 * 64 + 7) * 4);
      return { widthDots: 64, heightDots: 32, pageCount: 1, rgba, overlays: [] };
    };
    let calls = 0;
    const client: WasmClient = {
      ...base,
      renderPreview: () => Promise.resolve(frame(calls++ > 0)),
    };
    render(<FourEyesComparator client={client} beforeDocJson={BEFORE} afterDocJson={BEFORE} />);

    await waitFor(() =>
      expect(
        screen.getAllByTestId("diff-highlight").filter((el) => el.getAttribute("data-source") === "pixel"),
      ).toHaveLength(2),
    );
    expect(screen.getByTestId("comparator-pixel-count")).toHaveTextContent("1");
  });

  it("uses externally supplied Hub changes without diffing locally", async () => {
    const client = createFakeWasmClient();
    const structuralDiff = vi.spyOn(client, "structuralDiff");
    const changes: ComplianceChange[] = [
      {
        category: "gs1_binding",
        section: "layers",
        kind: "modified",
        path: "layers.gs1.gs1_elements.0.ai",
        layer_id: "gs1",
        before: "10",
        after: "21",
        bounding_box: { x_um: 0, y_um: 0, width_um: 10_000, height_um: 10_000 },
      },
    ];
    render(
      <FourEyesComparator client={client} beforeDocJson={BEFORE} afterDocJson={BEFORE} changes={changes} />,
    );

    await waitFor(() => expect(deltaRows()).toHaveLength(1));
    expect(deltaRows()[0]).toHaveAttribute("data-category", "gs1_binding");
    expect(structuralDiff).not.toHaveBeenCalled();
  });

  it("switches between synchronized side-by-side, overlay and curtain views", async () => {
    const user = userEvent.setup();
    const after = doc([{ ...title, x_um: 1_100 }, allergens, dlc]);
    render(<FourEyesComparator client={createFakeWasmClient()} beforeDocJson={BEFORE} afterDocJson={after} />);
    await waitFor(() => expect(deltaRows()).toHaveLength(1));

    // Side-by-side panes share zoom and scroll.
    const beforePane = screen.getByTestId("comparator-pane-before");
    const afterPane = screen.getByTestId("comparator-pane-after");
    beforePane.scrollTop = 40;
    beforePane.scrollLeft = 25;
    fireEvent.scroll(beforePane);
    expect(afterPane.scrollTop).toBe(40);
    expect(afterPane.scrollLeft).toBe(25);

    await user.click(screen.getByRole("button", { name: "Zoom in" }));
    const zoomed = screen.getAllByTestId("comparator-frame").map((el) => el.style.width);
    expect(new Set(zoomed).size).toBe(1);
    expect(screen.getByTestId("comparator-zoom")).toHaveTextContent("150%");

    await user.click(screen.getByRole("button", { name: "Overlay" }));
    expect(screen.getByRole("button", { name: "Overlay" })).toHaveAttribute("aria-pressed", "true");
    const opacity = screen.getByLabelText("After opacity");
    fireEvent.change(opacity, { target: { value: "30" } });
    expect(screen.getByTestId("comparator-after-layer").style.opacity).toBe("0.3");

    await user.click(screen.getByRole("button", { name: "Curtain" }));
    const curtain = screen.getByLabelText("Curtain position");
    fireEvent.change(curtain, { target: { value: "25" } });
    expect(screen.getByTestId("comparator-after-layer").style.clipPath).toBe("inset(0 0 0 25%)");
    // Outlines stay drawn over the merged view.
    expect(screen.getAllByTestId("diff-highlight").length).toBeGreaterThan(0);
  });

  it("selecting a delta row emphasizes its outline", async () => {
    const user = userEvent.setup();
    const after = doc([{ ...title, x_um: 1_100 }, allergens, dlc]);
    render(<FourEyesComparator client={createFakeWasmClient()} beforeDocJson={BEFORE} afterDocJson={after} />);
    await waitFor(() => expect(deltaRows()).toHaveLength(1));

    await user.click(deltaRows()[0] as HTMLElement);
    for (const outline of screen.getAllByTestId("diff-highlight")) {
      expect(outline).toHaveAttribute("data-active", "true");
    }
  });

  it("speaks French under a French I18nProvider and never touches the network", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    render(
      <I18nProvider initialLocale="fr">
        <FourEyesComparator client={createFakeWasmClient()} beforeDocJson={BEFORE} afterDocJson={BEFORE} />
      </I18nProvider>,
    );
    await waitFor(() => expect(screen.getByTestId("comparator-status")).toHaveAttribute("data-state", "ready"));
    expect(screen.getByRole("button", { name: "Côte à côte" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Rideau" })).toBeVisible();
    await act(async () => {
      await Promise.resolve();
    });
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("reports an invalid document instead of throwing", async () => {
    render(<FourEyesComparator client={createFakeWasmClient()} beforeDocJson="{" afterDocJson={BEFORE} />);
    await waitFor(() => expect(screen.getByTestId("comparator-status")).toHaveAttribute("data-state", "error"));
  });
});
