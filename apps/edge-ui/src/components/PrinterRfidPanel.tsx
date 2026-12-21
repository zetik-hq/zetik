import { useCallback, useEffect, useRef, useState } from "react";
import { Radio, RefreshCw, Save } from "lucide-react";
import { Badge, Button } from "@zetik/ui";
import type { PrinterRfidCalibration, PrinterVoidLogEntry } from "../types.js";

/** Calibration applied to a printer that never had one saved (mirrors the edge defaults). */
export const DEFAULT_RFID_CALIBRATION: PrinterRfidCalibration = {
  rfid_capable: false,
  max_attempts: 3,
  void_length_dots: null,
  write_power: null,
  encode_position: null,
  max_consecutive_voids: 3,
};

const MAX_ATTEMPTS = 10;
const MAX_WRITE_POWER = 30;
const ENCODE_POSITION = /^[FB]\d{1,4}$/;

interface CalibrationDraft {
  rfid_capable: boolean;
  max_attempts: string;
  void_length_dots: string;
  write_power: string;
  encode_position: string;
  max_consecutive_voids: string;
}

function toDraft(calibration: PrinterRfidCalibration): CalibrationDraft {
  return {
    rfid_capable: calibration.rfid_capable,
    max_attempts: String(calibration.max_attempts),
    void_length_dots:
      calibration.void_length_dots === null ? "" : String(calibration.void_length_dots),
    write_power: calibration.write_power === null ? "" : String(calibration.write_power),
    encode_position: calibration.encode_position ?? "",
    max_consecutive_voids: String(calibration.max_consecutive_voids),
  };
}

function parseInteger(raw: string): number | null {
  const trimmed = raw.trim();
  return /^\d+$/.test(trimmed) ? Number(trimmed) : null;
}

/** Validates a draft with the edge's own rules; returns the calibration or an error. */
export function validateCalibrationDraft(
  draft: CalibrationDraft,
): { ok: true; calibration: PrinterRfidCalibration } | { ok: false; error: string } {
  const maxAttempts = parseInteger(draft.max_attempts);
  if (maxAttempts === null || maxAttempts < 1 || maxAttempts > MAX_ATTEMPTS) {
    return { ok: false, error: `Max attempts must be between 1 and ${MAX_ATTEMPTS}.` };
  }
  let voidLength: number | null = null;
  if (draft.void_length_dots.trim() !== "") {
    voidLength = parseInteger(draft.void_length_dots);
    if (voidLength === null || voidLength < 1) {
      return { ok: false, error: "VOID length must be a positive number of dots." };
    }
  }
  let writePower: number | null = null;
  if (draft.write_power.trim() !== "") {
    writePower = parseInteger(draft.write_power);
    if (writePower === null || writePower > MAX_WRITE_POWER) {
      return { ok: false, error: `Write power must be between 0 and ${MAX_WRITE_POWER}.` };
    }
  }
  const position = draft.encode_position.trim().toUpperCase();
  if (position !== "" && !ENCODE_POSITION.test(position)) {
    return {
      ok: false,
      error: "Encode position must be F or B followed by 1-4 digits (e.g. F0, B30).",
    };
  }
  const maxVoids = parseInteger(draft.max_consecutive_voids);
  if (maxVoids === null || maxVoids < 1) {
    return { ok: false, error: "Consecutive VOID threshold must be at least 1." };
  }
  return {
    ok: true,
    calibration: {
      rfid_capable: draft.rfid_capable,
      max_attempts: maxAttempts,
      void_length_dots: voidLength,
      write_power: writePower,
      encode_position: position === "" ? null : position,
      max_consecutive_voids: maxVoids,
    },
  };
}

export interface PrinterRfidPanelProps {
  poolId: string;
  printerId: string;
  calibration: PrinterRfidCalibration;
  onSaveCalibration: (
    poolId: string,
    printerId: string,
    calibration: PrinterRfidCalibration,
  ) => Promise<void>;
  onLoadVoids: (poolId: string, printerId: string) => Promise<PrinterVoidLogEntry[]>;
}

const inputClass =
  "w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs";
const labelClass = "block text-[11px] font-medium text-[var(--text-secondary)]";

/** Per-printer RFID calibration editor and VOID log, rendered inside a Pool Map printer card. */
export function PrinterRfidPanel({
  poolId,
  printerId,
  calibration,
  onSaveCalibration,
  onLoadVoids,
}: PrinterRfidPanelProps) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<CalibrationDraft>(() => toDraft(calibration));
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [voids, setVoids] = useState<PrinterVoidLogEntry[] | null>(null);
  const [voidsError, setVoidsError] = useState<string | null>(null);

  // Re-sync only when the stored values change, so a pool refresh that rebuilds
  // the same calibration object does not wipe an edit in progress.
  const calibrationKey = JSON.stringify(calibration);
  useEffect(() => {
    setDraft(toDraft(JSON.parse(calibrationKey) as PrinterRfidCalibration));
  }, [calibrationKey]);

  // Parents pass inline callbacks; a ref keeps the load effect from re-running every render.
  const onLoadVoidsRef = useRef(onLoadVoids);
  onLoadVoidsRef.current = onLoadVoids;

  const loadVoids = useCallback(async () => {
    setVoidsError(null);
    try {
      setVoids(await onLoadVoidsRef.current(poolId, printerId));
    } catch (err) {
      setVoidsError(err instanceof Error ? err.message : "Failed to load the VOID log");
    }
  }, [poolId, printerId]);

  useEffect(() => {
    if (open) {
      void loadVoids();
    }
  }, [open, loadVoids]);

  const update = (field: keyof CalibrationDraft, value: string | boolean) => {
    setDraft((prev) => ({ ...prev, [field]: value }));
    setNotice(null);
  };

  const handleSave = async () => {
    const result = validateCalibrationDraft(draft);
    if (!result.ok) {
      setError(result.error);
      setNotice(null);
      return;
    }
    setError(null);
    setSaving(true);
    try {
      await onSaveCalibration(poolId, printerId, result.calibration);
      setNotice("RFID calibration saved.");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to save the RFID calibration");
    } finally {
      setSaving(false);
    }
  };

  const fieldId = (name: string) => `rfid-${printerId}-${name}`;

  return (
    <div className="space-y-2 border-t border-[var(--border-subtle)] pt-2">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-xs font-semibold text-[var(--text-secondary)]">
          <Radio className="h-3.5 w-3.5" />
          RFID
          <Badge
            variant={calibration.rfid_capable ? "optical" : "neutral"}
            data-testid={`rfid-capable-${printerId}`}
          >
            {calibration.rfid_capable ? "RFID-capable" : "No RFID"}
          </Badge>
        </div>
        <Button
          type="button"
          size="sm"
          variant="outline"
          data-testid={`rfid-toggle-${printerId}`}
          aria-expanded={open}
          onClick={() => setOpen((prev) => !prev)}
        >
          {open ? "Hide RFID" : "RFID Calibration"}
        </Button>
      </div>

      {open && (
        <div className="space-y-3" data-testid={`rfid-panel-${printerId}`}>
          <form
            className="grid grid-cols-2 gap-2 sm:grid-cols-3"
            onSubmit={(e) => {
              e.preventDefault();
              void handleSave();
            }}
          >
            <label className="col-span-full flex items-center gap-2 text-xs">
              <input
                type="checkbox"
                checked={draft.rfid_capable}
                onChange={(e) => update("rfid_capable", e.target.checked)}
              />
              RFID-capable (eligible as RFID backup)
            </label>
            <div className="space-y-1">
              <label htmlFor={fieldId("max-attempts")} className={labelClass}>
                Max Attempts
              </label>
              <input
                id={fieldId("max-attempts")}
                inputMode="numeric"
                value={draft.max_attempts}
                onChange={(e) => update("max_attempts", e.target.value)}
                className={inputClass}
              />
            </div>
            <div className="space-y-1">
              <label htmlFor={fieldId("void-length")} className={labelClass}>
                VOID Length (dots)
              </label>
              <input
                id={fieldId("void-length")}
                inputMode="numeric"
                placeholder="printer default"
                value={draft.void_length_dots}
                onChange={(e) => update("void_length_dots", e.target.value)}
                className={inputClass}
              />
            </div>
            <div className="space-y-1">
              <label htmlFor={fieldId("write-power")} className={labelClass}>
                Write Power
              </label>
              <input
                id={fieldId("write-power")}
                inputMode="numeric"
                placeholder="printer default"
                value={draft.write_power}
                onChange={(e) => update("write_power", e.target.value)}
                className={inputClass}
              />
            </div>
            <div className="space-y-1">
              <label htmlFor={fieldId("encode-position")} className={labelClass}>
                Encode Position
              </label>
              <input
                id={fieldId("encode-position")}
                placeholder="printer default"
                value={draft.encode_position}
                onChange={(e) => update("encode_position", e.target.value)}
                className={inputClass}
              />
            </div>
            <div className="space-y-1">
              <label htmlFor={fieldId("max-voids")} className={labelClass}>
                Consecutive VOID Threshold
              </label>
              <input
                id={fieldId("max-voids")}
                inputMode="numeric"
                value={draft.max_consecutive_voids}
                onChange={(e) => update("max_consecutive_voids", e.target.value)}
                className={inputClass}
              />
            </div>
            <div className="col-span-full flex flex-wrap items-center gap-2">
              <Button
                type="submit"
                size="sm"
                data-testid={`rfid-save-${printerId}`}
                disabled={saving}
              >
                <Save className="h-3.5 w-3.5" />
                Save Calibration
              </Button>
              {error && (
                <span
                  role="alert"
                  data-testid={`rfid-error-${printerId}`}
                  className="text-xs text-[var(--color-safety-red-text)]"
                >
                  {error}
                </span>
              )}
              {notice && (
                <span
                  data-testid={`rfid-saved-${printerId}`}
                  className="text-xs text-[var(--text-muted)]"
                >
                  {notice}
                </span>
              )}
            </div>
          </form>

          <div className="space-y-1.5">
            <div className="flex items-center justify-between">
              <h4 className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-muted)]">
                VOID Log
              </h4>
              <Button
                type="button"
                size="sm"
                variant="outline"
                data-testid={`rfid-voids-refresh-${printerId}`}
                onClick={() => void loadVoids()}
              >
                <RefreshCw className="h-3.5 w-3.5" />
                Refresh
              </Button>
            </div>
            {voidsError && (
              <div role="alert" className="text-xs text-[var(--color-safety-red-text)]">
                {voidsError}
              </div>
            )}
            {voids !== null && voids.length === 0 && (
              <div
                data-testid={`rfid-voids-empty-${printerId}`}
                className="text-xs text-[var(--text-muted)]"
              >
                No VOID recorded for this printer.
              </div>
            )}
            {voids !== null && voids.length > 0 && (
              <table
                data-testid={`rfid-voids-${printerId}`}
                className="w-full font-mono text-[11px]"
              >
                <thead className="text-left text-[var(--text-muted)]">
                  <tr>
                    <th className="pr-2 font-medium">Time</th>
                    <th className="pr-2 font-medium">Job</th>
                    <th className="pr-2 font-medium">Serial</th>
                    <th className="pr-2 font-medium">Attempt</th>
                    <th className="font-medium">Reason</th>
                  </tr>
                </thead>
                <tbody>
                  {voids.map((entry) => (
                    <tr key={entry.seq_no} data-testid={`rfid-void-row-${entry.seq_no}`}>
                      <td className="pr-2">{entry.occurred_at}</td>
                      <td className="pr-2">{entry.job_id}</td>
                      <td className="pr-2">{entry.sscc ?? entry.intended_epc}</td>
                      <td className="pr-2">{entry.attempt}</td>
                      <td>{entry.reason}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
