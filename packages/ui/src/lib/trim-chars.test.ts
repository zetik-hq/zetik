import { describe, expect, it } from "vitest";
import { normalizeHidScanPayload } from "../hidScanner.js";
import { trimChars, trimEndChars } from "./trim-chars.js";

describe("trimEndChars", () => {
  it("removes only the trailing characters of the set", () => {
    expect(trimEndChars("https://zetik.io///", "/")).toBe("https://zetik.io");
    expect(trimEndChars("//a//b", "/")).toBe("//a//b");
    expect(trimEndChars("scan\r\n\r", "\r\n")).toBe("scan");
    expect(trimEndChars("///", "/")).toBe("");
    expect(trimEndChars("", "/")).toBe("");
  });
});

describe("trimChars", () => {
  it("removes the leading and trailing characters of the set", () => {
    expect(trimChars("__cold__chain__", "_")).toBe("cold__chain");
    expect(trimChars("____", "_")).toBe("");
    expect(trimChars("", "_")).toBe("");
  });
});

describe("normalizeHidScanPayload", () => {
  // A quadratic trim needs far more than the test timeout for this input.
  it("keeps a long run of line breaks inside a scan without a quadratic scan", () => {
    const scan = `A${"\n".repeat(300_000)}B`;
    expect(normalizeHidScanPayload(`${scan}\r\n`).raw).toBe(scan);
  });
});
