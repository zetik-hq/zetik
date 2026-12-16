/** Error thrown when an in-flight Wasm request is superseded by a newer request or client disposal. */
export class WasmCancelledError extends Error {
  public readonly code = "WASM_CANCELLED" as const;

  public constructor(message = "Wasm request superseded by a newer request") {
    super(message);
    this.name = "WasmCancelledError";
  }
}

/** Type guard for WasmCancelledError. */
export function isWasmCancelledError(error: unknown): error is WasmCancelledError {
  return (
    error instanceof WasmCancelledError ||
    (typeof error === "object" &&
      error !== null &&
      "code" in error &&
      (error as { code?: unknown }).code === "WASM_CANCELLED")
  );
}
