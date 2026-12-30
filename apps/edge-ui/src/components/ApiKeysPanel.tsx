import { useState } from "react";
import { KeyRound, Link2, Plus, RotateCw, Trash2 } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type {
  ApiKeyRecord,
  ApiKeyScope,
  IssuedApiKey,
  IssuedPairingKey,
} from "../types.js";

export interface ApiKeysPanelProps {
  keys: ApiKeyRecord[];
  onCreateKey: (name: string, scope: ApiKeyScope) => Promise<IssuedApiKey>;
  onCreatePairingKey?: () => Promise<IssuedPairingKey>;
  onRotateKey: (id: string) => Promise<IssuedApiKey>;
  onRevokeKey: (id: string) => Promise<void>;
}

/** Local API key issuance, 1-click connector pairing, rotation, and revocation panel. */
export function ApiKeysPanel({
  keys,
  onCreateKey,
  onCreatePairingKey,
  onRotateKey,
  onRevokeKey,
}: ApiKeysPanelProps) {
  const [name, setName] = useState("");
  const [scope, setScope] = useState<ApiKeyScope>("print");
  const [issuedSecret, setIssuedSecret] = useState<IssuedApiKey | null>(null);
  const [issuedPairing, setIssuedPairing] = useState<IssuedPairingKey | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleGeneratePairing = async () => {
    if (!onCreatePairingKey) return;
    setBusy(true);
    setError(null);
    try {
      const pairing = await onCreatePairingKey();
      setIssuedPairing(pairing);
    } catch (err) {
      setError(
        err instanceof Error ? err.message : "Failed to generate pairing key",
      );
    } finally {
      setBusy(false);
    }
  };

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim()) return;
    setBusy(true);
    setError(null);
    try {
      const issued = await onCreateKey(name.trim(), scope);
      setIssuedSecret(issued);
      setName("");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to create API key");
    } finally {
      setBusy(false);
    }
  };

  const handleRotate = async (id: string) => {
    setBusy(true);
    setError(null);
    try {
      const issued = await onRotateKey(id);
      setIssuedSecret(issued);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to rotate API key");
    } finally {
      setBusy(false);
    }
  };

  const handleRevoke = async (id: string) => {
    setBusy(true);
    setError(null);
    try {
      await onRevokeKey(id);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to revoke API key");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-4">
      {onCreatePairingKey && (
        <SurfaceCard elevation={1} className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
                <Link2 className="h-4 w-4 text-[var(--color-thermal-orange-text)]" />
                1-Click Odoo / ERP Pairing
              </h2>
              <p className="mt-0.5 text-xs text-[var(--text-muted)]">
                Generate a single-use, 15-minute self-describing Pairing Key (
                <code>ztk_pair_…</code>) to pair an external connector with
                least-privilege <code>connector</code> scope.
              </p>
            </div>
            <Button
              type="button"
              variant="primary"
              size="sm"
              disabled={busy}
              data-testid="generate-pairing-key-btn"
              onClick={() => void handleGeneratePairing()}
            >
              <Link2 className="h-3.5 w-3.5" />
              Generate Pairing Key
            </Button>
          </div>

          {issuedPairing && (
            <div
              role="status"
              data-testid="issued-pairing-key-banner"
              className="rounded-[var(--radius-inner)] border border-[#10B981]/50 bg-[#10B981]/10 p-3 text-xs"
            >
              <div className="font-semibold text-[var(--color-optical-text)]">
                Single-Use Pairing Key ({issuedPairing.node_id} · expires{" "}
                {issuedPairing.expires_at})
              </div>
              <p className="mt-1 text-[var(--text-secondary)]">
                In Odoo, paste this key in Zetik Print &rarr; Configuration
                &rarr; Edge Nodes. It burns atomically on first use.
              </p>
              <div className="mt-2 break-all rounded-[var(--radius-control)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs font-semibold text-[var(--text-primary)]">
                {issuedPairing.pairing_key}
              </div>
            </div>
          )}
        </SurfaceCard>
      )}

      <SurfaceCard elevation={1} className="space-y-4">
        <div className="border-b border-[var(--border-subtle)] pb-3">
          <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
            <KeyRound className="h-4 w-4 text-[var(--color-thermal-orange-text)]" />
            Scoped API Keys
          </h2>
          <p className="mt-0.5 text-xs text-[var(--text-muted)]">
            Issue least-privilege Bearer tokens for ERP print pipelines (<code>print</code>),
            supervision dashboards (<code>supervise</code>), or automation (<code>admin</code>).
          </p>
        </div>

        <form
          onSubmit={(e) => void handleCreate(e)}
          className="flex flex-wrap items-end gap-3"
        >
          <div className="min-w-[200px] flex-1 space-y-1">
            <label
              htmlFor="apikey-name"
              className="block text-xs font-medium text-[var(--text-secondary)]"
            >
              Key Name
            </label>
            <input
              id="apikey-name"
              type="text"
              required
              placeholder="erp-dock-1"
              value={name}
              onChange={(e) => setName(e.target.value)}
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-3 py-1.5 font-mono text-xs"
            />
          </div>

          <div className="w-40 space-y-1">
            <label
              htmlFor="apikey-scope"
              className="block text-xs font-medium text-[var(--text-secondary)]"
            >
              Scope
            </label>
            <select
              id="apikey-scope"
              value={scope}
              onChange={(e) => setScope(e.target.value as ApiKeyScope)}
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs"
            >
              <option value="print">print</option>
              <option value="supervise">supervise</option>
              <option value="connector">connector</option>
              <option value="admin">admin</option>
            </select>
          </div>

          <Button type="submit" variant="primary" size="sm" disabled={busy}>
            <Plus className="h-3.5 w-3.5" />
            Create API Key
          </Button>
        </form>

        {issuedSecret && (
          <div
            role="status"
            data-testid="issued-api-key-banner"
            className="rounded-[var(--radius-inner)] border border-[#10B981]/50 bg-[#10B981]/10 p-3 text-xs"
          >
            <div className="font-semibold text-[var(--color-optical-text)]">
              One-Time API Key Secret ({issuedSecret.record.name} ·{" "}
              {issuedSecret.record.scope})
            </div>
            <p className="mt-1 text-[var(--text-secondary)]">
              Copy this Bearer key now — it is hashed with SHA-512 and will not be
              displayed again.
            </p>
            <div className="mt-2 rounded-[var(--radius-control)] bg-[var(--surface-1)] px-2.5 py-1.5 font-mono text-xs font-semibold text-[var(--text-primary)]">
              {issuedSecret.api_key}
            </div>
          </div>
        )}

        {error && (
          <div
            role="alert"
            className="rounded-[var(--radius-control)] border border-[#EF4444]/40 bg-[#EF4444]/10 px-3 py-2 text-xs text-[var(--color-safety-red-text)]"
          >
            {error}
          </div>
        )}

        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-left text-xs">
            <thead>
              <tr className="border-b border-[var(--border-subtle)] text-[var(--text-muted)]">
                <th className="py-2 pr-3 font-medium">Name</th>
                <th className="py-2 pr-3 font-medium">Prefix</th>
                <th className="py-2 pr-3 font-medium">Scope</th>
                <th className="py-2 pr-3 font-medium">Status</th>
                <th className="py-2 text-right font-medium">Actions</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              {keys.map((key) => {
                const revoked = key.revoked_at !== null;
                return (
                  <tr key={key.id} data-testid={`api-key-row-${key.id}`}>
                    <td className="py-2 pr-3 font-medium text-[var(--text-primary)]">
                      {key.name}
                    </td>
                    <td className="py-2 pr-3 font-mono text-[var(--text-secondary)]">
                      {key.key_prefix}…
                    </td>
                    <td className="py-2 pr-3">
                      <Badge
                        variant={
                          key.scope === "admin"
                            ? "amber"
                            : key.scope === "supervise"
                              ? "thermal"
                              : "neutral"
                        }
                      >
                        {key.scope}
                      </Badge>
                    </td>
                    <td className="py-2 pr-3">
                      <Badge variant={revoked ? "safety" : "optical"}>
                        {revoked ? "REVOKED" : "ACTIVE"}
                      </Badge>
                    </td>
                    <td className="py-2 text-right">
                      {!revoked && (
                        <div className="inline-flex items-center gap-1.5">
                          <Button
                            type="button"
                            size="sm"
                            variant="secondary"
                            disabled={busy}
                            onClick={() => void handleRotate(key.id)}
                          >
                            <RotateCw className="h-3 w-3" />
                            Rotate
                          </Button>
                          <Button
                            type="button"
                            size="sm"
                            variant="danger"
                            disabled={busy}
                            onClick={() => void handleRevoke(key.id)}
                          >
                            <Trash2 className="h-3 w-3" />
                            Revoke
                          </Button>
                        </div>
                      )}
                    </td>
                  </tr>
                );
              })}
              {keys.length === 0 && (
                <tr>
                  <td
                    colSpan={5}
                    className="py-4 text-center text-[var(--text-muted)]"
                  >
                    No API keys issued yet.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </SurfaceCard>
    </div>
  );
}
