import { describe, expect, it } from "vitest";
import { formatUmToMmInput, mmNumberToUm, parseMmToUm } from "./mm-units.js";

describe("mm-units deterministic decimal-to-micrometer conversion", () => {
  it("converts exact millimeter strings to integer micrometers without floating-point drift", () => {
    expect(parseMmToUm("0")).toBe(0);
    expect(parseMmToUm("1.2")).toBe(1_200);
    expect(parseMmToUm("0.9")).toBe(900);
    expect(parseMmToUm("12.345")).toBe(12_345);
    expect(parseMmToUm("29.995")).toBe(29_995);
    expect(parseMmToUm("1.005")).toBe(1_005);
    expect(parseMmToUm("0.375")).toBe(375);
    expect(parseMmToUm("100")).toBe(100_000);
    expect(parseMmToUm("-4.25")).toBe(-4_250);
  });

  it("accepts European comma decimal separators and trims whitespace", () => {
    expect(parseMmToUm("  12,5  ")).toBe(12_500);
    expect(parseMmToUm("0,254")).toBe(254);
  });

  it("rounds half-up beyond micrometer precision (4th decimal place)", () => {
    expect(parseMmToUm("1.2344")).toBe(1_234);
    expect(parseMmToUm("1.2345")).toBe(1_235);
    expect(parseMmToUm("-1.2345")).toBe(-1_235);
  });

  it("rejects empty or malformed numeric input", () => {
    expect(parseMmToUm("")).toBeNull();
    expect(parseMmToUm("   ")).toBeNull();
    expect(parseMmToUm("abc")).toBeNull();
    expect(parseMmToUm("12.3.4")).toBeNull();
    expect(parseMmToUm("NaN")).toBeNull();
    expect(parseMmToUm("Infinity")).toBeNull();
  });

  it("formats integer micrometers back to clean millimeter input strings without trailing zeros", () => {
    expect(formatUmToMmInput(0)).toBe("0");
    expect(formatUmToMmInput(1_200)).toBe("1.2");
    expect(formatUmToMmInput(900)).toBe("0.9");
    expect(formatUmToMmInput(12_345)).toBe("12.345");
    expect(formatUmToMmInput(250)).toBe("0.25");
    expect(formatUmToMmInput(100_000)).toBe("100");
    expect(formatUmToMmInput(-4_250)).toBe("-4.25");
  });

  it("converts finite numeric millimeter values to exact integer micrometers and guards non-finite inputs", () => {
    expect(mmNumberToUm(0)).toBe(0);
    expect(mmNumberToUm(1.5)).toBe(1_500);
    expect(mmNumberToUm(-0.5)).toBe(-500);
    expect(mmNumberToUm(8.5)).toBe(8_500);
    expect(mmNumberToUm(Number.NaN)).toBe(0);
    expect(mmNumberToUm(Number.POSITIVE_INFINITY)).toBe(0);
  });
});
