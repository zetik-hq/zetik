import { useState, type FormEvent } from "react";
import {
  AlertTriangle,
  Pencil,
  Radio,
  Scale,
  Terminal,
  Trash2,
} from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type {
  CreateScaleInput,
  EdgeScaleRecord,
  ScaleProtocol,
  ScaleStatus,
  ScaleTransportType,
  ScaleWeightSnapshot,
  ScaleWithHealth,
  SerialParity,
  UpdateScaleInput,
} from "../types.js";
import { formatMilligrams } from "./scanner.js";

export interface ScalesCommissioningSectionProps {
  scales: ScaleWithHealth[];
  liveReadings: Record<string, ScaleWeightSnapshot>;
  onCreate: (input: CreateScaleInput) => Promise<EdgeScaleRecord>;
  onUpdate: (id: string, input: UpdateScaleInput) => Promise<EdgeScaleRecord>;
  onDelete: (id: string) => Promise<void>;
  onTare: (id: string) => Promise<ScaleWeightSnapshot>;
  onZero: (id: string) => Promise<ScaleWeightSnapshot>;
}

interface ScaleFormState {
  name: string;
  protocol: ScaleProtocol;
  transportType: ScaleTransportType;
  host: string;
  port: string;
  devicePath: string;
  baudRate: string;
  dataBits: string;
  parity: SerialParity;
  stopBits: string;
  pollIntervalMs: string;
  allowRemoteTareZero: boolean;
  enabled: boolean;
}

const EMPTY_FORM: ScaleFormState = {
  name: "",
  protocol: "METTLER_TOLEDO_SICS",
  transportType: "TCP",
  host: "",
  port: "8001",
  devicePath: "/dev/ttyUSB0",
  baudRate: "9600",
  dataBits: "8",
  parity: "NONE",
  stopBits: "1",
  pollIntervalMs: "250",
  allowRemoteTareZero: false,
  enabled: true,
};

const PROTOCOLS: Array<{ value: ScaleProtocol; label: string }> = [
  { value: "METTLER_TOLEDO_SICS", label: "Mettler Toledo MT-SICS" },
  { value: "OHAUS", label: "Ohaus Defender / Valor / Ranger" },
  { value: "SARTORIUS", label: "Sartorius SBI" },
  { value: "PRECIA_MOLEN", label: "Precia Molen" },
  { value: "VIRTUAL", label: "Virtual Scale Simulator" },
];

const TRANSPORTS: Array<{ value: ScaleTransportType; label: string }> = [
  { value: "TCP", label: "TCP / Ethernet Gateway" },
  { value: "SERIAL", label: "RS-232 / USB-Serial (/dev/tty*)" },
  { value: "VIRTUAL", label: "In-Process Virtual" },
];

const PARITIES: SerialParity[] = ["NONE", "EVEN", "ODD"];

function scaleStatusVariant(
  status: ScaleStatus,
): "optical" | "amber" | "safety" | "neutral" {
  switch (status) {
    case "OK":
      return "optical";
    case "MOTION":
      return "amber";
    case "OVERLOAD":
    case "UNDERLOAD":
    case "DISCONNECTED":
      return "safety";
  }
}

export function ScalesCommissioningSection({
  scales,
  liveReadings,
  onCreate,
  onUpdate,
  onDelete,
  onTare,
  onZero,
}: ScalesCommissioningSectionProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [form, setForm] = useState<ScaleFormState>(EMPTY_FORM);
  const [busy, setBusy] = useState(false);
  const [cmdBusyId, setCmdBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const resetForm = () => {
    setEditingId(null);
    setForm(EMPTY_FORM);
    setError(null);
  };

  const handleEdit = (scale: EdgeScaleRecord) => {
    setEditingId(scale.id);
    setForm({
      name: scale.name,
      protocol: scale.protocol,
      transportType: scale.transport_type,
      host: scale.host ?? "",
      port: scale.port !== null ? String(scale.port) : "8001",
      devicePath: scale.device_path ?? "/dev/ttyUSB0",
      baudRate: String(scale.baud_rate),
      dataBits: String(scale.data_bits),
      parity: scale.parity,
      stopBits: String(scale.stop_bits),
      pollIntervalMs: String(scale.poll_interval_ms),
      allowRemoteTareZero: scale.allow_remote_tare_zero,
      enabled: scale.enabled,
    });
    setError(null);
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);

    const name = form.name.trim();
    if (!name) {
      setError("Scale display name is required.");
      return;
    }

    if (form.transportType === "TCP" && !form.host.trim()) {
      setError("TCP host or IP address is required for TCP scales.");
      return;
    }

    if (form.transportType === "SERIAL" && !form.devicePath.trim()) {
      setError("Serial device path (e.g. /dev/ttyUSB0) is required.");
      return;
    }

    const payload: CreateScaleInput = {
      name,
      protocol: form.protocol,
      transport_type: form.transportType,
      host: form.transportType === "TCP" ? form.host.trim() : null,
      port:
        form.transportType === "TCP"
          ? Number.parseInt(form.port.trim(), 10) || 8001
          : null,
      device_path:
        form.transportType === "SERIAL" ? form.devicePath.trim() : null,
      baud_rate: Number.parseInt(form.baudRate.trim(), 10) || 9600,
      data_bits: Number.parseInt(form.dataBits.trim(), 10) || 8,
      parity: form.parity,
      stop_bits: Number.parseInt(form.stopBits.trim(), 10) || 1,
      poll_interval_ms: Number.parseInt(form.pollIntervalMs.trim(), 10) || 250,
      allow_remote_tare_zero: form.allowRemoteTareZero,
      enabled: form.enabled,
    };

    setBusy(true);
    try {
      if (editingId) {
        await onUpdate(editingId, payload);
      } else {
        await onCreate(payload);
      }
      resetForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to save scale");
    } finally {
      setBusy(false);
    }
  };

  const handleScaleCommand = async (scaleId: string, cmd: "tare" | "zero") => {
    setCmdBusyId(`${scaleId}:${cmd}`);
    setError(null);
    try {
      if (cmd === "tare") {
        await onTare(scaleId);
      } else {
        await onZero(scaleId);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : `Scale ${cmd} failed`);
    } finally {
      setCmdBusyId(null);
    }
  };

  return (
    <div className="grid gap-5 lg:grid-cols-12">
      <SurfaceCard className="p-4 lg:col-span-5">
        <div className="mb-3 flex items-center justify-between">
          <div>
            <h3 className="text-sm font-semibold text-[var(--text-primary)]">
              {editingId ? "Edit Industrial Scale" : "Commission Industrial Scale"}
            </h3>
            <p className="text-xs text-[var(--text-muted)]">
              Zero-float integer-mg drivers over TCP or RS-232/USB-Serial.
            </p>
          </div>
          {editingId && (
            <Button type="button" size="sm" variant="ghost" onClick={resetForm}>
              Cancel
            </Button>
          )}
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3 text-xs">
          <div>
            <label
              htmlFor="scale-name-input"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              Scale Name
            </label>
            <input
              id="scale-name-input"
              data-testid="scale-name-input"
              type="text"
              value={form.name}
              onChange={(e) => setForm((p) => ({ ...p, name: e.target.value }))}
              placeholder="Mettler Dock 2"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
            />
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label
                htmlFor="scale-protocol-select"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Wire Protocol
              </label>
              <select
                id="scale-protocol-select"
                data-testid="scale-protocol-select"
                value={form.protocol}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    protocol: e.target.value as ScaleProtocol,
                  }))
                }
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1.5 text-xs"
              >
                {PROTOCOLS.map((proto) => (
                  <option key={proto.value} value={proto.value}>
                    {proto.label}
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label
                htmlFor="scale-transport-select"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Transport
              </label>
              <select
                id="scale-transport-select"
                data-testid="scale-transport-select"
                value={form.transportType}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    transportType: e.target.value as ScaleTransportType,
                  }))
                }
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1.5 text-xs"
              >
                {TRANSPORTS.map((t) => (
                  <option key={t.value} value={t.value}>
                    {t.label}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {form.transportType === "TCP" && (
            <div className="grid grid-cols-3 gap-2.5">
              <div className="col-span-2">
                <label
                  htmlFor="scale-host-input"
                  className="mb-1 block font-medium text-[var(--text-secondary)]"
                >
                  TCP Host / IP
                </label>
                <input
                  id="scale-host-input"
                  data-testid="scale-host-input"
                  type="text"
                  value={form.host}
                  onChange={(e) =>
                    setForm((p) => ({ ...p, host: e.target.value }))
                  }
                  placeholder="10.20.1.55"
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
                />
              </div>
              <div>
                <label
                  htmlFor="scale-port-input"
                  className="mb-1 block font-medium text-[var(--text-secondary)]"
                >
                  Port
                </label>
                <input
                  id="scale-port-input"
                  data-testid="scale-port-input"
                  type="number"
                  min={1}
                  max={65535}
                  value={form.port}
                  onChange={(e) =>
                    setForm((p) => ({ ...p, port: e.target.value }))
                  }
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
                />
              </div>
            </div>
          )}

          {form.transportType === "SERIAL" && (
            <div className="space-y-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5">
              <div>
                <label
                  htmlFor="scale-device-path-input"
                  className="mb-1 block font-medium text-[var(--text-secondary)]"
                >
                  Linux TTY Device Path
                </label>
                <input
                  id="scale-device-path-input"
                  data-testid="scale-device-path-input"
                  type="text"
                  value={form.devicePath}
                  onChange={(e) =>
                    setForm((p) => ({ ...p, devicePath: e.target.value }))
                  }
                  placeholder="/dev/ttyUSB0"
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
                />
              </div>
              <div className="grid grid-cols-4 gap-2">
                <div>
                  <label className="mb-0.5 block text-[11px] text-[var(--text-muted)]">
                    Baud
                  </label>
                  <input
                    type="number"
                    value={form.baudRate}
                    onChange={(e) =>
                      setForm((p) => ({ ...p, baudRate: e.target.value }))
                    }
                    className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-1.5 py-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label className="mb-0.5 block text-[11px] text-[var(--text-muted)]">
                    Data
                  </label>
                  <input
                    type="number"
                    min={5}
                    max={8}
                    value={form.dataBits}
                    onChange={(e) =>
                      setForm((p) => ({ ...p, dataBits: e.target.value }))
                    }
                    className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-1.5 py-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label className="mb-0.5 block text-[11px] text-[var(--text-muted)]">
                    Parity
                  </label>
                  <select
                    value={form.parity}
                    onChange={(e) =>
                      setForm((p) => ({
                        ...p,
                        parity: e.target.value as SerialParity,
                      }))
                    }
                    className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-1 py-1 font-mono text-xs"
                  >
                    {PARITIES.map((par) => (
                      <option key={par} value={par}>
                        {par}
                      </option>
                    ))}
                  </select>
                </div>
                <div>
                  <label className="mb-0.5 block text-[11px] text-[var(--text-muted)]">
                    Stop
                  </label>
                  <input
                    type="number"
                    min={1}
                    max={2}
                    value={form.stopBits}
                    onChange={(e) =>
                      setForm((p) => ({ ...p, stopBits: e.target.value }))
                    }
                    className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-1.5 py-1 font-mono text-xs"
                  />
                </div>
              </div>
            </div>
          )}

          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label
                htmlFor="scale-poll-input"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Poll Interval (ms)
              </label>
              <input
                id="scale-poll-input"
                data-testid="scale-poll-input"
                type="number"
                min={20}
                max={60000}
                value={form.pollIntervalMs}
                onChange={(e) =>
                  setForm((p) => ({ ...p, pollIntervalMs: e.target.value }))
                }
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              />
            </div>

            <div className="flex flex-col justify-end gap-1.5">
              <label className="flex cursor-pointer items-center justify-between rounded border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1.5 text-[11px] text-[var(--text-secondary)]">
                <span>Driver Enabled</span>
                <input
                  type="checkbox"
                  checked={form.enabled}
                  onChange={(e) =>
                    setForm((p) => ({ ...p, enabled: e.target.checked }))
                  }
                />
              </label>
            </div>
          </div>

          <label className="flex cursor-pointer items-center justify-between rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-2 text-[var(--text-secondary)]">
            <span>
              Allow Remote Tare (T) / Zero (Z) (opt-in; off for OIML/MID)
            </span>
            <input
              type="checkbox"
              data-testid="scale-tare-zero-toggle"
              checked={form.allowRemoteTareZero}
              onChange={(e) =>
                setForm((p) => ({
                  ...p,
                  allowRemoteTareZero: e.target.checked,
                }))
              }
            />
          </label>

          {error && (
            <div
              role="alert"
              className="rounded border border-[#ef4444]/40 bg-[#ef4444]/10 px-2.5 py-1.5 text-xs text-[var(--color-safety-red-text)]"
            >
              {error}
            </div>
          )}

          <Button
            type="submit"
            size="sm"
            disabled={busy}
            data-testid="scale-save-btn"
            className="w-full"
          >
            {editingId ? "Update Scale" : "Add Industrial Scale"}
          </Button>
        </form>
      </SurfaceCard>

      <div className="space-y-3 lg:col-span-7">
        {scales.length === 0 ? (
          <SurfaceCard className="p-6 text-center text-xs text-[var(--text-muted)]">
            No industrial scales commissioned yet. Add a TCP, RS-232/USB-Serial, or Virtual scale
            to inspect live SSE telemetry.
          </SurfaceCard>
        ) : (
          scales.map(({ scale, health }) => {
            const reading = liveReadings[scale.id] ?? health.last_reading;
            const currentStatus = reading?.status ?? health.status;
            const showPermissionHint =
              Boolean(health.permission_hint) ||
              (scale.transport_type === "SERIAL" &&
                Boolean(health.last_error?.match(/permission|eacces|dialout/i)));

            const permissionHintText =
              health.permission_hint ??
              `Linux serial permission denied on ${scale.device_path ?? "/dev/ttyUSB*"}. Add the service user to the \`dialout\` group (\`sudo usermod -aG dialout $USER\`) or add a udev rule with MODE="0660", GROUP="dialout".`;

            return (
              <SurfaceCard
                key={scale.id}
                data-testid={`scale-card-${scale.id}`}
                className="space-y-3 p-4"
              >
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <div>
                    <div className="flex flex-wrap items-center gap-2">
                      <Scale className="h-4 w-4 text-[var(--color-thermal-orange-text)]" />
                      <h4 className="text-sm font-semibold text-[var(--text-primary)]">
                        {scale.name}
                      </h4>
                      <Badge
                        variant={scaleStatusVariant(currentStatus)}
                        data-testid={`scale-status-${scale.id}`}
                      >
                        {currentStatus}
                      </Badge>
                      <Badge variant="neutral">{scale.protocol}</Badge>
                    </div>
                    <div className="mt-1 flex flex-wrap gap-x-3 gap-y-1 font-mono text-[11px] text-[var(--text-muted)]">
                      <span>
                        {scale.transport_type === "TCP"
                          ? `tcp://${scale.host ?? "?"}:${scale.port ?? "?"}`
                          : scale.transport_type === "SERIAL"
                            ? `${scale.device_path ?? "/dev/tty*"} (${scale.baud_rate} ${scale.data_bits}${scale.parity[0]}${scale.stop_bits})`
                            : "virtual://in-process"}
                      </span>
                      <span>Frames: {health.frames_parsed}</span>
                      <span>Errors: {health.parse_errors}</span>
                      <span>Reconnects: {health.reconnect_count}</span>
                    </div>
                  </div>

                  <div className="flex items-center gap-1.5">
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid={`scale-tare-${scale.id}`}
                      disabled={
                        !scale.allow_remote_tare_zero ||
                        cmdBusyId === `${scale.id}:tare`
                      }
                      title={
                        scale.allow_remote_tare_zero
                          ? "Send remote Tare (T)"
                          : "Disabled by default for OIML/MID legal-for-trade compliance"
                      }
                      onClick={() => void handleScaleCommand(scale.id, "tare")}
                    >
                      Tare (T)
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid={`scale-zero-${scale.id}`}
                      disabled={
                        !scale.allow_remote_tare_zero ||
                        cmdBusyId === `${scale.id}:zero`
                      }
                      title={
                        scale.allow_remote_tare_zero
                          ? "Send remote Zero (Z)"
                          : "Disabled by default for OIML/MID legal-for-trade compliance"
                      }
                      onClick={() => void handleScaleCommand(scale.id, "zero")}
                    >
                      Zero (Z)
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid={`scale-edit-${scale.id}`}
                      onClick={() => handleEdit(scale)}
                    >
                      <Pencil className="h-3.5 w-3.5" />
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      data-testid={`scale-delete-${scale.id}`}
                      onClick={() => void onDelete(scale.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-[var(--color-safety-red-text)]" />
                    </Button>
                  </div>
                </div>

                {/* Live SSE Telemetry Grid */}
                <div
                  data-testid={`scale-telemetry-${scale.id}`}
                  className="grid grid-cols-2 gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3 sm:grid-cols-4"
                >
                  <div>
                    <div className="text-[10px] uppercase tracking-wider text-[var(--text-muted)]">
                      Net Weight
                    </div>
                    <div className="font-mono text-base font-bold tabular-nums text-[var(--text-primary)]">
                      {reading ? formatMilligrams(reading.net_mg) : "—"}
                    </div>
                    <div className="font-mono text-[10px] text-[var(--text-muted)]">
                      {reading ? `${reading.net_mg} mg` : "awaiting SSE"}
                    </div>
                  </div>
                  <div>
                    <div className="text-[10px] uppercase tracking-wider text-[var(--text-muted)]">
                      Gross
                    </div>
                    <div className="font-mono text-sm font-semibold tabular-nums text-[var(--text-secondary)]">
                      {reading ? formatMilligrams(reading.gross_mg) : "—"}
                    </div>
                    <div className="font-mono text-[10px] text-[var(--text-muted)]">
                      {reading ? `${reading.gross_mg} mg` : ""}
                    </div>
                  </div>
                  <div>
                    <div className="text-[10px] uppercase tracking-wider text-[var(--text-muted)]">
                      Tare
                    </div>
                    <div className="font-mono text-sm font-semibold tabular-nums text-[var(--text-secondary)]">
                      {reading ? formatMilligrams(reading.tare_mg) : "—"}
                    </div>
                    <div className="font-mono text-[10px] text-[var(--text-muted)]">
                      {reading ? `${reading.tare_mg} mg` : ""}
                    </div>
                  </div>
                  <div className="flex flex-col items-start justify-center">
                    <div className="text-[10px] uppercase tracking-wider text-[var(--text-muted)]">
                      Stability
                    </div>
                    {reading ? (
                      <Badge
                        variant={reading.stable ? "optical" : "amber"}
                        className="mt-1"
                      >
                        <Radio className="h-3 w-3" />
                        {reading.stable ? "STABLE" : "MOTION"}
                      </Badge>
                    ) : (
                      <span className="mt-1 font-mono text-xs text-[var(--text-muted)]">
                        NO SIGNAL
                      </span>
                    )}
                  </div>
                </div>

                {/* Last error / Linux dialout & udev permission diagnostics */}
                {showPermissionHint && (
                  <div
                    data-testid={`scale-permission-hint-${scale.id}`}
                    className="flex items-start gap-2.5 rounded-[var(--radius-inner)] border border-[#f59e0b]/40 bg-[#f59e0b]/10 p-3 text-xs text-[var(--color-amber-text)]"
                  >
                    <Terminal className="mt-0.5 h-4 w-4 shrink-0" />
                    <div className="space-y-1">
                      <div className="font-semibold">
                        Linux Serial Port Permission Diagnostic (`dialout` / udev)
                      </div>
                      <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                        {permissionHintText}
                      </p>
                      {health.last_error && (
                        <div className="font-mono text-[11px] text-[var(--color-safety-red-text)]">
                          Last error: {health.last_error}
                        </div>
                      )}
                    </div>
                  </div>
                )}

                {!showPermissionHint && health.last_error && (
                  <div className="flex items-center gap-2 rounded border border-[#ef4444]/30 bg-[#ef4444]/10 px-2.5 py-1.5 font-mono text-[11px] text-[var(--color-safety-red-text)]">
                    <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                    <span>{health.last_error}</span>
                  </div>
                )}
              </SurfaceCard>
            );
          })
        )}
      </div>
    </div>
  );
}
