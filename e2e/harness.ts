import { spawn, type ChildProcess } from "node:child_process";
import net from "node:net";

/**
 * Shared process helpers for the live zetik-edge Playwright harnesses.
 *
 * Two failure modes made harness startup flaky under load:
 *
 * - The free-port probe closes its socket before the child binds, so another
 *   process can take the port first. The edge then exits with "failed to bind"
 *   and the old poll kept waiting for `/healthz` until its 15 s deadline.
 * - Debug builds generate the composite signing key at startup, which takes
 *   well over 15 s on a starved machine.
 *
 * `waitForHttpReady` now fails as soon as the child exits and reports its stderr
 * tail, the deadline is longer, and `withHarnessRetry` restarts the harness on
 * fresh ports when the first attempt loses a port race.
 */

/** Default readiness deadline for a spawned debug binary. */
export const HARNESS_READY_TIMEOUT_MS = 60_000;

const STDERR_TAIL_BYTES = 4_096;

/** A spawned child process whose stdout and stderr are drained. */
export interface DrainedProcess {
  child: ChildProcess;
  /** Returns the last few KiB the child wrote to stderr. */
  stderrTail: () => string;
}

/** Allocates a currently free loopback TCP port. */
export async function allocateFreeTcpPort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const address = srv.address();
      if (!address || typeof address === "string") {
        srv.close();
        reject(new Error("Failed to allocate loopback TCP port"));
        return;
      }
      const { port } = address;
      srv.close((err) => {
        if (err) reject(err);
        else resolve(port);
      });
    });
  });
}

/**
 * Spawns `bin` and keeps draining its output.
 *
 * An undrained pipe blocks the child once the OS buffer fills, so stdout is
 * discarded and only a bounded stderr tail is kept for error messages.
 */
export function spawnDrained(
  bin: string,
  args: string[],
  env?: NodeJS.ProcessEnv,
): DrainedProcess {
  const child = spawn(bin, args, {
    stdio: ["ignore", "pipe", "pipe"],
    ...(env ? { env } : {}),
  });
  let tail = "";
  child.stdout?.resume();
  child.stderr?.on("data", (chunk: Buffer) => {
    tail = (tail + chunk.toString("utf8")).slice(-STDERR_TAIL_BYTES);
  });
  return { child, stderrTail: () => tail };
}

/**
 * Polls `url` until it answers 2xx.
 *
 * Rejects early when `proc` exits, quoting its stderr tail, so a lost port race
 * surfaces in milliseconds instead of at the deadline.
 */
export async function waitForHttpReady(
  url: string,
  proc?: DrainedProcess,
  timeoutMs = HARNESS_READY_TIMEOUT_MS,
): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  let lastError = "not ready";
  while (Date.now() < deadline) {
    if (proc && proc.child.exitCode !== null) {
      throw new Error(
        `Process for ${url} exited with code ${proc.child.exitCode} before becoming ready: ${proc.stderrTail().trim()}`,
      );
    }
    try {
      const resp = await fetch(url);
      if (resp.ok) {
        return;
      }
      lastError = `HTTP ${resp.status}`;
    } catch (err) {
      lastError = err instanceof Error ? err.message : String(err);
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`Timed out waiting for ${url} (${lastError})`);
}

/** Stops `child` with SIGTERM, then SIGKILL after 3 s. */
export function stopProcess(child: ChildProcess | null): Promise<void> {
  if (!child || child.killed || child.exitCode !== null) {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      resolve();
    }, 3_000);
    child.once("exit", () => {
      clearTimeout(timer);
      resolve();
    });
    child.kill("SIGTERM");
  });
}

/**
 * Runs `start` up to `attempts` times.
 *
 * Each attempt must clean up after itself on failure. Retrying picks fresh ports,
 * which resolves the probe-then-bind race without hiding real startup bugs: a
 * binary that never starts still fails every attempt.
 */
export async function withHarnessRetry<T>(start: () => Promise<T>, attempts = 3): Promise<T> {
  let lastError: unknown;
  for (let attempt = 1; attempt <= attempts; attempt += 1) {
    try {
      return await start();
    } catch (err) {
      lastError = err;
    }
  }
  throw lastError instanceof Error ? lastError : new Error(String(lastError));
}
