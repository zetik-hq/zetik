import { describe, expect, it } from "vitest";
import type { RfidSpec } from "@zetik/wasm-client";
import { rfidTargetWarnings } from "./rfid-target-warnings.js";

const SSCC: RfidSpec = {
  scheme: "sscc_96",
  gs1_company_prefix: "0614141",
  serial_expr: "sscc",
};

describe("rfidTargetWarnings", () => {
  it("reports nothing when the document has no RFID config", () => {
    for (const target of ["zpl2", "tspl2", "sbpl", "dpl", "pdf_a2b"] as const) {
      expect(rfidTargetWarnings(undefined, target)).toEqual([]);
    }
  });

  it("warns that PDF ignores the RFID config", () => {
    expect(rfidTargetWarnings(SSCC, "pdf_a2b")).toEqual(["pdf_ignored"]);
    expect(rfidTargetWarnings({ ...SSCC, verify_after_write: true }, "pdf_a2b")).toEqual([
      "pdf_ignored",
    ]);
  });

  it("warns that TSPL2, SBPL and DPL cannot verify after write", () => {
    const verified = { ...SSCC, verify_after_write: true };
    for (const target of ["tspl2", "sbpl", "dpl"] as const) {
      expect(rfidTargetWarnings(verified, target)).toEqual(["verify_unsupported"]);
      expect(rfidTargetWarnings(SSCC, target)).toEqual([]);
    }
  });

  it("warns that TSPL2, SBPL and DPL cannot lock the EPC", () => {
    const locked = { ...SSCC, lock_epc: true };
    for (const target of ["tspl2", "sbpl", "dpl"] as const) {
      expect(rfidTargetWarnings(locked, target)).toEqual(["lock_unsupported"]);
      expect(rfidTargetWarnings({ ...locked, verify_after_write: true }, target)).toEqual([
        "verify_unsupported",
        "lock_unsupported",
      ]);
    }
  });

  it("reports nothing for ZPL II, which verifies and locks natively", () => {
    expect(
      rfidTargetWarnings({ ...SSCC, verify_after_write: true, lock_epc: true }, "zpl2"),
    ).toEqual([]);
  });
});
