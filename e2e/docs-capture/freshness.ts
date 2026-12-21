import fs from "node:fs";

/** Allow tiny filesystem timestamp skew when dist files and Cargo outputs finish together. */
export const MAX_FRESHNESS_SKEW_MS = 1_000;

export interface BinaryFreshnessOptions {
  /** Allowed negative mtime delta in milliseconds (default: 1000). */
  maxSkewMs?: number;
  /** Command hint printed when the compiled binary is missing or stale. */
  binaryHint: string;
  /** Command hint printed when an embedded dist HTML bundle is missing. */
  distHint: string;
}

/**
 * Ensures an embedded-UI Rust binary exists and is not older than the built frontend
 * `index.html` assets it embeds via `rust-embed`.
 */
export function assertBinaryFresh(
  binaryPath: string,
  distHtmlPaths: readonly string[],
  options: BinaryFreshnessOptions,
): void {
  const maxSkewMs = options.maxSkewMs ?? MAX_FRESHNESS_SKEW_MS;

  if (!fs.existsSync(binaryPath)) {
    throw new Error(
      `Missing compiled binary at ${binaryPath}. Run \`${options.binaryHint}\` inside this worktree (do not hardlink a binary from another worktree).`,
    );
  }
  const binaryStat = fs.statSync(binaryPath);

  for (const distHtmlPath of distHtmlPaths) {
    if (!fs.existsSync(distHtmlPath)) {
      throw new Error(
        `Missing built frontend bundle at ${distHtmlPath}. Run \`${options.distHint}\` first.`,
      );
    }
    const distStat = fs.statSync(distHtmlPath);
    if (binaryStat.mtimeMs + maxSkewMs < distStat.mtimeMs) {
      const lagSecs = ((distStat.mtimeMs - binaryStat.mtimeMs) / 1_000).toFixed(1);
      throw new Error(
        `Stale binary ${binaryPath}: older than ${distHtmlPath} by ${lagSecs}s. Rebuild with \`${options.binaryHint}\` inside this worktree (never hardlink root target/debug/zetik-* binaries).`,
      );
    }
  }
}
