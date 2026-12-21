import { useState, type FormEvent } from "react";
import { KeyRound, Pencil, ShieldCheck, Trash2 } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type {
  CreateStationOperatorInput,
  StationOperatorRecord,
  StationOperatorRole,
  UpdateStationOperatorInput,
} from "../types.js";

export interface OperatorsSectionProps {
  operators: StationOperatorRecord[];
  onCreate: (input: CreateStationOperatorInput) => Promise<StationOperatorRecord>;
  onUpdate: (
    id: string,
    input: UpdateStationOperatorInput,
  ) => Promise<StationOperatorRecord>;
  onDelete: (id: string) => Promise<void>;
}

interface OperatorFormState {
  displayName: string;
  badge: string;
  pin: string;
  role: StationOperatorRole;
  active: boolean;
}

const EMPTY_FORM: OperatorFormState = {
  displayName: "",
  badge: "",
  pin: "",
  role: "OPERATOR",
  active: true,
};

const ROLES: Array<{ value: StationOperatorRole; label: string }> = [
  { value: "OPERATOR", label: "OPERATOR — Standard print only" },
  { value: "OPERATOR_REPRINT", label: "OPERATOR_REPRINT — Controlled reprint" },
  { value: "SUPERVISOR", label: "SUPERVISOR — Override & Match Unlock" },
];

export function OperatorsSection({
  operators,
  onCreate,
  onUpdate,
  onDelete,
}: OperatorsSectionProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [form, setForm] = useState<OperatorFormState>(EMPTY_FORM);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const resetForm = () => {
    setEditingId(null);
    setForm(EMPTY_FORM);
    setError(null);
  };

  const handleEdit = (op: StationOperatorRecord) => {
    setEditingId(op.id);
    // Stored badge/PIN secrets are hashed and never returned or displayed.
    setForm({
      displayName: op.display_name,
      badge: "",
      pin: "",
      role: op.role,
      active: op.active,
    });
    setError(null);
  };

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);

    const displayName = form.displayName.trim();
    if (!displayName) {
      setError("Operator display name is required.");
      return;
    }

    if (!editingId && !form.badge.trim()) {
      setError("A badge payload is required when registering a new operator.");
      return;
    }

    setBusy(true);
    try {
      if (editingId) {
        const updatePayload: UpdateStationOperatorInput = {
          display_name: displayName,
          role: form.role,
          active: form.active,
          ...(form.badge.trim() ? { badge: form.badge.trim() } : {}),
          ...(form.pin.trim() ? { pin: form.pin.trim() } : {}),
        };
        await onUpdate(editingId, updatePayload);
      } else {
        const createPayload: CreateStationOperatorInput = {
          display_name: displayName,
          badge: form.badge.trim(),
          pin: form.pin.trim() ? form.pin.trim() : null,
          role: form.role,
          active: form.active,
        };
        await onCreate(createPayload);
      }
      resetForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to save operator");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="grid gap-5 lg:grid-cols-12">
      <SurfaceCard className="p-4 lg:col-span-5">
        <div className="mb-3 flex items-center justify-between">
          <div>
            <h3 className="text-sm font-semibold text-[var(--text-primary)]">
              {editingId ? "Edit / Rotate Operator" : "Register Shop-Floor Operator"}
            </h3>
            <p className="text-xs text-[var(--text-muted)]">
              Badges and PINs are salted SHA-512 hashed in zetik-crypto and never displayed again.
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
              htmlFor="operator-name-input"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              Display Name
            </label>
            <input
              id="operator-name-input"
              data-testid="operator-name-input"
              type="text"
              value={form.displayName}
              onChange={(e) =>
                setForm((p) => ({ ...p, displayName: e.target.value }))
              }
              placeholder="Claire Moreau"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
            />
          </div>

          <div>
            <label
              htmlFor="operator-badge-input"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              {editingId
                ? "Rotate Badge (leave blank to keep existing hash)"
                : "RFID / Barcode Badge"}
            </label>
            <input
              id="operator-badge-input"
              data-testid="operator-badge-input"
              type="password"
              autoComplete="off"
              value={form.badge}
              onChange={(e) => setForm((p) => ({ ...p, badge: e.target.value }))}
              placeholder={editingId ? "Scan new badge to rotate" : "Scan or enter badge"}
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            />
          </div>

          <div>
            <label
              htmlFor="operator-pin-input"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              {editingId
                ? "Rotate Gloved PIN (optional, leave blank to keep)"
                : "Gloved Keypad PIN (optional)"}
            </label>
            <input
              id="operator-pin-input"
              data-testid="operator-pin-input"
              type="password"
              inputMode="numeric"
              autoComplete="off"
              value={form.pin}
              onChange={(e) => setForm((p) => ({ ...p, pin: e.target.value }))}
              placeholder="4-8 digits"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            />
          </div>

          <div>
            <label
              htmlFor="operator-role-select"
              className="mb-1 block font-medium text-[var(--text-secondary)]"
            >
              Role
            </label>
            <select
              id="operator-role-select"
              data-testid="operator-role-select"
              value={form.role}
              onChange={(e) =>
                setForm((p) => ({
                  ...p,
                  role: e.target.value as StationOperatorRole,
                }))
              }
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1.5 text-xs"
            >
              {ROLES.map((r) => (
                <option key={r.value} value={r.value}>
                  {r.label}
                </option>
              ))}
            </select>
          </div>

          <label className="flex cursor-pointer items-center justify-between rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-2 text-[var(--text-secondary)]">
            <span>Account Active (can sign in on kiosks)</span>
            <input
              type="checkbox"
              data-testid="operator-active-toggle"
              checked={form.active}
              onChange={(e) =>
                setForm((p) => ({ ...p, active: e.target.checked }))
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
            data-testid="operator-save-btn"
            className="w-full"
          >
            {editingId ? "Update Operator" : "Register Operator"}
          </Button>
        </form>
      </SurfaceCard>

      <div className="space-y-3 lg:col-span-7">
        {operators.length === 0 ? (
          <SurfaceCard className="p-6 text-center text-xs text-[var(--text-muted)]">
            No shop-floor operators registered yet.
          </SurfaceCard>
        ) : (
          operators.map((op) => (
            <SurfaceCard
              key={op.id}
              data-testid={`operator-card-${op.id}`}
              className="p-3.5"
            >
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div>
                  <div className="flex flex-wrap items-center gap-2">
                    <h4 className="text-sm font-semibold text-[var(--text-primary)]">
                      {op.display_name}
                    </h4>
                    <Badge
                      variant={
                        op.role === "SUPERVISOR"
                          ? "amber"
                          : op.role === "OPERATOR_REPRINT"
                            ? "optical"
                            : "neutral"
                      }
                    >
                      <ShieldCheck className="h-3 w-3" />
                      {op.role}
                    </Badge>
                    <Badge variant={op.active ? "optical" : "safety"}>
                      {op.active ? "ACTIVE" : "INACTIVE"}
                    </Badge>
                    {op.has_pin && (
                      <Badge variant="neutral">
                        <KeyRound className="h-3 w-3" />
                        PIN Set
                      </Badge>
                    )}
                  </div>
                  <div className="mt-1 font-mono text-[11px] text-[var(--text-muted)]">
                    ID: {op.id} · Badge hash stored (write-only)
                  </div>
                </div>

                <div className="flex items-center gap-1.5">
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid={`operator-edit-${op.id}`}
                    onClick={() => handleEdit(op)}
                  >
                    <Pencil className="h-3.5 w-3.5" />
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="ghost"
                    data-testid={`operator-delete-${op.id}`}
                    onClick={() => void onDelete(op.id)}
                  >
                    <Trash2 className="h-3.5 w-3.5 text-[var(--color-safety-red-text)]" />
                  </Button>
                </div>
              </div>
            </SurfaceCard>
          ))
        )}
      </div>
    </div>
  );
}
