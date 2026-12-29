import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Badge, Button, trimEndChars } from "@zetik/ui";
import {
  Activity,
  AlertTriangle,
  Check,
  CheckCircle2,
  Copy,
  Database,
  GitBranch,
  OctagonX,
  Pencil,
  PlugZap,
  Plus,
  Trash2,
  Webhook,
} from "lucide-react";

import type { ErpClient } from "../api.js";
import type {
  ErpBridgeStatus,
  ErpConnectorHealth,
  ErpConnectorKind,
  ErpConnectorProfileRecord,
  ErpConnectorStatus,
  ErpFieldMappingRecord,
  ErpFieldMappingRule,
  ErpStatusEvent,
  ErpSubscriptionStateRecord,
  ErpTestConnectionResult,
  ErpTransportMode,
} from "../types.js";

/** Edge API calls the ERP Connectors panel needs. */
export type ErpPanelApi = ErpClient;

export interface ErpPanelProps {
  api: ErpPanelApi;
  /** Status refresh period in milliseconds; SSE events also push live updates. */
  pollMs?: number;
  /** Origin prefix used to format copyable inbound receiver URLs. */
  baseOrigin?: string;
}

/** Safety Red: disconnected / critical ERP connector badge color. */
export const SAFETY_RED_HEX = "#EF4444";

const MAX_ERP_NAME_LEN = 128;
const MAX_ERP_URL_LEN = 1024;
const MAX_ERP_SECRET_REF_LEN = 128;
const MAX_ERP_DOCUMENT_TYPE_LEN = 128;
const MAX_ERP_OPTIONS_JSON_BYTES = 32 * 1024;
const EVENT_LOG_LEN = 8;

const SECRET_REF_RE = /^[A-Za-z0-9_-]+$/;

/** Badge tone of an ERP connector health state. */
export function healthTone(
  health: ErpConnectorHealth,
): "optical" | "amber" | "safety" | "neutral" {
  switch (health) {
    case "CONNECTED":
      return "optical";
    case "DEGRADED":
      return "amber";
    case "DISCONNECTED":
      return "safety";
    case "DISABLED":
      return "neutral";
  }
}

const CONNECTOR_KIND_LABELS: Record<ErpConnectorKind, string> = {
  SAP_IDOC: "SAP S/4HANA & ECC (IDoc)",
  SAP_BC_XOM: "SAP SPAD (BC-XOM CLI)",
  DYNAMICS_BC: "Microsoft Dynamics 365 BC",
  DYNAMICS_FSCM: "Microsoft Dynamics 365 F&SCM",
  SAGE_X3: "Sage X3 (Syracuse)",
};

const TRANSPORT_LABELS: Record<ErpTransportMode, string> = {
  IDOC_XML_HTTP: "IDoc XML-HTTP",
  BC_XOM_CLI: "BC-XOM CLI",
  ODATA_V4: "OData v4 / Webhook",
  CLASSIC_SOAP: "Classic SOAP",
  SYRACUSE_REST: "Syracuse REST",
  XTREM_GRAPHQL: "Xtrem GraphQL",
};

const DEFAULT_TRANSPORT_FOR_KIND: Record<ErpConnectorKind, ErpTransportMode> = {
  SAP_IDOC: "IDOC_XML_HTTP",
  SAP_BC_XOM: "BC_XOM_CLI",
  DYNAMICS_BC: "ODATA_V4",
  DYNAMICS_FSCM: "ODATA_V4",
  SAGE_X3: "CLASSIC_SOAP",
};

/** Derives the copyable inbound receiver URL for inbound-capable connector kinds. */
export function buildInboundReceiverUrl(
  kind: ErpConnectorKind,
  profileId: string,
  baseOrigin: string,
): string | null {
  const origin = trimEndChars(baseOrigin, "/");
  const id = encodeURIComponent(profileId);
  switch (kind) {
    case "SAP_IDOC":
      return `${origin}/api/v1/erp/inbound/sap/idoc/${id}`;
    case "DYNAMICS_BC":
      return `${origin}/api/v1/erp/inbound/dynamics/bc/webhook/${id}`;
    case "DYNAMICS_FSCM":
      return `${origin}/api/v1/erp/inbound/dynamics/fscm/events/${id}`;
    case "SAP_BC_XOM":
    case "SAGE_X3":
      return null;
  }
}

type FieldErrors<K extends string> = Partial<Record<K, string>>;

/** Fields of the ERP connector profile form (never holds plaintext secrets). */
export interface ErpProfileForm {
  name: string;
  connector_kind: ErpConnectorKind;
  transport_mode: ErpTransportMode;
  endpoint_url: string;
  callback_url: string;
  secret_env_ref: string;
  options_json: string;
  enabled: boolean;
}

interface MappingRuleDraft {
  source_path: string;
  target_variable: string;
  default_value: string;
  required: boolean;
}

interface MappingForm {
  profile_id: string;
  document_type: string;
  pool_id: string;
  template_commit_id: string;
  enabled: boolean;
  rules: MappingRuleDraft[];
}

function hasControl(value: string): boolean {
  // eslint-disable-next-line no-control-regex
  return /[\u0000-\u001f\u007f]/.test(value);
}

function utf8Len(value: string): number {
  return new TextEncoder().encode(value).length;
}

function checkBounded(value: string, max: number): string | undefined {
  if (!value.trim()) return "Required.";
  if (utf8Len(value) > max) return `At most ${max} bytes.`;
  if (hasControl(value)) return "Must not contain control characters.";
  return undefined;
}

function checkErpUrl(value: string): string | undefined {
  const basic = checkBounded(value, MAX_ERP_URL_LEN);
  if (basic) return basic;
  if (!(value.startsWith("https://") || value.startsWith("http://") || value.startsWith("/"))) {
    return "Must start with https://, http://, or /.";
  }
  return undefined;
}

/** Client-side checks mirroring `ErpConnectorProfileInput::validate` in `zetik-edge`. */
export function validateErpProfileForm(
  form: ErpProfileForm,
): FieldErrors<keyof ErpProfileForm> {
  const errors: FieldErrors<keyof ErpProfileForm> = {};
  const set = (key: keyof ErpProfileForm, err: string | undefined) => {
    if (err) errors[key] = err;
  };
  set("name", checkBounded(form.name, MAX_ERP_NAME_LEN));
  set("endpoint_url", checkErpUrl(form.endpoint_url));
  if (form.callback_url.trim()) {
    set("callback_url", checkErpUrl(form.callback_url.trim()));
  }
  const secretRef = form.secret_env_ref.trim();
  if (secretRef) {
    const basic = checkBounded(secretRef, MAX_ERP_SECRET_REF_LEN);
    if (basic) {
      errors.secret_env_ref = basic;
    } else if (!SECRET_REF_RE.test(secretRef)) {
      errors.secret_env_ref = "Logical key must contain only ASCII letters, digits, `_`, or `-`.";
    }
  }
  const optionsText = form.options_json.trim() || "{}";
  if (utf8Len(optionsText) > MAX_ERP_OPTIONS_JSON_BYTES) {
    errors.options_json = `At most ${MAX_ERP_OPTIONS_JSON_BYTES} bytes.`;
  } else {
    try {
      const parsed: unknown = JSON.parse(optionsText);
      if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
        errors.options_json = "Must be a valid JSON object.";
      }
    } catch {
      errors.options_json = "Must be a valid JSON object.";
    }
  }
  return errors;
}

function validateMappingForm(form: MappingForm): FieldErrors<keyof MappingForm> {
  const errors: FieldErrors<keyof MappingForm> = {};
  const set = (key: keyof MappingForm, err: string | undefined) => {
    if (err) errors[key] = err;
  };
  set("profile_id", checkBounded(form.profile_id, MAX_ERP_NAME_LEN));
  set("document_type", checkBounded(form.document_type, MAX_ERP_DOCUMENT_TYPE_LEN));
  set("pool_id", checkBounded(form.pool_id, MAX_ERP_NAME_LEN));
  if (form.rules.length === 0) {
    errors.rules = "Add at least one extraction rule.";
  } else {
    for (const rule of form.rules) {
      if (
        checkBounded(rule.source_path, MAX_ERP_URL_LEN) ||
        checkBounded(rule.target_variable, MAX_ERP_NAME_LEN)
      ) {
        errors.rules = "Every rule requires a valid source path and target variable.";
        break;
      }
    }
  }
  return errors;
}

function errorText(err: unknown, fallback: string): string {
  return err instanceof Error && err.message ? err.message : fallback;
}

function emptyProfileForm(): ErpProfileForm {
  return {
    name: "",
    connector_kind: "SAP_IDOC",
    transport_mode: "IDOC_XML_HTTP",
    endpoint_url: "",
    callback_url: "",
    secret_env_ref: "",
    options_json: "{}",
    enabled: true,
  };
}

function emptyMappingForm(profileId = ""): MappingForm {
  return {
    profile_id: profileId,
    document_type: "",
    pool_id: "",
    template_commit_id: "",
    enabled: true,
    rules: [{ source_path: "", target_variable: "", default_value: "", required: false }],
  };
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
  hint,
  error,
  children,
}: {
  id: string;
  label: string;
  hint?: string;
  error?: string | undefined;
  children: ReactNode;
}) {
  return (
    <div className="space-y-1">
      <label htmlFor={id} className={LABEL}>
        {label}
      </label>
      {children}
      {hint ? <p className="text-[11px] text-[var(--text-muted)]">{hint}</p> : null}
      {error ? (
        <p id={`${id}-error`} role="alert" className="text-xs text-[var(--color-safety-red-text)]">
          {error}
        </p>
      ) : null}
    </div>
  );
}

function HealthBadge({ health, testId }: { health: ErpConnectorHealth; testId: string }) {
  const tone = healthTone(health);
  const Icon =
    tone === "safety"
      ? OctagonX
      : tone === "amber"
        ? AlertTriangle
        : tone === "optical"
          ? CheckCircle2
          : Database;
  return (
    <Badge
      variant={tone}
      data-testid={testId}
      data-tone={tone}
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
      {health}
    </Badge>
  );
}

function ConnectorCard({ connector }: { connector: ErpConnectorStatus }) {
  return (
    <div
      data-testid={`erp-connector-${connector.profile_id}`}
      className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3 text-xs"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="font-semibold text-[var(--text-primary)]">{connector.name}</span>
        <HealthBadge health={connector.health} testId={`erp-health-${connector.profile_id}`} />
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-1.5 text-[11px] text-[var(--text-secondary)]">
        <Badge variant="neutral">{CONNECTOR_KIND_LABELS[connector.connector_kind]}</Badge>
        <Badge variant="neutral">{TRANSPORT_LABELS[connector.transport_mode]}</Badge>
      </div>
      <div className="mt-2 flex flex-wrap items-center justify-between gap-2 font-mono text-[11px] text-[var(--text-muted)]">
        <span>Last event: {connector.last_event_at ?? "Never"}</span>
        <span
          data-testid={`erp-errors-${connector.profile_id}`}
          style={connector.error_count > 0 ? { color: SAFETY_RED_HEX } : undefined}
        >
          Errors: {connector.error_count}
        </span>
      </div>
      {connector.last_error ? (
        <p className="mt-1.5 font-mono text-[11px]" style={{ color: SAFETY_RED_HEX }}>
          {connector.last_error}
        </p>
      ) : null}
    </div>
  );
}

/**
 * Edge Fleet Supervision tab for Enterprise ERP Connectors (SAP S/4HANA & ECC,
 * Microsoft Dynamics 365 BC/F&SCM, and Sage X3): live SSE health, profile and
 * field-mapping CRUD with zero plaintext secrets, copyable inbound receiver
 * URLs, and connection probe diagnostics.
 */
export function ErpPanel({ api, pollMs = 5_000, baseOrigin }: ErpPanelProps) {
  const origin =
    baseOrigin ?? (typeof window !== "undefined" ? window.location.origin : "http://127.0.0.1");

  const [status, setStatus] = useState<ErpBridgeStatus | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [live, setLive] = useState(false);
  const [events, setEvents] = useState<ErpStatusEvent[]>([]);

  const [profiles, setProfiles] = useState<ErpConnectorProfileRecord[]>([]);
  const [mappings, setMappings] = useState<ErpFieldMappingRecord[]>([]);
  const [subscriptions, setSubscriptions] = useState<ErpSubscriptionStateRecord[]>([]);

  const [editingProfileId, setEditingProfileId] = useState<string | null>(null);
  const [profileForm, setProfileForm] = useState<ErpProfileForm>(emptyProfileForm);
  const [profileErrors, setProfileErrors] = useState<FieldErrors<keyof ErpProfileForm>>({});

  const [mappingForm, setMappingForm] = useState<MappingForm>(() => emptyMappingForm());
  const [mappingErrors, setMappingErrors] = useState<FieldErrors<keyof MappingForm>>({});

  const [testResults, setTestResults] = useState<Record<string, ErpTestConnectionResult>>({});
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const prevLiveRef = useRef<boolean | null>(null);

  const refreshStatus = useCallback(async () => {
    try {
      setStatus(await api.getErpStatus());
      setStatusError(null);
    } catch (err) {
      setStatusError(errorText(err, "ERP status unavailable."));
    }
  }, [api]);

  const refreshConfig = useCallback(async () => {
    const [p, m, s] = await Promise.allSettled([
      api.listErpProfiles(),
      api.listErpMappings(),
      api.listErpSubscriptions(),
    ]);
    if (p.status === "fulfilled") {
      setProfiles(p.value);
      const firstId = p.value[0]?.id;
      if (firstId) {
        setMappingForm((prev) => (prev.profile_id ? prev : { ...prev, profile_id: firstId }));
      }
    }
    if (m.status === "fulfilled") setMappings(m.value);
    if (s.status === "fulfilled") setSubscriptions(s.value);
  }, [api]);

  useEffect(() => {
    void refreshStatus();
    void refreshConfig();
    const timer = setInterval(() => void refreshStatus(), pollMs);
    return () => clearInterval(timer);
  }, [refreshStatus, refreshConfig, pollMs]);

  useEffect(
    () =>
      api.subscribeErpEvents(
        (event) => {
          setEvents((prev) => [event, ...prev].slice(0, EVENT_LOG_LEN));
          setStatus((prev) => {
            const nextConnector: ErpConnectorStatus = {
              profile_id: event.profile_id,
              name: event.name,
              connector_kind: event.connector_kind,
              transport_mode: event.transport_mode,
              health: event.health,
              last_event_at: event.last_event_at ?? null,
              error_count: event.error_count,
              last_error: event.last_error ?? null,
            };
            if (!prev) {
              return { enabled: true, connectors: [nextConnector] };
            }
            const exists = prev.connectors.some((c) => c.profile_id === event.profile_id);
            return {
              ...prev,
              connectors: exists
                ? prev.connectors.map((c) => (c.profile_id === event.profile_id ? nextConnector : c))
                : [...prev.connectors, nextConnector],
            };
          });
        },
        (connected) => {
          setLive(connected);
          if (connected && prevLiveRef.current === false) {
            // Re-fetch canonical state after an SSE reconnect.
            void refreshStatus();
            void refreshConfig();
          }
          prevLiveRef.current = connected;
        },
      ),
    [api, refreshStatus, refreshConfig],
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

  function handleKindChange(kind: ErpConnectorKind) {
    setProfileForm((prev) => ({
      ...prev,
      connector_kind: kind,
      transport_mode: DEFAULT_TRANSPORT_FOR_KIND[kind],
    }));
  }

  function startEditProfile(record: ErpConnectorProfileRecord) {
    setEditingProfileId(record.id);
    setProfileErrors({});
    setProfileForm({
      name: record.name,
      connector_kind: record.connector_kind,
      transport_mode: record.transport_mode,
      endpoint_url: record.endpoint_url,
      callback_url: record.callback_url ?? "",
      secret_env_ref: record.secret_env_ref ?? "",
      options_json: record.options_json || "{}",
      enabled: record.enabled,
    });
  }

  function cancelEditProfile() {
    setEditingProfileId(null);
    setProfileErrors({});
    setProfileForm(emptyProfileForm());
  }

  function saveProfile(e: FormEvent) {
    e.preventDefault();
    const errors = validateErpProfileForm(profileForm);
    setProfileErrors(errors);
    if (Object.keys(errors).length > 0) return;

    const payload = {
      name: profileForm.name.trim(),
      connector_kind: profileForm.connector_kind,
      transport_mode: profileForm.transport_mode,
      endpoint_url: profileForm.endpoint_url.trim(),
      callback_url: profileForm.callback_url.trim() || null,
      secret_env_ref: profileForm.secret_env_ref.trim() || null,
      options_json: profileForm.options_json.trim() || "{}",
      enabled: profileForm.enabled,
    };

    void run(async () => {
      if (editingProfileId) {
        await api.updateErpProfile(editingProfileId, payload);
        setEditingProfileId(null);
        setProfileForm(emptyProfileForm());
        await refreshConfig();
        void refreshStatus();
        return `ERP profile "${payload.name}" updated.`;
      }
      await api.createErpProfile(payload);
      setProfileForm(emptyProfileForm());
      await refreshConfig();
      void refreshStatus();
      return `ERP profile "${payload.name}" saved.`;
    });
  }

  function saveMapping(e: FormEvent) {
    e.preventDefault();
    const errors = validateMappingForm(mappingForm);
    setMappingErrors(errors);
    if (Object.keys(errors).length > 0) return;

    const rules: ErpFieldMappingRule[] = mappingForm.rules.map((r) => ({
      source_path: r.source_path.trim(),
      target_variable: r.target_variable.trim(),
      default_value: r.default_value.trim() || null,
      required: r.required,
    }));

    const docType = mappingForm.document_type.trim();
    const profileId = mappingForm.profile_id.trim();

    void run(async () => {
      await api.upsertErpMapping({
        profile_id: profileId,
        document_type: docType,
        template_commit_id: mappingForm.template_commit_id.trim() || null,
        pool_id: mappingForm.pool_id.trim(),
        rules,
        enabled: mappingForm.enabled,
      });
      setMappingForm(emptyMappingForm(profileId));
      await refreshConfig();
      return `Field mapping for ${docType} saved.`;
    });
  }

  function handleCopyReceiverUrl(profileId: string, url: string) {
    void navigator.clipboard?.writeText(url).then(() => {
      setCopiedId(profileId);
      setTimeout(() => {
        setCopiedId((cur) => (cur === profileId ? null : cur));
      }, 2_000);
    });
  }

  function handleTestConnection(profile: ErpConnectorProfileRecord) {
    void run(async () => {
      const result = await api.testErpConnection(profile.id);
      setTestResults((prev) => ({ ...prev, [profile.id]: result }));
      await refreshStatus();
      return result.ok
        ? `Connection test for "${profile.name}" succeeded (${result.latency_ms} ms).`
        : `Connection test for "${profile.name}" failed: ${result.diagnostic}`;
    });
  }

  return (
    <div className="space-y-4" data-testid="erp-panel">
      {message ? (
        <p data-testid="erp-message" role="status" className="text-xs text-[var(--color-optical-text)]">
          {message}
        </p>
      ) : null}
      {error ? (
        <p data-testid="erp-error" role="alert" className="text-xs text-[var(--color-safety-red-text)]">
          {error}
        </p>
      ) : null}

      <Section title="Live ERP Connectors" icon={<Activity className="h-4 w-4" />}>
        <div className="mb-3 flex items-center gap-2 text-xs text-[var(--text-secondary)]">
          <Badge variant={live ? "optical" : "neutral"} data-testid="erp-live-indicator">
            {live ? "Live" : "Disconnected"}
          </Badge>
          {status && !status.enabled ? (
            <span className="text-[var(--text-muted)]">
              ERP Bridge runtime inactive (Community build or unlicensed).
            </span>
          ) : null}
        </div>
        {statusError ? (
          <p
            data-testid="erp-status-error"
            role="alert"
            className="text-xs"
            style={{ color: SAFETY_RED_HEX }}
          >
            {statusError}
          </p>
        ) : status && status.connectors.length === 0 ? (
          <p className="text-xs text-[var(--text-secondary)]">
            No ERP connectors configured yet. Add a SAP, Microsoft Dynamics 365, or Sage X3 profile below.
          </p>
        ) : status ? (
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
            {status.connectors.map((c) => (
              <ConnectorCard key={c.profile_id} connector={c} />
            ))}
          </div>
        ) : (
          <p className="text-xs text-[var(--text-secondary)]">Loading ERP connector status...</p>
        )}

        {events.length > 0 ? (
          <ul
            data-testid="erp-event-log"
            className="mt-3 space-y-1 border-t border-[var(--border-subtle)] pt-2 font-mono text-[11px] text-[var(--text-secondary)]"
          >
            {events.map((ev, idx) => (
              <li key={`${ev.profile_id}-${ev.health}-${ev.error_count}-${idx}`}>
                {ev.name} ({ev.connector_kind}) · {ev.health}
                {ev.last_error ? ` · ${ev.last_error}` : ""}
              </li>
            ))}
          </ul>
        ) : null}
      </Section>

      <Section title="Connector Profiles" icon={<Database className="h-4 w-4" />}>
        <form onSubmit={saveProfile} className="space-y-3" noValidate>
          <div className="grid gap-3 sm:grid-cols-3">
            <Field id="erp-profile-name" label="Connector Name" error={profileErrors.name}>
              <input
                id="erp-profile-name"
                className={INPUT}
                placeholder="SAP Plant 01"
                value={profileForm.name}
                onChange={(e) => setProfileForm({ ...profileForm, name: e.target.value })}
              />
            </Field>
            <Field id="erp-profile-kind" label="Connector Kind">
              <select
                id="erp-profile-kind"
                className={INPUT}
                value={profileForm.connector_kind}
                onChange={(e) => handleKindChange(e.target.value as ErpConnectorKind)}
              >
                {(Object.keys(CONNECTOR_KIND_LABELS) as ErpConnectorKind[]).map((k) => (
                  <option key={k} value={k}>
                    {CONNECTOR_KIND_LABELS[k]}
                  </option>
                ))}
              </select>
            </Field>
            <Field id="erp-profile-transport" label="Transport Mode">
              <select
                id="erp-profile-transport"
                className={INPUT}
                value={profileForm.transport_mode}
                onChange={(e) =>
                  setProfileForm({ ...profileForm, transport_mode: e.target.value as ErpTransportMode })
                }
              >
                {(Object.keys(TRANSPORT_LABELS) as ErpTransportMode[]).map((t) => (
                  <option key={t} value={t}>
                    {TRANSPORT_LABELS[t]}
                  </option>
                ))}
              </select>
            </Field>
            <Field id="erp-profile-endpoint" label="Endpoint URL" error={profileErrors.endpoint_url}>
              <input
                id="erp-profile-endpoint"
                className={INPUT}
                placeholder="https://sap.internal.local:8443/idoc"
                value={profileForm.endpoint_url}
                onChange={(e) => setProfileForm({ ...profileForm, endpoint_url: e.target.value })}
              />
            </Field>
            <Field
              id="erp-profile-callback"
              label="Callback URL (optional)"
              error={profileErrors.callback_url}
            >
              <input
                id="erp-profile-callback"
                className={INPUT}
                placeholder="https://sap.internal.local:8443/aleaud"
                value={profileForm.callback_url}
                onChange={(e) => setProfileForm({ ...profileForm, callback_url: e.target.value })}
              />
            </Field>
            <Field
              id="erp-profile-secret-ref"
              label="Logical Secret Reference"
              hint="Logical key name only (e.g. SAP_PLANT_01). Plaintext credentials are never stored."
              error={profileErrors.secret_env_ref}
            >
              <input
                id="erp-profile-secret-ref"
                className={INPUT}
                placeholder="SAP_PLANT_01"
                value={profileForm.secret_env_ref}
                onChange={(e) => setProfileForm({ ...profileForm, secret_env_ref: e.target.value })}
              />
            </Field>
          </div>

          <Field
            id="erp-profile-options"
            label="Protocol Options (JSON object)"
            error={profileErrors.options_json}
          >
            <textarea
              id="erp-profile-options"
              rows={2}
              className={INPUT}
              value={profileForm.options_json}
              onChange={(e) => setProfileForm({ ...profileForm, options_json: e.target.value })}
            />
          </Field>

          <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
            <input
              type="checkbox"
              checked={profileForm.enabled}
              onChange={(e) => setProfileForm({ ...profileForm, enabled: e.target.checked })}
            />
            Connector enabled
          </label>

          <div className="flex flex-wrap gap-2">
            <Button type="submit" variant="primary" size="sm" disabled={busy}>
              {editingProfileId ? "Update Profile" : "Save Profile"}
            </Button>
            {editingProfileId ? (
              <Button type="button" variant="secondary" size="sm" onClick={cancelEditProfile}>
                Cancel Edit
              </Button>
            ) : null}
          </div>
        </form>

        {profiles.length > 0 ? (
          <ul data-testid="erp-profile-list" className="mt-4 space-y-2 text-xs">
            {profiles.map((p) => {
              const receiverUrl = buildInboundReceiverUrl(p.connector_kind, p.id, origin);
              const probe = testResults[p.id];
              return (
                <li
                  key={p.id}
                  data-testid={`erp-profile-item-${p.id}`}
                  className="space-y-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="space-y-0.5">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-semibold text-[var(--text-primary)]">{p.name}</span>
                        <Badge variant="neutral">{CONNECTOR_KIND_LABELS[p.connector_kind]}</Badge>
                        <Badge variant="neutral">{TRANSPORT_LABELS[p.transport_mode]}</Badge>
                        <Badge variant={p.enabled ? "optical" : "neutral"}>
                          {p.enabled ? "Enabled" : "Disabled"}
                        </Badge>
                      </div>
                      <div className="font-mono text-[11px] text-[var(--text-secondary)]">
                        {p.endpoint_url}
                        {p.secret_env_ref ? ` · Secret ref: ${p.secret_env_ref}` : ""}
                      </div>
                    </div>
                    <div className="flex flex-wrap items-center gap-1">
                      <Button
                        type="button"
                        variant="secondary"
                        size="sm"
                        data-testid={`erp-test-connection-${p.id}`}
                        disabled={busy}
                        onClick={() => handleTestConnection(p)}
                      >
                        <PlugZap className="h-3.5 w-3.5" />
                        Test Connection
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        aria-label={`Edit profile ${p.name}`}
                        disabled={busy}
                        onClick={() => startEditProfile(p)}
                      >
                        <Pencil className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        aria-label={`Delete profile ${p.name}`}
                        disabled={busy}
                        onClick={() =>
                          void run(async () => {
                            await api.deleteErpProfile(p.id);
                            await refreshConfig();
                            void refreshStatus();
                            return `ERP profile "${p.name}" deleted.`;
                          })
                        }
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </div>

                  {receiverUrl ? (
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded bg-[var(--surface-1)] px-2 py-1.5 font-mono text-[11px]">
                      <span
                        data-testid={`erp-receiver-url-${p.id}`}
                        className="truncate text-[var(--text-secondary)]"
                      >
                        Receiver URL: {receiverUrl}
                      </span>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        data-testid={`erp-copy-url-${p.id}`}
                        onClick={() => handleCopyReceiverUrl(p.id, receiverUrl)}
                      >
                        {copiedId === p.id ? (
                          <>
                            <Check className="h-3.5 w-3.5" />
                            Copied
                          </>
                        ) : (
                          <>
                            <Copy className="h-3.5 w-3.5" />
                            Copy URL
                          </>
                        )}
                      </Button>
                    </div>
                  ) : null}

                  {probe ? (
                    <p
                      data-testid={`erp-test-result-${p.id}`}
                      className={`font-mono text-[11px] ${
                        probe.ok
                          ? "text-[var(--color-optical-text)]"
                          : "text-[var(--color-safety-red-text)]"
                      }`}
                    >
                      {probe.ok ? "OK" : "FAILED"} · {probe.latency_ms} ms · {probe.diagnostic}
                    </p>
                  ) : null}
                </li>
              );
            })}
          </ul>
        ) : null}
      </Section>

      <Section title="Field Mappings" icon={<GitBranch className="h-4 w-4" />}>
        <form onSubmit={saveMapping} className="space-y-3" noValidate>
          <div className="grid gap-3 sm:grid-cols-4">
            <Field id="erp-mapping-profile" label="Mapping Profile" error={mappingErrors.profile_id}>
              {profiles.length > 0 ? (
                <select
                  id="erp-mapping-profile"
                  className={INPUT}
                  value={mappingForm.profile_id}
                  onChange={(e) => setMappingForm({ ...mappingForm, profile_id: e.target.value })}
                >
                  <option value="">Select a profile...</option>
                  {profiles.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name} ({p.id})
                    </option>
                  ))}
                </select>
              ) : (
                <input
                  id="erp-mapping-profile"
                  className={INPUT}
                  placeholder="erp_..."
                  value={mappingForm.profile_id}
                  onChange={(e) => setMappingForm({ ...mappingForm, profile_id: e.target.value })}
                />
              )}
            </Field>
            <Field
              id="erp-mapping-doctype"
              label="Document / Event Type"
              error={mappingErrors.document_type}
            >
              <input
                id="erp-mapping-doctype"
                className={INPUT}
                placeholder="DELVRY07"
                value={mappingForm.document_type}
                onChange={(e) => setMappingForm({ ...mappingForm, document_type: e.target.value })}
              />
            </Field>
            <Field id="erp-mapping-pool" label="Target Printer Pool ID" error={mappingErrors.pool_id}>
              <input
                id="erp-mapping-pool"
                className={INPUT}
                placeholder="pool_ship"
                value={mappingForm.pool_id}
                onChange={(e) => setMappingForm({ ...mappingForm, pool_id: e.target.value })}
              />
            </Field>
            <Field id="erp-mapping-template" label="Template Commit ID (optional)">
              <input
                id="erp-mapping-template"
                className={INPUT}
                placeholder="sha512 commit id"
                value={mappingForm.template_commit_id}
                onChange={(e) =>
                  setMappingForm({ ...mappingForm, template_commit_id: e.target.value })
                }
              />
            </Field>
          </div>

          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <span className={LABEL}>Extraction Rules</span>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={() =>
                  setMappingForm({
                    ...mappingForm,
                    rules: [
                      ...mappingForm.rules,
                      { source_path: "", target_variable: "", default_value: "", required: false },
                    ],
                  })
                }
              >
                <Plus className="h-3.5 w-3.5" />
                Add Rule
              </Button>
            </div>
            {mappingForm.rules.map((rule, idx) => (
              <div key={idx} className="grid gap-2 sm:grid-cols-4">
                <input
                  aria-label={`Rule ${idx + 1} Source Path`}
                  className={INPUT}
                  placeholder="E1EDL37/EXIDV"
                  value={rule.source_path}
                  onChange={(e) => {
                    const next = mappingForm.rules.map((r, i) =>
                      i === idx ? { ...r, source_path: e.target.value } : r,
                    );
                    setMappingForm({ ...mappingForm, rules: next });
                  }}
                />
                <input
                  aria-label={`Rule ${idx + 1} Target Variable`}
                  className={INPUT}
                  placeholder="sscc"
                  value={rule.target_variable}
                  onChange={(e) => {
                    const next = mappingForm.rules.map((r, i) =>
                      i === idx ? { ...r, target_variable: e.target.value } : r,
                    );
                    setMappingForm({ ...mappingForm, rules: next });
                  }}
                />
                <input
                  aria-label={`Rule ${idx + 1} Default Value`}
                  className={INPUT}
                  placeholder="Default (optional)"
                  value={rule.default_value}
                  onChange={(e) => {
                    const next = mappingForm.rules.map((r, i) =>
                      i === idx ? { ...r, default_value: e.target.value } : r,
                    );
                    setMappingForm({ ...mappingForm, rules: next });
                  }}
                />
                <div className="flex items-center justify-between gap-2">
                  <label className="flex items-center gap-1.5 text-xs text-[var(--text-secondary)]">
                    <input
                      type="checkbox"
                      aria-label={`Rule ${idx + 1} Required`}
                      checked={rule.required}
                      onChange={(e) => {
                        const next = mappingForm.rules.map((r, i) =>
                          i === idx ? { ...r, required: e.target.checked } : r,
                        );
                        setMappingForm({ ...mappingForm, rules: next });
                      }}
                    />
                    Required
                  </label>
                  {mappingForm.rules.length > 1 ? (
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      aria-label={`Remove Rule ${idx + 1}`}
                      onClick={() =>
                        setMappingForm({
                          ...mappingForm,
                          rules: mappingForm.rules.filter((_, i) => i !== idx),
                        })
                      }
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </Button>
                  ) : null}
                </div>
              </div>
            ))}
            {mappingErrors.rules ? (
              <p role="alert" className="text-xs text-[var(--color-safety-red-text)]">
                {mappingErrors.rules}
              </p>
            ) : null}
          </div>

          <Button type="submit" variant="primary" size="sm" disabled={busy}>
            Save Mapping
          </Button>
        </form>

        {mappings.length > 0 ? (
          <ul data-testid="erp-mapping-list" className="mt-4 space-y-1.5 text-xs">
            {mappings.map((m) => (
              <li
                key={m.id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2"
              >
                <span className="font-mono">
                  {m.profile_id} · {m.document_type} → {m.pool_id} ({m.rules.length} rule
                  {m.rules.length === 1 ? "" : "s"})
                </span>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  aria-label={`Delete mapping ${m.document_type}`}
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await api.deleteErpMapping(m.id);
                      await refreshConfig();
                      return `Field mapping ${m.document_type} deleted.`;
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

      {subscriptions.length > 0 ? (
        <Section title="Webhook Subscriptions" icon={<Webhook className="h-4 w-4" />}>
          <ul data-testid="erp-subscription-list" className="space-y-1.5 text-xs">
            {subscriptions.map((sub) => (
              <li
                key={sub.id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 font-mono text-[11px]"
              >
                <span>
                  {sub.profile_id} · {sub.resource} · expires {sub.expiration_date_time}
                </span>
                <Badge
                  variant={
                    sub.last_renewal_status === "ACTIVE"
                      ? "optical"
                      : sub.last_renewal_status === "RENEWING"
                        ? "amber"
                        : "safety"
                  }
                >
                  {sub.last_renewal_status}
                </Badge>
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
    </div>
  );
}
