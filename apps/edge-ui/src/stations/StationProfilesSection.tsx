import { useState, type FormEvent } from "react";
import {
  Check,
  Copy,
  ExternalLink,
  Pencil,
  Plus,
  Scale,
  ShieldCheck,
  Trash2,
  X,
} from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type {
  PoolOverview,
  ScaleWithHealth,
  StationProfileRecord,
  TemplateRecord,
  UpsertStationProfileInput,
} from "../types.js";
import { buildStationKioskUrl, DEFAULT_REPRINT_REASONS } from "./constants.js";

export interface StationProfilesSectionProps {
  profiles: StationProfileRecord[];
  templates: TemplateRecord[];
  pools: PoolOverview[];
  scales: ScaleWithHealth[];
  onCreate: (input: UpsertStationProfileInput) => Promise<StationProfileRecord>;
  onUpdate: (
    id: string,
    input: UpsertStationProfileInput,
  ) => Promise<StationProfileRecord>;
  onDelete: (id: string) => Promise<void>;
}

interface ProfileFormState {
  name: string;
  templateId: string;
  poolId: string;
  scaleId: string;
  visibleFieldsText: string;
  autoPrintEnabled: boolean;
  debounceMs: string;
  minWeightMg: string;
  zeroReturnMg: string;
  matchPreEnabled: boolean;
  matchPostEnabled: boolean;
  allowRemoteTareZero: boolean;
  reprintReasons: string[];
  newReasonCode: string;
  maxReprintsPerJob: string;
}

function createInitialForm(
  templates: TemplateRecord[],
  pools: PoolOverview[],
): ProfileFormState {
  return {
    name: "",
    templateId: templates[0]?.id ?? "",
    poolId: pools[0]?.pool.id ?? "",
    scaleId: "",
    visibleFieldsText: "lot, best_before",
    autoPrintEnabled: false,
    debounceMs: "500",
    minWeightMg: "50000",
    zeroReturnMg: "5000",
    matchPreEnabled: false,
    matchPostEnabled: false,
    allowRemoteTareZero: false,
    reprintReasons: [...DEFAULT_REPRINT_REASONS],
    newReasonCode: "",
    maxReprintsPerJob: "",
  };
}

function profileToForm(profile: StationProfileRecord): ProfileFormState {
  const auto = profile.auto_print_config ?? {};
  const match = profile.match_verify_config ?? {};
  return {
    name: profile.name,
    templateId: profile.template_id,
    poolId: profile.pool_id,
    scaleId: profile.scale_id ?? "",
    visibleFieldsText: profile.visible_fields.join(", "),
    autoPrintEnabled: Boolean(auto.enabled),
    debounceMs: String(typeof auto.debounce_ms === "number" ? auto.debounce_ms : 500),
    minWeightMg: String(
      typeof auto.min_weight_mg === "number" ? auto.min_weight_mg : 50000,
    ),
    zeroReturnMg: String(
      typeof auto.zero_return_mg === "number" ? auto.zero_return_mg : 5000,
    ),
    matchPreEnabled: Boolean(match.pre_print_enabled),
    matchPostEnabled: Boolean(match.post_print_enabled),
    allowRemoteTareZero: profile.allow_remote_tare_zero,
    reprintReasons:
      profile.reprint_reasons.length > 0
        ? [...profile.reprint_reasons]
        : [...DEFAULT_REPRINT_REASONS],
    newReasonCode: "",
    maxReprintsPerJob:
      profile.max_reprints_per_job !== null
        ? String(profile.max_reprints_per_job)
        : "",
  };
}

function parseNonNegativeInt(raw: string, fallback: number): number {
  const parsed = Number.parseInt(raw.trim(), 10);
  if (!Number.isFinite(parsed) || parsed < 0) {
    return fallback;
  }
  return parsed;
}

export function StationProfilesSection({
  profiles,
  templates,
  pools,
  scales,
  onCreate,
  onUpdate,
  onDelete,
}: StationProfilesSectionProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [form, setForm] = useState<ProfileFormState>(() =>
    createInitialForm(templates, pools),
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const resetForm = () => {
    setEditingId(null);
    setForm(createInitialForm(templates, pools));
    setError(null);
  };

  const handleEdit = (profile: StationProfileRecord) => {
    setEditingId(profile.id);
    setForm(profileToForm(profile));
    setError(null);
  };

  const handleAddReason = () => {
    const code = form.newReasonCode
      .trim()
      .toUpperCase()
      .replace(/[^A-Z0-9_-]/g, "_");
    if (!code) return;
    if (form.reprintReasons.includes(code)) {
      setForm((prev) => ({ ...prev, newReasonCode: "" }));
      return;
    }
    setForm((prev) => ({
      ...prev,
      reprintReasons: [...prev.reprintReasons, code],
      newReasonCode: "",
    }));
  };

  const handleRemoveReason = (code: string) => {
    setForm((prev) => ({
      ...prev,
      reprintReasons: prev.reprintReasons.filter((r) => r !== code),
    }));
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);

    const trimmedName = form.name.trim();
    if (!trimmedName) {
      setError("Station name is required.");
      return;
    }
    const templateId = form.templateId || templates[0]?.id || "";
    const poolId = form.poolId || pools[0]?.pool.id || "";
    if (!templateId || !poolId) {
      setError("Both a label template and a printer pool must be selected.");
      return;
    }

    const visibleFields = form.visibleFieldsText
      .split(",")
      .map((f) => f.trim())
      .filter((f) => f.length > 0);

    let maxReprints: number | null = null;
    if (form.maxReprintsPerJob.trim() !== "") {
      const parsed = Number.parseInt(form.maxReprintsPerJob.trim(), 10);
      if (!Number.isFinite(parsed) || parsed < 1) {
        setError("Max reprints per job must be a positive integer or blank.");
        return;
      }
      maxReprints = parsed;
    }

    const payload: UpsertStationProfileInput = {
      name: trimmedName,
      template_id: templateId,
      pool_id: poolId,
      scale_id: form.scaleId.trim() ? form.scaleId.trim() : null,
      visible_fields: visibleFields,
      auto_print_config: {
        enabled: form.autoPrintEnabled,
        debounce_ms: parseNonNegativeInt(form.debounceMs, 500),
        min_weight_mg: parseNonNegativeInt(form.minWeightMg, 50000),
        zero_return_mg: parseNonNegativeInt(form.zeroReturnMg, 5000),
      },
      match_verify_config: {
        pre_print_enabled: form.matchPreEnabled,
        post_print_enabled: form.matchPostEnabled,
      },
      allow_remote_tare_zero: form.allowRemoteTareZero,
      reprint_reasons:
        form.reprintReasons.length > 0
          ? form.reprintReasons
          : [...DEFAULT_REPRINT_REASONS],
      max_reprints_per_job: maxReprints,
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
      setError(
        err instanceof Error ? err.message : "Failed to save station profile",
      );
    } finally {
      setBusy(false);
    }
  };

  const handleCopyUrl = async (stationId: string) => {
    const path = buildStationKioskUrl(stationId);
    const fullUrl =
      typeof window !== "undefined" ? `${window.location.origin}${path}` : path;
    try {
      await navigator.clipboard?.writeText(fullUrl);
      setCopiedId(stationId);
      setTimeout(() => setCopiedId((prev) => (prev === stationId ? null : prev)), 2000);
    } catch {
      // Clipboard API unavailable in insecure context or jsdom
    }
  };

  return (
    <div className="grid gap-5 lg:grid-cols-12">
      <SurfaceCard className="p-4 lg:col-span-5">
        <div className="mb-3 flex items-center justify-between">
          <div>
            <h3 className="text-sm font-semibold text-[var(--text-primary)]">
              {editingId ? "Edit Station Profile" : "New Station Profile"}
            </h3>
            <p className="text-xs text-[var(--text-muted)]">
              No-code kiosk workflow binding template, printer pool, scale, and governance.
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
              htmlFor="station-name-input"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              Station Name
            </label>
            <input
              id="station-name-input"
              data-testid="station-name-input"
              type="text"
              value={form.name}
              onChange={(e) => setForm((p) => ({ ...p, name: e.target.value }))}
              placeholder="e.g. Seafood Packing Line 01"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
            />
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label
                htmlFor="station-template-select"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Label Template
              </label>
              <select
                id="station-template-select"
                data-testid="station-template-select"
                value={form.templateId || templates[0]?.id || ""}
                onChange={(e) =>
                  setForm((p) => ({ ...p, templateId: e.target.value }))
                }
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
              >
                {templates.length === 0 && (
                  <option value="">No templates available</option>
                )}
                {templates.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name} ({t.slug})
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label
                htmlFor="station-pool-select"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Printer Pool
              </label>
              <select
                id="station-pool-select"
                data-testid="station-pool-select"
                value={form.poolId || pools[0]?.pool.id || ""}
                onChange={(e) =>
                  setForm((p) => ({ ...p, poolId: e.target.value }))
                }
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
              >
                {pools.length === 0 && (
                  <option value="">No printer pools</option>
                )}
                {pools.map((p) => (
                  <option key={p.pool.id} value={p.pool.id}>
                    {p.pool.name}
                  </option>
                ))}
              </select>
            </div>
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            <div>
              <label
                htmlFor="station-scale-select"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Industrial Scale (optional)
              </label>
              <select
                id="station-scale-select"
                data-testid="station-scale-select"
                value={form.scaleId}
                onChange={(e) =>
                  setForm((p) => ({ ...p, scaleId: e.target.value }))
                }
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1.5 text-xs text-[var(--text-primary)]"
              >
                <option value="">Manual mode (no scale)</option>
                {scales.map(({ scale }) => (
                  <option key={scale.id} value={scale.id}>
                    {scale.name} ({scale.protocol})
                  </option>
                ))}
              </select>
            </div>

            <div>
              <label
                htmlFor="station-visible-fields-input"
                className="mb-1 block font-medium text-[var(--text-secondary)]"
              >
                Visible Operator Fields
              </label>
              <input
                id="station-visible-fields-input"
                data-testid="station-visible-fields-input"
                type="text"
                value={form.visibleFieldsText}
                onChange={(e) =>
                  setForm((p) => ({ ...p, visibleFieldsText: e.target.value }))
                }
                placeholder="lot, best_before, batch_note"
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs text-[var(--text-primary)]"
              />
            </div>
          </div>

          {/* Auto-Print on Stable Weight */}
          <div className="space-y-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5">
            <label className="flex cursor-pointer items-center justify-between gap-2 font-medium text-[var(--text-primary)]">
              <span>Auto-Print on Stable Weight</span>
              <input
                type="checkbox"
                data-testid="station-autoprint-toggle"
                checked={form.autoPrintEnabled}
                onChange={(e) =>
                  setForm((p) => ({ ...p, autoPrintEnabled: e.target.checked }))
                }
              />
            </label>
            <div className="grid grid-cols-3 gap-2">
              <div>
                <label
                  htmlFor="station-debounce-input"
                  className="mb-0.5 block text-[11px] text-[var(--text-muted)]"
                >
                  Debounce (ms)
                </label>
                <input
                  id="station-debounce-input"
                  data-testid="station-debounce-input"
                  type="number"
                  min={0}
                  value={form.debounceMs}
                  onChange={(e) =>
                    setForm((p) => ({ ...p, debounceMs: e.target.value }))
                  }
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
                />
              </div>
              <div>
                <label
                  htmlFor="station-min-weight-input"
                  className="mb-0.5 block text-[11px] text-[var(--text-muted)]"
                >
                  Min Weight (mg)
                </label>
                <input
                  id="station-min-weight-input"
                  data-testid="station-min-weight-input"
                  type="number"
                  min={0}
                  value={form.minWeightMg}
                  onChange={(e) =>
                    setForm((p) => ({ ...p, minWeightMg: e.target.value }))
                  }
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
                />
              </div>
              <div>
                <label
                  htmlFor="station-zero-return-input"
                  className="mb-0.5 block text-[11px] text-[var(--text-muted)]"
                >
                  Zero-Return (mg)
                </label>
                <input
                  id="station-zero-return-input"
                  data-testid="station-zero-return-input"
                  type="number"
                  min={0}
                  value={form.zeroReturnMg}
                  onChange={(e) =>
                    setForm((p) => ({ ...p, zeroReturnMg: e.target.value }))
                  }
                  className="w-full rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
                />
              </div>
            </div>
          </div>

          {/* Match & Verify + OIML/MID Remote Tare/Zero */}
          <div className="space-y-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5">
            <div className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
              Quality & Metrology Controls
            </div>
            <label className="flex cursor-pointer items-center justify-between gap-2 text-[var(--text-secondary)]">
              <span>Pre-Print Match &amp; Verify (scan SKU/lot before print)</span>
              <input
                type="checkbox"
                data-testid="station-match-pre-toggle"
                checked={form.matchPreEnabled}
                onChange={(e) =>
                  setForm((p) => ({ ...p, matchPreEnabled: e.target.checked }))
                }
              />
            </label>
            <label className="flex cursor-pointer items-center justify-between gap-2 text-[var(--text-secondary)]">
              <span>Post-Print Match &amp; Verify (scan printed label)</span>
              <input
                type="checkbox"
                data-testid="station-match-post-toggle"
                checked={form.matchPostEnabled}
                onChange={(e) =>
                  setForm((p) => ({ ...p, matchPostEnabled: e.target.checked }))
                }
              />
            </label>
            <label className="flex cursor-pointer items-center justify-between gap-2 text-[var(--text-secondary)]">
              <span>
                Allow Remote Scale Tare / Zero (opt-in; off for OIML/MID legal-for-trade)
              </span>
              <input
                type="checkbox"
                data-testid="station-tare-zero-toggle"
                checked={form.allowRemoteTareZero}
                onChange={(e) =>
                  setForm((p) => ({
                    ...p,
                    allowRemoteTareZero: e.target.checked,
                  }))
                }
              />
            </label>
          </div>

          {/* Controlled Reprint Governance */}
          <div className="space-y-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5">
            <div className="flex items-center justify-between">
              <span className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
                Controlled Reprint Governance
              </span>
              <div className="flex items-center gap-1.5">
                <label
                  htmlFor="station-max-reprints-input"
                  className="text-[11px] text-[var(--text-muted)]"
                >
                  Max / job:
                </label>
                <input
                  id="station-max-reprints-input"
                  data-testid="station-max-reprints-input"
                  type="number"
                  min={1}
                  placeholder="Unlimited"
                  value={form.maxReprintsPerJob}
                  onChange={(e) =>
                    setForm((p) => ({ ...p, maxReprintsPerJob: e.target.value }))
                  }
                  className="w-20 rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-0.5 font-mono text-xs"
                />
              </div>
            </div>

            <div className="flex flex-wrap gap-1.5">
              {form.reprintReasons.map((code) => (
                <span
                  key={code}
                  className="inline-flex items-center gap-1 rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-0.5 font-mono text-[11px] text-[var(--text-secondary)]"
                >
                  {code}
                  <button
                    type="button"
                    aria-label={`Remove reason ${code}`}
                    onClick={() => handleRemoveReason(code)}
                    className="text-[var(--text-muted)] hover:text-[#b91c1c] dark:hover:text-[#f87171]"
                  >
                    <X className="h-3 w-3" />
                  </button>
                </span>
              ))}
            </div>

            <div className="flex gap-1.5">
              <input
                type="text"
                data-testid="station-new-reason-input"
                value={form.newReasonCode}
                onChange={(e) =>
                  setForm((p) => ({ ...p, newReasonCode: e.target.value }))
                }
                placeholder="Add reason code (e.g. RIBBON_BREAK)"
                className="flex-1 rounded border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-xs"
              />
              <Button
                type="button"
                size="sm"
                variant="outline"
                data-testid="station-add-reason-btn"
                onClick={handleAddReason}
              >
                <Plus className="h-3 w-3" />
                Add
              </Button>
            </div>
          </div>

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
            data-testid="station-save-btn"
            className="w-full"
          >
            {editingId ? "Update Station Profile" : "Create Station Profile"}
          </Button>
        </form>
      </SurfaceCard>

      <div className="space-y-3 lg:col-span-7">
        {profiles.length === 0 ? (
          <SurfaceCard className="p-6 text-center text-xs text-[var(--text-muted)]">
            No Zetik Station profiles configured yet. Create a station profile on the left to bind a
            template, printer pool, and optional scale.
          </SurfaceCard>
        ) : (
          profiles.map((profile) => {
            const kioskUrl = buildStationKioskUrl(profile.id);
            const autoEnabled = Boolean(profile.auto_print_config?.enabled);
            const preMatch = Boolean(profile.match_verify_config?.pre_print_enabled);
            const postMatch = Boolean(profile.match_verify_config?.post_print_enabled);
            return (
              <SurfaceCard
                key={profile.id}
                data-testid={`station-card-${profile.id}`}
                className="p-4"
              >
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div>
                    <div className="flex flex-wrap items-center gap-2">
                      <h4 className="text-sm font-semibold text-[var(--text-primary)]">
                        {profile.name}
                      </h4>
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {profile.id}
                      </span>
                      {autoEnabled && <Badge variant="optical">Auto-Print</Badge>}
                      {(preMatch || postMatch) && (
                        <Badge variant="amber">
                          <ShieldCheck className="h-3 w-3" />
                          Match {preMatch ? "Pre" : ""}
                          {preMatch && postMatch ? "+" : ""}
                          {postMatch ? "Post" : ""}
                        </Badge>
                      )}
                      {profile.allow_remote_tare_zero && (
                        <Badge variant="amber">
                          <Scale className="h-3 w-3" />
                          Remote Tare/Zero
                        </Badge>
                      )}
                    </div>
                    <div className="mt-1 flex flex-wrap gap-x-3 gap-y-1 font-mono text-[11px] text-[var(--text-secondary)]">
                      <span>Template: {profile.template_id}</span>
                      <span>Pool: {profile.pool_id}</span>
                      <span>Scale: {profile.scale_id ?? "Manual"}</span>
                      <span>
                        Max Reprints: {profile.max_reprints_per_job ?? "Unlimited"}
                      </span>
                    </div>
                    {profile.visible_fields.length > 0 && (
                      <div className="mt-1.5 text-[11px] text-[var(--text-muted)]">
                        Fields:{" "}
                        <span className="font-mono text-[var(--text-secondary)]">
                          {profile.visible_fields.join(", ")}
                        </span>
                      </div>
                    )}
                  </div>

                  <div className="flex flex-wrap items-center gap-1.5">
                    <a
                      href={kioskUrl}
                      target="_blank"
                      rel="noopener noreferrer"
                      data-testid={`station-launch-${profile.id}`}
                      className="inline-flex h-8 items-center gap-1.5 rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] px-2.5 text-xs font-semibold text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
                    >
                      <ExternalLink className="h-3.5 w-3.5" />
                      Open Kiosk
                    </a>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      onClick={() => void handleCopyUrl(profile.id)}
                      title="Copy kiosk URL"
                    >
                      {copiedId === profile.id ? (
                        <Check className="h-3.5 w-3.5 text-[#047857] dark:text-[#10b981]" />
                      ) : (
                        <Copy className="h-3.5 w-3.5" />
                      )}
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid={`station-edit-${profile.id}`}
                      onClick={() => handleEdit(profile)}
                    >
                      <Pencil className="h-3.5 w-3.5" />
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      data-testid={`station-delete-${profile.id}`}
                      onClick={() => void onDelete(profile.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-[#b91c1c] dark:text-[#ef4444]" />
                    </Button>
                  </div>
                </div>
              </SurfaceCard>
            );
          })
        )}
      </div>
    </div>
  );
}
