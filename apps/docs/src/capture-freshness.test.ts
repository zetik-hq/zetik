import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { assertBinaryFresh } from "../../../e2e/docs-capture/freshness.js";

const tempDirs: string[] = [];

function makeTempDir(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zetik-freshness-"));
  tempDirs.push(dir);
  return dir;
}

function writeWithMtime(filePath: string, mtimeMs: number): void {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, "test", "utf8");
  const sec = mtimeMs / 1_000;
  fs.utimesSync(filePath, sec, sec);
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }
});

describe("assertBinaryFresh", () => {
  const hints = {
    binaryHint: "pnpm build:edge-bins",
    distHint: "pnpm --filter @zetik/edge-ui build",
  };

  it("accepts a binary newer than or within 1s skew of all embedded dist files", () => {
    const root = makeTempDir();
    const bin = path.join(root, "target/debug/zetik-edge");
    const edgeHtml = path.join(root, "apps/edge-ui/dist/index.html");
    const stationHtml = path.join(root, "apps/station/dist/index.html");

    const base = 1_766_000_000_000;
    writeWithMtime(edgeHtml, base);
    writeWithMtime(stationHtml, base + 500);
    writeWithMtime(bin, base);

    expect(() => assertBinaryFresh(bin, [edgeHtml, stationHtml], hints)).not.toThrow();
  });

  it("fails fast when binary is older than an embedded dist HTML file beyond skew", () => {
    const root = makeTempDir();
    const bin = path.join(root, "target/debug/zetik-edge");
    const edgeHtml = path.join(root, "apps/edge-ui/dist/index.html");

    const base = 1_766_000_000_000;
    writeWithMtime(bin, base);
    writeWithMtime(edgeHtml, base + 5_000);

    expect(() => assertBinaryFresh(bin, [edgeHtml], hints)).toThrow(/Stale binary.*pnpm build:edge-bins/);
  });

  it("fails fast when the binary or a dist HTML file is missing", () => {
    const root = makeTempDir();
    const bin = path.join(root, "target/debug/zetik-hub");
    const hubHtml = path.join(root, "apps/hub-ui/dist/index.html");

    expect(() => assertBinaryFresh(bin, [hubHtml], hints)).toThrow(/Missing compiled binary/);

    writeWithMtime(bin, 1_766_000_000_000);
    expect(() => assertBinaryFresh(bin, [hubHtml], hints)).toThrow(/Missing built frontend bundle/);
  });
});
