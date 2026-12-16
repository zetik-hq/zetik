import "@testing-library/jest-dom/vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import {
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  type LabelDocument,
} from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { StudioApp } from "./App.js";
import { createStudioStore } from "./store/studio-store.js";

/** Sample document carrying an SGTIN-96 RFID block for the GS1 TDS 2.3 reference GTIN. */
function sgtinDocument(verifyAfterWrite: boolean): LabelDocument {
  const doc = structuredClone(SAMPLE_LABEL_DOCUMENT);
  return {
    ...doc,
    variables: { ...doc.variables, rfid_serial: { type: "string", max_length: 12 } },
    rfid: {
      scheme: "sgtin_96",
      gs1_company_prefix: "0614141",
      serial_expr: "rfid_serial",
      verify_after_write: verifyAfterWrite,
    },
  };
}

async function openExportDialog(verifyAfterWrite: boolean) {
  const store = createStudioStore({
    document: sgtinDocument(verifyAfterWrite),
    sampleData: { ...SAMPLE_LABEL_DATA, gtin: "80614141123458", rfid_serial: "6789" },
  });
  render(
    <StudioApp
      wasmClient={createFakeWasmClient()}
      store={store}
      initialLocale="en"
      initialTheme="light"
    />,
  );
  const user = userEvent.setup();
  await waitFor(() => {
    expect(screen.getByTestId("rfid-epc-hex")).toHaveTextContent(/^[0-9A-F]{24}$/);
  });
  expect(screen.getByTestId("studio-export-button")).toBeEnabled();
  await user.click(screen.getByTestId("studio-export-button"));
  expect(screen.getByTestId("studio-export-dialog")).toBeInTheDocument();
  return user;
}

describe("@zetik/studio RFID export target warnings (#84)", () => {
  it("warns that PDF/A-2b ignores the RFID config", async () => {
    const user = await openExportDialog(false);
    expect(screen.queryByTestId("export-rfid-warning")).not.toBeInTheDocument();

    await user.selectOptions(screen.getByTestId("export-target-select"), "pdf_a2b");
    expect(screen.getByTestId("export-rfid-warning")).toHaveTextContent(
      /PDF\/A-2b has no RFID encoder/,
    );
  });

  it("warns that TSPL2, SBPL and DPL cannot verify after write", async () => {
    const user = await openExportDialog(true);
    expect(screen.queryByTestId("export-rfid-warning")).not.toBeInTheDocument();

    for (const target of ["tspl2", "sbpl", "dpl"]) {
      await user.selectOptions(screen.getByTestId("export-target-select"), target);
      expect(screen.getByTestId("export-rfid-warning")).toHaveTextContent(
        /cannot read the tag back/,
      );
    }
  });
});
