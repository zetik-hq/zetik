// @vitest-environment node
//
// UI suites run against `createFakeWasmClient()`. This contract keeps its GS1 verdicts equal to the
// compiled engine, so a screen cannot pass its tests on an answer production never gives.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { beforeAll, describe, expect, it } from "vitest";

import { audit_gs1_string, initSync } from "../pkg/zetik_wasm.js";
import { createFakeWasmClient } from "./fake";
import type { AuditStringOptions, Gs1AuditReport } from "./types";

const INPUTS = [
  "(01)04006381333931",
  "4006381333931",
  "0104006381333931",
  "0104006381333932",
  "0100000096385074",
  "0103017620422003",
  "0105901234123457",
  "0100036000291452",
  "010400638133393117271231",
  "010400638133393110LOT1\x1d21SN1",
  "(01)04006381333931(10)LOT1(17)271231(21)SN1",
  "(01)04006381333931(21)SN1(91)TAG1",
  "(00)340123450000000017",
  "(21)SN1",
  "https://id.gs1.org/01/04006381333931",
  "https://id.gs1.org/01/04006381333931/21/SN1?17=271231",
  "https://id.gs1.org/01/04006381333931/21/SN1?91=TAG1",
  "http://id.gs1.org/01/04006381333931/21/SN1",
  "(01)04006381333930",
  "(01)04006381333930(21)SN1",
  "(00)340123450000000018",
  "0104006381333930",
  "https://id.gs1.org/01/04006381333930",
  "https://example.com/abc",
  " (01)04006381333931 ",
  "garbage",
  "",
];

const PROFILES: AuditStringOptions["regulatory_profile"][] = [
  undefined,
  "sunrise_2027",
  "eu_battery_passport_2027",
  "eu_battery_passport_2027_auth_tag",
];

/** The fields screens decide on. Offsets, advisory diagnostics and the profile echo are not faked. */
function verdict(report: Gs1AuditReport) {
  return {
    format: report.format,
    symbology: report.symbology,
    syntaxErrors: report.syntax_errors.map(({ kind, ai, message }) => ({ kind, ai, message })),
    elements: report.elements,
    compliant: report.profile_result?.compliant ?? null,
    violations: report.profile_result?.violations ?? null,
    digitalLink: report.digital_link,
  };
}

describe("fake GS1 audit matches the compiled engine", () => {
  beforeAll(() => {
    const wasm = fileURLToPath(new URL("../pkg/zetik_wasm_bg.wasm", import.meta.url));
    initSync({ module: readFileSync(wasm) });
  });

  describe.each(PROFILES)("profile %s", (profile) => {
    it.each(INPUTS)("%j", async (input) => {
      const options: AuditStringOptions = profile ? { regulatory_profile: profile } : {};
      const engine = JSON.parse(audit_gs1_string(input, JSON.stringify(options))) as Gs1AuditReport;
      const fake = await createFakeWasmClient().auditGs1String(input, options);

      expect(verdict(fake)).toEqual(verdict(engine));
    });
  });
});
