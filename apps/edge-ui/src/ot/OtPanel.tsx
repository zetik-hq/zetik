import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from "react";
import { Badge, Button } from "@zetik/ui";
import { Activity, AlertTriangle, Camera, Cable, CheckCircle2, OctagonX, Printer, ShieldAlert, ShieldCheck, Trash2 } from "lucide-react";

import type { OtPanelClient } from "../api.js";
import type {
  GradeCAction,
  IsoGrade,
  OtBridgeStatus,
  OtCoderStatus,
  OtHandshakeEvent,
  OtLineStatus,
  OtPlcProfileRecord,
  OtVisionCameraRecord,
  PlcLabelVariable,
  PlcProtocol,
  VisionCameraVendor,
  VisionEscalationPolicy,
} from "../types.js";

/** Edge API calls the OT Lines panel needs. */
export type OtPanelApi = OtPanelClient;

export interface OtPanelProps {
  api: OtPanelApi;
  /** Status refresh period in milliseconds; SSE events also trigger a refresh. */
  pollMs?: number;
}

/** Safety Red: the blocking-alert color of ISO Grades D and F. */
export const SAFETY_RED_HEX = "#EF4444";

/** Longest accepted line identifier, in bytes (`MAX_LINE_ID_LEN`). */
const MAX_LINE_ID_LEN = 64;
/** Longest accepted PLC address, in bytes (`MAX_PLC_ADDRESS_LEN`). */
const MAX_PLC_ADDRESS_LEN = 256;
/** Longest accepted endpoint URL or camera host, in bytes (`MAX_OT_ENDPOINT_LEN`). */
const MAX_OT_ENDPOINT_LEN = 512;
/** Longest accepted camera name, in bytes (`MAX_OT_NAME_LEN`). */
const MAX_OT_NAME_LEN = 128;
/** Handshake events kept in the live log. */
const EVENT_LOG_LEN = 8;

/** Badge tone of an ISO Grade: green A/B, amber C (optical drift), Safety Red D/F. */
export function gradeTone(grade: IsoGrade): "optical" | "amber" | "safety" {
  if (grade === "A" || grade === "B") return "optical";
  if (grade === "C") return "amber";
  return "safety";
}

/** Strict Pharma preset: fail over on the first rejected read. */
export const STRICT_PHARMA_POLICY: VisionEscalationPolicy = {
  grade_c_action: "WARN_ONLY",
  diverter_enabled: false,
  failover_after_consecutive_failures: 1,
};

/**
 * Whether rejected cartons can reach the pallet: no diverter and more than one
 * rejected read tolerated before failover (mirrors `needs_diverter_warning`).
 */
export function needsDiverterWarning(policy: VisionEscalationPolicy): boolean {
  return !policy.diverter_enabled && policy.failover_after_consecutive_failures > 1;
}

const PROTOCOL_LABELS: Record<PlcProtocol, string> = {
  OPC_UA: "OPC-UA",
  MODBUS: "Modbus TCP",
  MODBUS_SERVER: "Modbus TCP Server",
  SPARKPLUG_B: "Sparkplug B",
};

const CODER_LABELS: Record<string, string> = {
  CODER_DOMINO: "Domino",
  CODER_MARKEM: "Markem",
  CODER_VIDEOJET: "Videojet",
};

const VENDOR_LABELS: Record<VisionCameraVendor, string> = {
  COGNEX: "Cognex",
  KEYENCE: "Keyence",
  SICK_COLA_A: "SICK CoLa A",
  SICK_COLA_B: "SICK CoLa B",
  DATALOGIC: "Datalogic",
};

const GRADE_C_LABELS: Record<GradeCAction, string> = {
  WARN_ONLY: "Warn only",
  PAUSE_LINE: "Pause line",
  EJECT_CARTON: "Eject carton",
};

const LABEL_VARIABLES: PlcLabelVariable[] = ["lot", "gtin", "expiry", "serial", "template_id", "job_name"];

type FieldErrors<K extends string> = Partial<Record<K, string>>;

/** Fields of the PLC Handshake Profile form. */
export interface ProfileForm {
  line_id: string;
  protocol: PlcProtocol;
  endpoint_url: string;
  pool_id: string;
  trigger_seq: string;
  ack_seq: string;
  reject_code: string;
  line_stop: string;
  variables: Partial<Record<PlcLabelVariable, string>>;
}

/** Fields of the vision camera form. */
export interface CameraForm {
  line_id: string;
  name: string;
  vendor: VisionCameraVendor;
  host: string;
  port: string;
  printer_endpoint_id: string;
}

function hasControl(value: string): boolean {
  // eslint-disable-next-line no-control-regex
  return /[\u0000-\u001f\u007f]/.test(value);
}

function checkField(value: string, max: number): string | undefined {
  if (!value.trim()) return "Required.";
  if (new TextEncoder().encode(value).length > max) return `At most ${max} bytes.`;
  if (hasControl(value)) return "Must not contain control characters.";
  return undefined;
}

const SPARKPLUG = /^[^\s/:]+:\d{1,5}\/[^\s/]+\/[^\s/]+$/;

function isValidModbusHostPort(url: string): boolean {
  if (url.includes("://") || url.includes("/") || /\s/.test(url)) return false;
  const bracketed = /^\[([0-9a-fA-F:.]+)\]:(\d{1,5})$/.exec(url);
  if (bracketed) {
    const host = bracketed[1];
    const port = bracketed[2];
    return host !== undefined && host.includes(":") && port !== undefined && parsePort(port) !== null;
  }
  const plain = /^([^\s/:[\]]+):(\d{1,5})$/.exec(url);
  if (!plain) return false;
  const port = plain[2];
  return port !== undefined && parsePort(port) !== null;
}

function endpointError(protocol: PlcProtocol, url: string): string | undefined {
  const basic = checkField(url, MAX_OT_ENDPOINT_LEN);
  if (basic) return basic;
  switch (protocol) {
    case "OPC_UA":
      return url.startsWith("opc.tcp://") ? undefined : "OPC-UA endpoints start with opc.tcp://";
    case "MODBUS":
    case "MODBUS_SERVER":
      return isValidModbusHostPort(url)
        ? undefined
        : "Modbus TCP endpoints are host:port or [ipv6]:port (port 1-65535).";
    case "SPARKPLUG_B":
      return SPARKPLUG.test(url) ? undefined : "Sparkplug B endpoints are host:port/group/node.";
  }
}

/** Client-side checks mirroring the edge's PLC profile validation. */
export function validateProfileForm(form: ProfileForm): FieldErrors<keyof ProfileForm> {
  const errors: FieldErrors<keyof ProfileForm> = {};
  const set = (key: keyof ProfileForm, error: string | undefined) => {
    if (error) errors[key] = error;
  };
  set("line_id", checkField(form.line_id, MAX_LINE_ID_LEN));
  set("endpoint_url", endpointError(form.protocol, form.endpoint_url));
  if (form.pool_id.trim()) set("pool_id", checkField(form.pool_id, MAX_LINE_ID_LEN));
  set("trigger_seq", checkField(form.trigger_seq, MAX_PLC_ADDRESS_LEN));
  set("ack_seq", checkField(form.ack_seq, MAX_PLC_ADDRESS_LEN));
  set("reject_code", checkField(form.reject_code, MAX_PLC_ADDRESS_LEN));
  set("line_stop", checkField(form.line_stop, MAX_PLC_ADDRESS_LEN));
  for (const address of Object.values(form.variables)) {
    if (address && address.trim()) set("variables", checkField(address, MAX_PLC_ADDRESS_LEN));
  }
  return errors;
}

function parsePort(value: string): number | null {
  if (!/^\d+$/.test(value.trim())) return null;
  const port = Number(value);
  return port >= 1 && port <= 65_535 ? port : null;
}

/** Client-side checks mirroring the edge's camera validation. */
export function validateCameraForm(form: CameraForm): FieldErrors<keyof CameraForm> {
  const errors: FieldErrors<keyof CameraForm> = {};
  const set = (key: keyof CameraForm, error: string | undefined) => {
    if (error) errors[key] = error;
  };
  set("line_id", checkField(form.line_id, MAX_LINE_ID_LEN));
  set("name", checkField(form.name, MAX_OT_NAME_LEN));
  set("host", checkField(form.host, MAX_OT_ENDPOINT_LEN));
  if (parsePort(form.port) === null) errors.port = "Port must be between 1 and 65535.";
  if (form.printer_endpoint_id.trim()) {
    set("printer_endpoint_id", checkField(form.printer_endpoint_id, MAX_LINE_ID_LEN));
  }
  return errors;
}

function thresholdError(value: string): string | undefined {
  if (!/^\d+$/.test(value.trim())) return "Failover threshold must be between 1 and 255.";
  const n = Number(value);
  return n >= 1 && n <= 255 ? undefined : "Failover threshold must be between 1 and 255.";
}

function errorText(err: unknown, fallback: string): string {
  return err instanceof Error && err.message ? err.message : fallback;
}

function Section({ title, icon, children }: { title: string; icon: ReactNode; children: ReactNode }) {
  return (
    <section className="rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-4">
      <h2 className="mb-3 flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
        {icon}
        {title}
      </h2>
      {children}
    </section>
  );
}

const INPUT =
  "w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs";
const LABEL = "block text-xs font-medium text-[var(--text-secondary)]";

function Field({
  id,
  label,
  error,
  children,
}: {
  id: string;
  label: string;
  error?: string | undefined;
  children: ReactNode;
}) {
  return (
    <div className="space-y-1">
      <label htmlFor={id} className={LABEL}>
        {label}
      </label>
      {children}
      {error ? (
        <p id={`${id}-error`} role="alert" className="text-xs text-[var(--color-safety-red-text)]">
          {error}
        </p>
      ) : null}
    </div>
  );
}

/** Color-coded ISO Grade badge; D and F render on solid Safety Red. */
export function GradeBadge({ grade, testId }: { grade: IsoGrade | null; testId?: string }) {
  if (grade === null) {
    return (
      <Badge variant="neutral" data-testid={testId} data-tone="none">
        No read
      </Badge>
    );
  }
  const tone = gradeTone(grade);
  const Icon = tone === "safety" ? OctagonX : tone === "amber" ? AlertTriangle : CheckCircle2;
  const title =
    tone === "safety"
      ? "Blocking alert: grade below release threshold"
      : tone === "amber"
        ? "Optical drift warning"
        : "Grade within specification";
  return (
    <Badge
      variant={tone}
      data-testid={testId}
      data-tone={tone}
      title={title}
      aria-label={`ISO Grade ${grade}`}
      style={
        tone === "safety"
          ? {
              backgroundColor: SAFETY_RED_HEX,
              borderColor: SAFETY_RED_HEX,
              color: "var(--color-thermal-orange-ink)",
            }
          : undefined
      }
    >
      <Icon className="h-3 w-3" aria-hidden="true" />
      ISO {grade}
    </Badge>
  );
}

function ConsumableBar({ label, percent }: { label: string; percent: number }) {
  const clamped = Math.max(0, Math.min(100, percent));
  const low = clamped < 15;
  return (
    <div className="space-y-0.5">
      <div className="flex justify-between text-[11px] text-[var(--text-secondary)]">
        <span>{label}</span>
        <span className="font-mono">{clamped}%</span>
      </div>
      <div
        role="meter"
        aria-label={`${label} ${clamped}%`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={clamped}
        className="h-1.5 overflow-hidden rounded-full bg-[var(--surface-2)]"
      >
        <div
          className="h-full rounded-full"
          style={{ width: `${clamped}%`, backgroundColor: low ? SAFETY_RED_HEX : "#10b981" }}
        />
      </div>
    </div>
  );
}

function coderVariant(state: OtCoderStatus["state"]) {
  if (state === "FAULT") return "safety" as const;
  if (state === "PRINTING") return "amber" as const;
  return "optical" as const;
}

function CoderCard({ lineId, coder }: { lineId: string; coder: OtCoderStatus }) {
  return (
    <div
      data-testid={`ot-coder-${lineId}`}
      className="space-y-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-2)] p-3"
    >
      <div className="flex items-center justify-between gap-2">
        <span className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
          <Printer className="h-3.5 w-3.5" />
          {CODER_LABELS[coder.protocol] ?? coder.protocol}
        </span>
        <Badge variant={coderVariant(coder.state)}>
          {coder.state === "FAULT" ? (
            <OctagonX className="h-3 w-3" aria-hidden="true" />
          ) : coder.state === "PRINTING" ? (
            <AlertTriangle className="h-3 w-3" aria-hidden="true" />
          ) : (
            <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
          )}
          {coder.state}
        </Badge>
      </div>
      <p className="font-mono text-[11px] text-[var(--text-muted)]">{coder.endpoint_id}</p>
      {coder.ink_percent != null ? <ConsumableBar label="Ink" percent={coder.ink_percent} /> : null}
      {coder.makeup_percent != null ? <ConsumableBar label="Makeup" percent={coder.makeup_percent} /> : null}
      {coder.ribbon_percent != null ? <ConsumableBar label="Ribbon" percent={coder.ribbon_percent} /> : null}
      {coder.fault_code ? (
        <p className="text-xs">
          Fault code <span className="font-mono font-semibold text-[var(--color-safety-red-text)]">{coder.fault_code}</span>
        </p>
      ) : null}
    </div>
  );
}

function LineCard({ line }: { line: OtLineStatus }) {
  return (
    <article
      data-testid={`ot-line-${line.line_id}`}
      className="space-y-3 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3"
    >
      <div className="flex items-start justify-between gap-2">
        <div>
          <p className="font-mono text-sm font-semibold text-[var(--text-primary)]">{line.line_id}</p>
          <p className="text-xs text-[var(--text-secondary)]">{PROTOCOL_LABELS[line.protocol] ?? line.protocol}</p>
        </div>
        <GradeBadge grade={line.last_vision_grade} testId={`ot-grade-${line.line_id}`} />
      </div>
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <Badge variant={line.plc_connected ? "optical" : "safety"}>
          <Cable className="h-3 w-3" />
          {line.plc_connected ? "PLC connected" : "PLC offline"}
        </Badge>
        <span
          data-testid={`ot-failures-${line.line_id}`}
          className="text-[var(--text-secondary)]"
        >
          Consecutive failures: <span className="font-mono">{line.consecutive_failures}</span>
        </span>
      </div>
      {line.coder ? <CoderCard lineId={line.line_id} coder={line.coder} /> : null}
    </article>
  );
}

const DEFAULT_PROFILE: ProfileForm = {
  line_id: "",
  protocol: "OPC_UA",
  endpoint_url: "",
  pool_id: "",
  trigger_seq: "ns=2;s=Line1.TriggerSeq",
  ack_seq: "ns=2;s=Line1.AckSeq",
  reject_code: "ns=2;s=Line1.RejectCode",
  line_stop: "ns=2;s=Line1.LineStop",
  variables: { lot: "ns=2;s=Line1.Lot", serial: "ns=2;s=Line1.Serial" },
};

const DEFAULT_CAMERA: CameraForm = {
  line_id: "",
  name: "",
  vendor: "KEYENCE",
  host: "",
  port: "",
  printer_endpoint_id: "",
};

/**
 * OT Lines tab: live PLC and Inline Coder status with color-coded ISO Grades,
 * the PLC Handshake Profile and vision camera forms, and the per-line
 * VisionEscalationPolicy editor with the Strict Pharma preset.
 */
export function OtPanel({ api, pollMs = 3_000 }: OtPanelProps) {
  const [status, setStatus] = useState<OtBridgeStatus | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [live, setLive] = useState(false);
  const [events, setEvents] = useState<OtHandshakeEvent[]>([]);
  const [profiles, setProfiles] = useState<OtPlcProfileRecord[]>([]);
  const [cameras, setCameras] = useState<OtVisionCameraRecord[]>([]);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const [profile, setProfile] = useState<ProfileForm>(DEFAULT_PROFILE);
  const [profileErrors, setProfileErrors] = useState<FieldErrors<keyof ProfileForm>>({});
  const [camera, setCamera] = useState<CameraForm>(DEFAULT_CAMERA);
  const [cameraErrors, setCameraErrors] = useState<FieldErrors<keyof CameraForm>>({});
  const [policyLine, setPolicyLine] = useState("");
  const [policy, setPolicy] = useState<VisionEscalationPolicy>({
    grade_c_action: "WARN_ONLY",
    diverter_enabled: false,
    failover_after_consecutive_failures: 3,
  });
  const [threshold, setThreshold] = useState("3");
  const [policyError, setPolicyError] = useState<string | null>(null);

  const refreshStatus = useCallback(async () => {
    try {
      setStatus(await api.getOtStatus());
      setStatusError(null);
    } catch (err) {
      setStatusError(errorText(err, "OT status unavailable."));
    }
  }, [api]);

  const refreshConfig = useCallback(async () => {
    const [p, c] = await Promise.allSettled([api.listOtProfiles(), api.listOtCameras()]);
    if (p.status === "fulfilled") setProfiles(p.value);
    if (c.status === "fulfilled") setCameras(c.value);
  }, [api]);

  useEffect(() => {
    void refreshStatus();
    void refreshConfig();
    const timer = setInterval(() => void refreshStatus(), pollMs);
    return () => clearInterval(timer);
  }, [refreshStatus, refreshConfig, pollMs]);

  useEffect(
    () =>
      api.subscribeOtEvents((event) => {
        setEvents((prev) => [event, ...prev].slice(0, EVENT_LOG_LEN));
        const grade = event.grade;
        if (grade) {
          setStatus((prev) =>
            prev
              ? {
                  ...prev,
                  lines: prev.lines.map((line) =>
                    line.line_id === event.line_id ? { ...line, last_vision_grade: grade } : line,
                  ),
                }
              : prev,
          );
        }
        if (event.phase === "ACK_SEQ" || event.phase === "REJECT_CODE" || event.phase === "LINE_STOP") {
          void refreshStatus();
        }
      }, setLive),
    [api, refreshStatus],
  );

  async function run(op: () => Promise<string>) {
    setBusy(true);
    setMessage(null);
    setError(null);
    try {
      setMessage(await op());
    } catch (err) {
      setError(errorText(err, "Request failed."));
    } finally {
      setBusy(false);
    }
  }

  function saveProfile(e: FormEvent) {
    e.preventDefault();
    const errors = validateProfileForm(profile);
    setProfileErrors(errors);
    if (Object.keys(errors).length > 0) return;
    const variables: Partial<Record<PlcLabelVariable, string>> = {};
    for (const key of LABEL_VARIABLES) {
      const address = profile.variables[key]?.trim();
      if (address) variables[key] = address;
    }
    const lineId = profile.line_id.trim();
    void run(async () => {
      await api.createOtProfile({
        endpoint_url: profile.endpoint_url.trim(),
        pool_id: profile.pool_id.trim() || null,
        profile: {
          line_id: lineId,
          protocol: profile.protocol,
          trigger_seq: profile.trigger_seq.trim(),
          ack_seq: profile.ack_seq.trim(),
          reject_code: profile.reject_code.trim(),
          line_stop: profile.line_stop.trim(),
          variables,
        },
        enabled: true,
      });
      await refreshConfig();
      void refreshStatus();
      return `Profile for ${lineId} saved.`;
    });
  }

  function saveCamera(e: FormEvent) {
    e.preventDefault();
    const errors = validateCameraForm(camera);
    setCameraErrors(errors);
    if (Object.keys(errors).length > 0) return;
    const name = camera.name.trim();
    void run(async () => {
      await api.createOtCamera({
        line_id: camera.line_id.trim(),
        name,
        vendor: camera.vendor,
        host: camera.host.trim(),
        port: Number(camera.port),
        printer_endpoint_id: camera.printer_endpoint_id.trim() || null,
        enabled: true,
      });
      await refreshConfig();
      return `Camera "${name}" added.`;
    });
  }

  function loadPolicy() {
    const lineId = policyLine.trim();
    const lineError = checkField(lineId, MAX_LINE_ID_LEN);
    if (lineError) {
      setPolicyError(`Line ID: ${lineError}`);
      return;
    }
    setPolicyError(null);
    void run(async () => {
      const record = await api.getOtEscalationPolicy(lineId);
      setPolicy(record.policy);
      setThreshold(String(record.policy.failover_after_consecutive_failures));
      return `Policy for ${lineId} loaded.`;
    });
  }

  function persistPolicy(next: VisionEscalationPolicy, successLabel: string) {
    const lineId = policyLine.trim();
    const lineError = checkField(lineId, MAX_LINE_ID_LEN);
    if (lineError) {
      setPolicyError(`Line ID: ${lineError}`);
      return;
    }
    setPolicyError(null);
    void run(async () => {
      const record = await api.putOtEscalationPolicy(lineId, next);
      setPolicy(record.policy);
      setThreshold(String(record.policy.failover_after_consecutive_failures));
      return `${successLabel} saved for ${lineId}.`;
    });
  }

  function savePolicy(e: FormEvent) {
    e.preventDefault();
    const tError = thresholdError(threshold);
    if (tError) {
      setPolicyError(tError);
      return;
    }
    persistPolicy({ ...policy, failover_after_consecutive_failures: Number(threshold) }, "Escalation policy");
  }

  function applyStrictPharma() {
    setPolicy(STRICT_PHARMA_POLICY);
    setThreshold("1");
    persistPolicy(STRICT_PHARMA_POLICY, "Strict Pharma policy");
  }

  const thresholdValue = thresholdError(threshold) ? null : Number(threshold);
  const showDiverterWarning =
    thresholdValue !== null &&
    needsDiverterWarning({ ...policy, failover_after_consecutive_failures: thresholdValue });

  return (
    <div className="space-y-4" data-testid="ot-panel">
      {message ? (
        <p data-testid="ot-message" role="status" className="text-xs text-[var(--color-optical-text)]">
          {message}
        </p>
      ) : null}
      {error ? (
        <p data-testid="ot-error" role="alert" className="text-xs text-[var(--color-safety-red-text)]">
          {error}
        </p>
      ) : null}

      <Section title="Live OT Lines" icon={<Activity className="h-4 w-4" />}>
        <div className="mb-3 flex items-center gap-2 text-xs text-[var(--text-secondary)]">
          <Badge variant={live ? "optical" : "neutral"} data-testid="ot-live-indicator">
            {live ? "Live" : "Polling"}
          </Badge>
          <span>Grades: A/B in spec, C optical drift warning, D/F blocking alert.</span>
        </div>
        {statusError ? <p className="text-xs text-[var(--color-safety-red-text)]">{statusError}</p> : null}
        {status && !status.enabled ? (
          <p className="text-xs text-[var(--text-secondary)]">
            OT Bridge is disabled: this edge has no Enterprise OT capability.
          </p>
        ) : null}
        {status && status.enabled && status.lines.length === 0 ? (
          <p className="text-xs text-[var(--text-secondary)]">No OT line is running. Add a PLC Handshake Profile below.</p>
        ) : null}
        {status && status.lines.length > 0 ? (
          <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
            {status.lines.map((line) => (
              <LineCard key={line.line_id} line={line} />
            ))}
          </div>
        ) : null}
        <ol data-testid="ot-event-log" className="mt-3 space-y-0.5 font-mono text-[11px] text-[var(--text-muted)]">
          {events.map((event, idx) => (
            <li key={`${event.line_id}-${event.trigger_seq}-${event.phase}-${idx}`}>
              {event.line_id} #{event.trigger_seq} {event.phase}
              {event.grade ? ` ${event.grade}` : ""}
              {event.reject_code != null ? ` reject=${event.reject_code}` : ""}
              {event.replayed ? " (replayed)" : ""}
            </li>
          ))}
        </ol>
      </Section>

      <Section title="Vision Escalation Policy" icon={<ShieldCheck className="h-4 w-4" />}>
        <form onSubmit={savePolicy} className="space-y-3" noValidate>
          <div className="grid gap-3 sm:grid-cols-4">
            <Field id="ot-policy-line" label="Policy Line ID">
              <input
                id="ot-policy-line"
                className={INPUT}
                value={policyLine}
                onChange={(e) => setPolicyLine(e.target.value)}
              />
            </Field>
            <Field id="ot-policy-grade-c" label="Grade C Action">
              <select
                id="ot-policy-grade-c"
                className={INPUT}
                value={policy.grade_c_action}
                onChange={(e) => setPolicy({ ...policy, grade_c_action: e.target.value as GradeCAction })}
              >
                {(Object.keys(GRADE_C_LABELS) as GradeCAction[]).map((action) => (
                  <option key={action} value={action}>
                    {GRADE_C_LABELS[action]}
                  </option>
                ))}
              </select>
            </Field>
            <Field id="ot-policy-threshold" label="Failover After Consecutive Failures">
              <input
                id="ot-policy-threshold"
                type="number"
                min={1}
                max={255}
                className={INPUT}
                value={threshold}
                onChange={(e) => setThreshold(e.target.value)}
              />
            </Field>
            <div className="flex items-end gap-2 pb-1.5">
              <input
                id="ot-policy-diverter"
                type="checkbox"
                checked={policy.diverter_enabled}
                onChange={(e) => setPolicy({ ...policy, diverter_enabled: e.target.checked })}
              />
              <label htmlFor="ot-policy-diverter" className={LABEL}>
                Reject Diverter Installed
              </label>
            </div>
          </div>
          {showDiverterWarning ? (
            <div
              data-testid="diverter-less-warning"
              role="alert"
              className="flex items-start gap-2 rounded-[var(--radius-inner)] border p-3 text-xs"
              style={{ borderColor: SAFETY_RED_HEX, color: SAFETY_RED_HEX }}
            >
              <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" />
              <span>
                No reject diverter and failover only after {thresholdValue} consecutive failures: up to{" "}
                {(thresholdValue ?? 1) - 1} rejected carton(s) can reach the pallet. Apply Strict Pharma
                (threshold = 1) or install a diverter.
              </span>
            </div>
          ) : null}
          {policyError ? (
            <p role="alert" className="text-xs text-[var(--color-safety-red-text)]">
              {policyError}
            </p>
          ) : null}
          <div className="flex flex-wrap gap-2">
            <Button type="button" variant="secondary" size="sm" disabled={busy} onClick={loadPolicy}>
              Load Policy
            </Button>
            <Button type="submit" variant="primary" size="sm" disabled={busy}>
              Save Policy
            </Button>
            <Button type="button" variant="secondary" size="sm" disabled={busy} onClick={applyStrictPharma}>
              <ShieldCheck className="h-3.5 w-3.5" />
              Apply Strict Pharma (threshold = 1)
            </Button>
          </div>
        </form>
      </Section>

      <Section title="PLC Handshake Profiles" icon={<Cable className="h-4 w-4" />}>
        <form onSubmit={saveProfile} className="space-y-3" noValidate>
          <div className="grid gap-3 sm:grid-cols-4">
            <Field id="ot-profile-line" label="Profile Line ID" error={profileErrors.line_id}>
              <input
                id="ot-profile-line"
                className={INPUT}
                value={profile.line_id}
                onChange={(e) => setProfile({ ...profile, line_id: e.target.value })}
              />
            </Field>
            <Field id="ot-profile-protocol" label="PLC Protocol">
              <select
                id="ot-profile-protocol"
                className={INPUT}
                value={profile.protocol}
                onChange={(e) => setProfile({ ...profile, protocol: e.target.value as PlcProtocol })}
              >
                {(Object.keys(PROTOCOL_LABELS) as PlcProtocol[]).map((p) => (
                  <option key={p} value={p}>
                    {PROTOCOL_LABELS[p]}
                  </option>
                ))}
              </select>
            </Field>
            <Field id="ot-profile-endpoint" label="PLC Endpoint" error={profileErrors.endpoint_url}>
              <input
                id="ot-profile-endpoint"
                className={INPUT}
                placeholder={
                  profile.protocol === "OPC_UA"
                    ? "opc.tcp://10.0.0.5:4840/zetik"
                    : profile.protocol === "MODBUS"
                      ? "10.0.0.5:502"
                      : profile.protocol === "MODBUS_SERVER"
                        ? "127.0.0.1:502"
                        : "broker:1883/group/node"
                }
                value={profile.endpoint_url}
                onChange={(e) => setProfile({ ...profile, endpoint_url: e.target.value })}
              />
            </Field>
            <Field id="ot-profile-pool" label="Printer Pool ID" error={profileErrors.pool_id}>
              <input
                id="ot-profile-pool"
                className={INPUT}
                value={profile.pool_id}
                onChange={(e) => setProfile({ ...profile, pool_id: e.target.value })}
              />
            </Field>
            {(
              [
                ["trigger_seq", "Trigger Seq Address"],
                ["ack_seq", "Ack Seq Address"],
                ["reject_code", "Reject Code Address"],
                ["line_stop", "Line Stop Address"],
              ] as const
            ).map(([key, label]) => (
              <Field key={key} id={`ot-profile-${key}`} label={label} error={profileErrors[key]}>
                <input
                  id={`ot-profile-${key}`}
                  className={INPUT}
                  value={profile[key]}
                  onChange={(e) => setProfile({ ...profile, [key]: e.target.value })}
                />
              </Field>
            ))}
            {LABEL_VARIABLES.map((variable) => (
              <Field key={variable} id={`ot-profile-var-${variable}`} label={`Variable ${variable}`}>
                <input
                  id={`ot-profile-var-${variable}`}
                  className={INPUT}
                  value={profile.variables[variable] ?? ""}
                  onChange={(e) =>
                    setProfile({ ...profile, variables: { ...profile.variables, [variable]: e.target.value } })
                  }
                />
              </Field>
            ))}
          </div>
          {profileErrors.variables ? (
            <p role="alert" className="text-xs text-[var(--color-safety-red-text)]">
              Variables: {profileErrors.variables}
            </p>
          ) : null}
          <Button type="submit" variant="primary" size="sm" disabled={busy}>
            Save Profile
          </Button>
        </form>
        {profiles.length > 0 ? (
          <ul data-testid="ot-profile-list" className="mt-3 space-y-1 text-xs">
            {profiles.map((p) => (
              <li key={p.id} className="flex items-center justify-between gap-2">
                <span className="font-mono">
                  {p.line_id} · {PROTOCOL_LABELS[p.protocol]} · {p.endpoint_url}
                  {p.pool_id ? ` · ${p.pool_id}` : ""}
                </span>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  aria-label={`Delete profile ${p.line_id}`}
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await api.deleteOtProfile(p.line_id);
                      await refreshConfig();
                      return `Profile for ${p.line_id} deleted.`;
                    })
                  }
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </li>
            ))}
          </ul>
        ) : null}
      </Section>

      <Section title="Vision Camera Endpoints" icon={<Camera className="h-4 w-4" />}>
        <form onSubmit={saveCamera} className="space-y-3" noValidate>
          <div className="grid gap-3 sm:grid-cols-3">
            <Field id="ot-camera-line" label="Camera Line ID" error={cameraErrors.line_id}>
              <input
                id="ot-camera-line"
                className={INPUT}
                value={camera.line_id}
                onChange={(e) => setCamera({ ...camera, line_id: e.target.value })}
              />
            </Field>
            <Field id="ot-camera-name" label="Camera Name" error={cameraErrors.name}>
              <input
                id="ot-camera-name"
                className={INPUT}
                value={camera.name}
                onChange={(e) => setCamera({ ...camera, name: e.target.value })}
              />
            </Field>
            <Field id="ot-camera-vendor" label="Camera Vendor">
              <select
                id="ot-camera-vendor"
                className={INPUT}
                value={camera.vendor}
                onChange={(e) => setCamera({ ...camera, vendor: e.target.value as VisionCameraVendor })}
              >
                {(Object.keys(VENDOR_LABELS) as VisionCameraVendor[]).map((v) => (
                  <option key={v} value={v}>
                    {VENDOR_LABELS[v]}
                  </option>
                ))}
              </select>
            </Field>
            <Field id="ot-camera-host" label="Camera Host" error={cameraErrors.host}>
              <input
                id="ot-camera-host"
                className={INPUT}
                value={camera.host}
                onChange={(e) => setCamera({ ...camera, host: e.target.value })}
              />
            </Field>
            <Field id="ot-camera-port" label="Camera Port" error={cameraErrors.port}>
              <input
                id="ot-camera-port"
                inputMode="numeric"
                className={INPUT}
                value={camera.port}
                onChange={(e) => setCamera({ ...camera, port: e.target.value })}
              />
            </Field>
            <Field id="ot-camera-printer" label="Graded Printer ID" error={cameraErrors.printer_endpoint_id}>
              <input
                id="ot-camera-printer"
                className={INPUT}
                value={camera.printer_endpoint_id}
                onChange={(e) => setCamera({ ...camera, printer_endpoint_id: e.target.value })}
              />
            </Field>
          </div>
          <Button type="submit" variant="primary" size="sm" disabled={busy}>
            Add Camera
          </Button>
        </form>
        {cameras.length > 0 ? (
          <ul data-testid="ot-camera-list" className="mt-3 space-y-1 text-xs">
            {cameras.map((c) => (
              <li key={c.id} className="flex items-center justify-between gap-2">
                <span className="font-mono">
                  {c.line_id} · {c.name} · {VENDOR_LABELS[c.vendor]} · {c.host}:{c.port}
                </span>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  aria-label={`Delete camera ${c.name}`}
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await api.deleteOtCamera(c.id);
                      await refreshConfig();
                      return `Camera "${c.name}" deleted.`;
                    })
                  }
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </li>
            ))}
          </ul>
        ) : null}
      </Section>
    </div>
  );
}
