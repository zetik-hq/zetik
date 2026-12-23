import "@testing-library/jest-dom/vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { ImageDecodeError, type DecodedSymbol } from "@zetik/wasm-client/decode";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { createFakeImageDecodeClient } from "@zetik/wasm-client/testing/decode";
import { WebPortalApp } from "../App.js";

const GS1_128: DecodedSymbol = {
  symbology: "gs1_128",
  payload: "010950600013435210LOT42\x1d21SER7",
  bounds: null,
};
const EAN_13: DecodedSymbol = { symbology: "ean13", payload: "5901234123457", bounds: null };
const WEBSITE: DecodedSymbol = {
  symbology: "qr_code",
  payload: "https://example.com/",
  bounds: null,
};

/** Smallest file that the intake accepts as a PNG image: signature and IHDR size. */
function pngFile(name: string, side = 100): File {
  const bytes = new Uint8Array(33);
  bytes.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52]);
  const view = new DataView(bytes.buffer);
  view.setUint32(16, side);
  view.setUint32(20, side);
  return new File([bytes], name, { type: "image/png" });
}

function renderChecker(
  respond: (image: Blob) => DecodedSymbol[] | Promise<DecodedSymbol[]>,
  locale: "en" | "fr" = "en",
): void {
  render(
    <WebPortalApp
      wasmClient={createFakeWasmClient()}
      imageDecoder={createFakeImageDecodeClient(respond)}
      initialPath={locale === "fr" ? "/fr/checker" : "/checker"}
      initialLocale={locale}
      referenceDate="2026-04-01"
    />,
  );
}

function pickImage(file: File): void {
  fireEvent.change(screen.getByTestId("checker-image-input"), { target: { files: [file] } });
}

async function openImageTab(): Promise<void> {
  await userEvent.setup().click(screen.getByRole("tab", { name: "Image" }));
}

describe("/checker Image tab", () => {
  beforeEach(() => {
    window.history.replaceState(null, "", "/");
  });

  it("offers a PNG, JPEG, and WebP picker in place of the text input", async () => {
    renderChecker(() => []);
    await openImageTab();

    expect(screen.getByRole("tab", { name: "Image" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tabpanel")).toHaveAccessibleName("Image");
    expect(screen.getByTestId("checker-image-input")).toHaveAttribute(
      "accept",
      "image/png,image/jpeg,image/webp",
    );
    expect(screen.queryByTestId("checker-input-textarea")).not.toBeInTheDocument();
  });

  it("audits the GS1 symbol first and lets the user audit another one", async () => {
    renderChecker(() => [WEBSITE, EAN_13, GS1_128]);
    await openImageTab();
    pickImage(pngFile("carton.png"));

    const picker = await screen.findByRole("group", { name: "Barcode to audit" });
    expect(within(picker).getAllByRole("radio")).toHaveLength(3);
    expect(within(picker).getByRole("radio", { name: /GS1-128/ })).toBeChecked();
    expect(picker).toHaveTextContent("010950600013435210LOT42<GS>21SER7");
    expect(screen.getByRole("status")).toHaveTextContent("3 barcode(s) read in carton.png");
    await waitFor(() =>
      expect(screen.getByTestId("detected-format-badge")).toHaveTextContent("IMAGE"),
    );
    expect(screen.getAllByText("LOT42").length).toBeGreaterThan(0);

    await userEvent.setup().click(within(picker).getByRole("radio", { name: /EAN-13/ }));
    await waitFor(() => expect(screen.getAllByText("05901234123457").length).toBeGreaterThan(0));
    expect(screen.queryByText("LOT42")).not.toBeInTheDocument();
    expect(screen.getByTestId("studio-handoff-button")).toBeInTheDocument();
  });

  it.each([
    { locale: "en", name: "GS1-128", symbol: GS1_128, syntax: "Compliant", sunrise: "Not ready for 2D" },
    { locale: "en", name: "EAN-13", symbol: EAN_13, syntax: "Compliant", sunrise: "Not ready for 2D" },
    { locale: "fr", name: "GS1-128", symbol: GS1_128, syntax: "Conforme", sunrise: "Non prêt pour le 2D" },
    { locale: "fr", name: "EAN-13", symbol: EAN_13, syntax: "Conforme", sunrise: "Non prêt pour le 2D" },
  ] as const)(
    "passes the syntax of a valid $name and reports Sunrise 2027 separately ($locale)",
    async ({ locale, symbol, syntax, sunrise }) => {
      renderChecker(() => [symbol], locale);
      await openImageTab();
      pickImage(pngFile("carton.png"));

      expect(await screen.findByTestId("portal-gs1-status")).toHaveTextContent(
        new RegExp(`^${syntax}$`),
      );
      expect(screen.getByTestId("sunrise-status")).toHaveTextContent(new RegExp(`^${sunrise}$`));
      expect(screen.getByTestId("sunrise-violations")).toHaveTextContent(
        /requires an uncompressed HTTPS GS1 Digital Link URI/,
      );
    },
  );

  it("states what the image cannot establish about the selected symbol", async () => {
    renderChecker(() => [{ symbology: "upc_a", payload: "036000291452", bounds: null }]);
    await openImageTab();
    pickImage(pngFile("shelf.png"));

    expect(await screen.findByText(/An image cannot tell them apart/)).toBeInTheDocument();
    expect(screen.getByText(/does not measure the print quality/)).toBeInTheDocument();
  });

  it("shows a busy state without old results, and drops the image that was replaced", async () => {
    let finishFirst: (symbols: DecodedSymbol[]) => void = () => {};
    renderChecker((image) =>
      (image as File).name === "first.png"
        ? new Promise((resolve) => {
            finishFirst = resolve;
          })
        : [EAN_13],
    );
    await screen.findByTestId("detected-format-badge");
    await openImageTab();
    pickImage(pngFile("first.png"));

    expect(await screen.findByText("Reading the barcodes in the image...")).toBeInTheDocument();
    expect(screen.queryByTestId("studio-handoff-button")).not.toBeInTheDocument();

    pickImage(pngFile("second.png"));
    expect(await screen.findByText(/read in second\.png/)).toBeInTheDocument();
    finishFirst([GS1_128]);
    await waitFor(() => expect(screen.getAllByText("05901234123457").length).toBeGreaterThan(0));
    expect(screen.queryByText(/first\.png/)).not.toBeInTheDocument();
    expect(screen.queryByText("LOT42")).not.toBeInTheDocument();
  });

  it("drops the image when the user audits text instead", async () => {
    let finishDecode: ((symbols: DecodedSymbol[]) => void) | undefined;
    renderChecker(
      () =>
        new Promise((resolve) => {
          finishDecode = resolve;
        }),
    );
    await openImageTab();
    pickImage(pngFile("slow.png"));
    await screen.findByText("Reading the barcodes in the image...");
    await waitFor(() => expect(finishDecode).toBeDefined());

    const user = userEvent.setup();
    await user.click(screen.getByTestId("checker-mode-gs1"));
    await user.click(screen.getByTestId("checker-run-button"));
    expect(await screen.findByTestId("studio-handoff-button")).toBeInTheDocument();
    expect(screen.getByRole("status")).toBeEmptyDOMElement();

    // The decoder answers after the text audit: the text result must stay.
    await act(async () => finishDecode?.([EAN_13]));
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
    expect(screen.getByTestId("studio-handoff-button")).toBeInTheDocument();
    expect(screen.queryByText("05901234123457")).not.toBeInTheDocument();
  });

  it("explains how to continue when no barcode is found", async () => {
    renderChecker(() => []);
    await openImageTab();
    pickImage(pngFile("cat.png"));

    const status = screen.getByRole("status");
    await waitFor(() =>
      expect(status).toHaveTextContent("No barcode could be read in this image."),
    );
    expect(status).toHaveTextContent("drop the .zpl file");
    expect(screen.queryByTestId("studio-handoff-button")).not.toBeInTheDocument();
  });

  it("explains in French why an image is refused", async () => {
    renderChecker(() => {
      throw new ImageDecodeError("unreadable");
    }, "fr");
    await openImageTab();
    const status = screen.getByRole("status");

    pickImage(new File([new Uint8Array(10 * 1024 * 1024 + 1)], "big.png", { type: "image/png" }));
    await waitFor(() => expect(status).toHaveTextContent("Ce fichier dépasse 10 Mio."));

    pickImage(pngFile("wide.png", 8_001));
    await waitFor(() => expect(status).toHaveTextContent("Cette image dépasse 64 mégapixels."));

    pickImage(new File(["GIF89a"], "old.gif", { type: "image/gif" }));
    await waitFor(() =>
      expect(status).toHaveTextContent("Ce fichier n'est pas une image PNG, JPEG ou WebP."),
    );

    pickImage(pngFile("broken.png"));
    await waitFor(() =>
      expect(status).toHaveTextContent("Ce fichier image est endommagé ou incomplet."),
    );
    expect(status).toHaveTextContent("saisir la chaîne GS1");
  });

  it.each([
    ["en", "The barcode reader could not be loaded. Check your connection", /photo/i],
    ["fr", "Le lecteur de codes-barres n'a pas pu être chargé. Vérifiez votre connexion", /photo/i],
  ] as const)(
    "asks for a new try, not a better photo, when the decoder does not load (%s)",
    async (locale, advice, photoAdvice) => {
      renderChecker(() => {
        throw new ImageDecodeError("decoder_unavailable");
      }, locale);
      await openImageTab();
      pickImage(pngFile("label.png"));

      const status = screen.getByRole("status");
      await waitFor(() => expect(status).toHaveTextContent(advice));
      expect(status).not.toHaveTextContent(photoAdvice);
    },
  );

  it("keeps the image when a print file picked before it finishes loading later", async () => {
    renderChecker(() => [GS1_128]);
    let finishRead: (text: string) => void = () => {};
    const slowFile = new File([], "slow.zpl");
    slowFile.text = () =>
      new Promise((resolve) => {
        finishRead = resolve;
      });
    const tabPanel = screen.getByRole("tabpanel");
    fireEvent.drop(tabPanel, { dataTransfer: { files: [slowFile] } });
    fireEvent.drop(tabPanel, { dataTransfer: { files: [pngFile("later.png")] } });
    expect(await screen.findByText(/read in later\.png/)).toBeInTheDocument();

    await act(async () => finishRead("^XA^FO10,10^BCN^FD>;>80109506000134352^FS^XZ"));
    expect(screen.getByTestId("checker-mode-image")).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText(/read in later\.png/)).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByTestId("detected-format-badge")).toHaveTextContent("IMAGE"),
    );
  });

  it("keeps the print file picked while an image is still being read", async () => {
    let finishDecode: ((symbols: DecodedSymbol[]) => void) | undefined;
    renderChecker(
      () =>
        new Promise((resolve) => {
          finishDecode = resolve;
        }),
    );
    let finishRead: (text: string) => void = () => {};
    const printFile = new File([], "label.zpl");
    printFile.text = () =>
      new Promise((resolve) => {
        finishRead = resolve;
      });
    const tabPanel = screen.getByRole("tabpanel");
    fireEvent.drop(tabPanel, { dataTransfer: { files: [pngFile("slow.png")] } });
    await waitFor(() => expect(finishDecode).toBeDefined());
    fireEvent.drop(tabPanel, { dataTransfer: { files: [printFile] } });

    // The image answers while the print file is still loading.
    await act(async () => finishDecode?.([EAN_13]));
    await act(async () => finishRead("^XA^FO10,10^BCN^FD>;>80109506000134352^FS^XZ"));
    await waitFor(() =>
      expect(screen.getByTestId("detected-format-badge")).toHaveTextContent("ZPL"),
    );
    expect(screen.getByTestId("checker-mode-file")).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
  });

  it("opens the Image tab for a dropped image and keeps print files in the file tab", async () => {
    renderChecker(() => [GS1_128]);
    fireEvent.drop(screen.getByRole("tabpanel"), {
      dataTransfer: { files: [pngFile("dropped.png")] },
    });
    expect(await screen.findByText(/read in dropped\.png/)).toBeInTheDocument();
    expect(screen.getByTestId("checker-mode-image")).toHaveAttribute("aria-selected", "true");

    fireEvent.drop(screen.getByRole("tabpanel"), {
      dataTransfer: { files: [new File(["^XA^FO10,10^BCN^FD>;>80109506000134352^FS^XZ"], "a.zpl")] },
    });
    await waitFor(() =>
      expect(screen.getByTestId("checker-mode-file")).toHaveAttribute("aria-selected", "true"),
    );
    await waitFor(() =>
      expect(screen.getByTestId("detected-format-badge")).toHaveTextContent("ZPL"),
    );
  });

  it("reads an image pasted anywhere on the page, but leaves pasted text to the text field", async () => {
    renderChecker(() => [GS1_128]);
    const files = [pngFile("clipboard.png")];

    fireEvent.paste(screen.getByTestId("checker-input-textarea"), {
      clipboardData: { files, types: ["text/plain", "Files"] },
    });
    expect(screen.getByTestId("checker-mode-gs1")).toHaveAttribute("aria-selected", "true");

    fireEvent.paste(document.body, { clipboardData: { files, types: ["Files"] } });
    expect(await screen.findByText(/read in clipboard\.png/)).toBeInTheDocument();
  });
});
