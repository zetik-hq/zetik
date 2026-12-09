import type { CompileTarget, RfidSpec } from "@zetik/wasm-client";

/**
 * Why a target cannot honor the document's RFID config as written.
 *
 * - `pdf_ignored`: PDF/A-2b has no RFID encoder, so the EPC is never written.
 * - `verify_unsupported`: TSPL2, SBPL and DPL write the EPC with the printer's
 *   native retry and VOID, but cannot read the tag back. The edge rejects a
 *   job that asks for read-after-write verification on these targets.
 */
export type RfidTargetWarning = "pdf_ignored" | "verify_unsupported";

const TARGETS_WITHOUT_READ_BACK: ReadonlySet<CompileTarget> = new Set(["tspl2", "sbpl", "dpl"]);

/** Lists the RFID warnings to show for `rfid` compiled to `target`. */
export function rfidTargetWarnings(
  rfid: RfidSpec | undefined,
  target: CompileTarget,
): RfidTargetWarning[] {
  if (!rfid) return [];
  if (target === "pdf_a2b") return ["pdf_ignored"];
  if (rfid.verify_after_write === true && TARGETS_WITHOUT_READ_BACK.has(target)) {
    return ["verify_unsupported"];
  }
  return [];
}
