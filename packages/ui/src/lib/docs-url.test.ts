import { describe, expect, it } from "vitest";
import { buildLocalizedDocsUrl } from "./docs-url.js";

describe("buildLocalizedDocsUrl", () => {
  it("returns null when docsUrl is undefined, empty, or whitespace", () => {
    expect(buildLocalizedDocsUrl(undefined, "en")).toBeNull();
    expect(buildLocalizedDocsUrl("", "en")).toBeNull();
    expect(buildLocalizedDocsUrl("   ", "fr")).toBeNull();
  });

  it("returns locale-aware EN and FR URLs for valid HTTP(S) origins with or without trailing slashes", () => {
    expect(buildLocalizedDocsUrl("https://docs.zetik.io", "en")).toBe("https://docs.zetik.io/");
    expect(buildLocalizedDocsUrl("https://docs.zetik.io/", "en")).toBe("https://docs.zetik.io/");
    expect(buildLocalizedDocsUrl("https://docs.zetik.io///", "fr")).toBe(
      "https://docs.zetik.io/fr/",
    );
    expect(buildLocalizedDocsUrl("  https://docs.zetik.io  ", "fr")).toBe(
      "https://docs.zetik.io/fr/",
    );
    expect(buildLocalizedDocsUrl("http://127.0.0.1:4321/docs", "en")).toBe(
      "http://127.0.0.1:4321/docs/",
    );
    expect(buildLocalizedDocsUrl("http://127.0.0.1:4321/docs/", "fr")).toBe(
      "http://127.0.0.1:4321/docs/fr/",
    );
  });

  it("rejects non-HTTP(S) schemes and malformed URLs", () => {
    expect(buildLocalizedDocsUrl("javascript:alert(1)", "en")).toBeNull();
    expect(buildLocalizedDocsUrl("data:text/html,hi", "en")).toBeNull();
    expect(buildLocalizedDocsUrl("/relative/path", "en")).toBeNull();
    expect(buildLocalizedDocsUrl("not a url", "fr")).toBeNull();
  });
});
