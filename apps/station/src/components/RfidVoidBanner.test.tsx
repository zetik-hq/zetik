import "@testing-library/jest-dom/vitest";
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { RfidVoidBanner } from "./RfidVoidBanner.js";

describe("RfidVoidBanner (Issue #80)", () => {
  it("renders nothing while the job has no voided RFID label", () => {
    const { container } = render(<RfidVoidBanner voids={null} />);
    expect(container).toBeEmptyDOMElement();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("shows a Safety Red alert with the per-job VOID counter and the re-issued serial", () => {
    render(
      <RfidVoidBanner
        voids={{
          job_id: "job_0042",
          void_count: 2,
          sscc: "006141410000000029",
          reason: "no_read_back",
        }}
      />,
    );

    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(/RFID VOID/);
    expect(alert).toHaveTextContent("job_0042");
    expect(alert).toHaveTextContent("006141410000000029");
    expect(alert).toHaveTextContent(/no read-back/i);
    expect(alert.className).toContain("bg-[#EF4444]");
    expect(alert.className).toContain("text-[var(--color-thermal-orange-ink)]");
    expect(alert.className).not.toContain("text-[#FFFFFF]");
    expect(screen.getByTestId("rfid-void-counter")).toHaveTextContent("VOID 2");
  });

  it("names an EPC mismatch when the tag answered with the wrong EPC", () => {
    render(
      <RfidVoidBanner
        voids={{ job_id: "job_0043", void_count: 1, sscc: null, reason: "epc_mismatch" }}
      />,
    );

    expect(screen.getByRole("alert")).toHaveTextContent(/EPC mismatch/i);
    expect(screen.getByTestId("rfid-void-counter")).toHaveTextContent("VOID 1");
  });
});
