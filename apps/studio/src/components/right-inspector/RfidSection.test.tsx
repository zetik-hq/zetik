import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import {
  SAMPLE_LABEL_DATA,
  SAMPLE_LABEL_DOCUMENT,
  type LabelDocument,
} from "@zetik/wasm-client";
import { StudioApp } from "../../App.js";
import { createStudioStore } from "../../store/studio-store.js";

/** Sample document carrying an SGTIN-96 RFID block for the GS1 TDS 2.3 reference GTIN. */
function sgtinDocument(): LabelDocument {
  const doc = structuredClone(SAMPLE_LABEL_DOCUMENT);
  return {
    ...doc,
    variables: { ...doc.variables, rfid_serial: { type: "string", max_length: 12 } },
    rfid: {
      scheme: "sgtin_96",
      gs1_company_prefix: "0614141",
      serial_expr: "rfid_serial",
      verify_after_write: true,
      void_pattern_on_fail: true,
    },
  };
}

function renderStudio() {
  const store = createStudioStore({
    document: sgtinDocument(),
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
  return store;
}

describe("@zetik/studio RFID panel (#79)", () => {
  it("previews the SGTIN-96 EPC hex and pure identity URI live as the filter value changes", async () => {
    const user = userEvent.setup();
    const store = renderStudio();

    await waitFor(() => {
      expect(screen.getByTestId("rfid-epc-pure-uri")).toHaveTextContent(
        "urn:epc:id:sgtin:0614141.812345.6789",
      );
    });

    await user.selectOptions(screen.getByLabelText("Filter value"), "3");

    await waitFor(() => {
      expect(screen.getByTestId("rfid-epc-hex")).toHaveTextContent("3074257BF7194E4000001A85");
    });
    expect(store.getState().document.rfid?.filter_value).toBe(3);
    expect(store.getState().document.ir_version).toBe("1.1");
    expect(screen.getByTestId("studio-export-button")).toBeEnabled();
  });

  it("locks the EPC bank on demand and drops the flag again when unchecked (#85)", async () => {
    const user = userEvent.setup();
    const store = renderStudio();

    const toggle = screen.getByRole("checkbox", { name: "Lock EPC bank" });
    expect(toggle).not.toBeChecked();
    expect(store.getState().document.ir_version).toBe("1.0");

    await user.click(toggle);

    expect(toggle).toBeChecked();
    expect(store.getState().document.rfid?.lock_epc).toBe(true);
    expect(store.getState().document.ir_version).toBe("1.1");

    await user.click(toggle);

    expect(toggle).not.toBeChecked();
    expect(store.getState().document.rfid).not.toHaveProperty("lock_epc");
  });

  it("shows a typed serial error inline and blocks export until it is fixed", async () => {
    const user = userEvent.setup();
    const store = renderStudio();

    await waitFor(() => {
      expect(screen.getByTestId("rfid-epc-hex")).toBeInTheDocument();
    });

    const serialInput = screen.getByLabelText("Serial expression (DSL)");
    await user.clear(serialInput);
    await user.type(serialInput, '"06789"');
    fireEvent.blur(serialInput);

    await waitFor(() => {
      expect(screen.getByTestId("rfid-epc-error")).toHaveTextContent(
        "SGTIN-96 serial must not start with a zero",
      );
    });
    expect(store.getState().document.rfid?.serial_expr).toBe('"06789"');
    expect(screen.queryByTestId("rfid-epc-hex")).not.toBeInTheDocument();
    expect(screen.getByTestId("studio-export-button")).toBeDisabled();

    await user.clear(serialInput);
    await user.type(serialInput, "rfid_serial");
    fireEvent.blur(serialInput);

    await waitFor(() => {
      expect(screen.getByTestId("studio-export-button")).toBeEnabled();
    });
  });
});

describe("@zetik/studio NFC NDEF preview (#86)", () => {
  it("previews the NDEF URI record hex of a signed GS1 Digital Link", async () => {
    const user = userEvent.setup();
    renderStudio();

    const linkInput = screen.getByLabelText("GS1 Digital Link (NFC)");
    await user.type(linkInput, "https://id.gs1.org/01/09506000134352?91=ABCD");
    fireEvent.blur(linkInput);

    await waitFor(() => {
      expect(screen.getByTestId("ndef-uri")).toHaveTextContent(
        "https://id.gs1.org/01/09506000134352?91=ABCD",
      );
    });
    expect(screen.getByTestId("ndef-hex")).toHaveTextContent(
      "D10125550469642E6773312E6F72672F30312F30393530363030303133343335323F39313D41424344",
    );
    expect(screen.queryByTestId("ndef-unsigned-warning")).not.toBeInTheDocument();
    expect(screen.getByTestId("studio-export-button")).toBeEnabled();
  });

  it("warns on an unsigned link and shows an inline error for a non Digital Link", async () => {
    const user = userEvent.setup();
    renderStudio();

    const linkInput = screen.getByLabelText("GS1 Digital Link (NFC)");
    await user.type(linkInput, "https://id.gs1.org/01/09506000134352");
    fireEvent.blur(linkInput);

    await waitFor(() => {
      expect(screen.getByTestId("ndef-unsigned-warning")).toBeInTheDocument();
    });

    await user.clear(linkInput);
    await user.type(linkInput, "https://example.com/no-gtin");
    fireEvent.blur(linkInput);

    await waitFor(() => {
      expect(screen.getByTestId("ndef-error")).toHaveAttribute(
        "data-code",
        "invalid_digital_link",
      );
    });
    expect(screen.queryByTestId("ndef-hex")).not.toBeInTheDocument();
  });
});
