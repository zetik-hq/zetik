import "@testing-library/jest-dom/vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { StudioApp } from "./App.js";

describe("@zetik/studio bootstrap shell", () => {
  it("renders live thermal preview, switches DPI, and shows GS1 Grade A badge", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<StudioApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      expect(screen.getByTestId("studio-grade-badge")).toHaveTextContent("ISO Grade A");
    });

    expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("1181 × 709 dots");

    await user.click(screen.getByRole("button", { name: "203 DPI" }));
    await waitFor(() => {
      expect(screen.getByTestId("studio-frame-meta")).toHaveTextContent("800 × 480 dots");
    });

    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Zetik Studio");
    expect(screen.getByTestId("studio-subtitle")).toHaveTextContent(/thermique/i);

    wasmClient.dispose();
  });
});
