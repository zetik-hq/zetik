import type { CompileTarget, RfidSpec } from "@zetik/wasm-client";

/**
 * Why a target cannot honor the document's RFID config as written.
 *
 * - `pdf_ignored`: PDF/A-2b has no RFID encoder, so the EPC is never written.
 * - `verify_unsupported`: TSPL2, SBPL and DPL write the EPC with the printer's
 *   native retry and VOID, but cannot read the tag back. The edge rejects a
 *   job that asks for read-after-write verification on these targets.
 * - `lock_unsupported`: TSPL2, SBPL and DPL cannot lock the EPC bank behind an
 *   access password. The edge rejects a job that asks for `lock_epc` on them.
 */
export type RfidTargetWarning = "pdf_ignored" | "verify_unsupported" | "lock_unsupported";

/**
 * RFID capabilities per target.
 *
 * Mirrors `BackendTarget::encodes_rfid`, `supports_rfid_read_back` and
 * `supports_rfid_lock` in `zetik-backends`.
 */
export const RFID_CAPABILITIES: Readonly<
  Record<CompileTarget, { encodes: boolean; readBack: boolean; lock: boolean }>
> = {
  zpl2: { encodes: true, readBack: true, lock: true },
  tspl2: { encodes: true, readBack: false, lock: false },
  sbpl: { encodes: true, readBack: false, lock: false },
  dpl: { encodes: true, readBack: false, lock: false },
  pdf_a2b: { encodes: false, readBack: false, lock: false },
};

/** Lists the RFID warnings to show for `rfid` compiled to `target`. */
export function rfidTargetWarnings(
  rfid: RfidSpec | undefined,
  target: CompileTarget,
): RfidTargetWarning[] {
  if (!rfid) return [];
  const capabilities = RFID_CAPABILITIES[target];
  if (!capabilities.encodes) return ["pdf_ignored"];
  const warnings: RfidTargetWarning[] = [];
  if (rfid.verify_after_write === true && !capabilities.readBack) {
    warnings.push("verify_unsupported");
  }
  if (rfid.lock_epc === true && !capabilities.lock) {
    warnings.push("lock_unsupported");
  }
  return warnings;
}
