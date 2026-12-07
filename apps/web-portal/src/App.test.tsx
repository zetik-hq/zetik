import "@testing-library/jest-dom/vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import { WebPortalApp } from "./App.js";

describe("@zetik/web-portal bootstrap shell", () => {
  it("renders live thermal preview and GS1 Sunrise 2027 client-side check", async () => {
    const user = userEvent.setup();
    const wasmClient = createFakeWasmClient();

    render(<WebPortalApp wasmClient={wasmClient} initialLocale="en" initialTheme="light" />);

    await waitFor(() => {
      expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Compliant/i);
    });
    expect(screen.getByTestId("portal-frame-meta")).toHaveTextContent("1181 × 709 dots");

    await user.click(screen.getByRole("button", { name: "FR" }));
    expect(screen.getByTestId("portal-gs1-status")).toHaveTextContent(/Conforme/i);

    wasmClient.dispose();
  });
});
