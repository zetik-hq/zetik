import { useCallback, useEffect, useState, type FormEvent } from "react";
import {
  KeyRound,
  RefreshCw,
  Server,
  ShieldAlert,
  ShieldOff,
} from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import { HubApiError, type HubApiClient } from "../api.js";
import { formatRbacDenialHint } from "../rbac.js";
import type {
  EdgeNodeRecord,
  EdgeSyncCursorRecord,
  IssuedEnrollmentToken,
  LineRecord,
  PrinterPoolRecord,
  RevokedNodeRecord,
  SiteRecord,
} from "../types.js";

export interface FleetPanelProps {
  api: HubApiClient;
  selectedTenantId: string;
  sites: SiteRecord[];
  selectedSiteId: string;
  onSelectSite: (id: string) => void;
  lines: LineRecord[];
  edgeNodes: EdgeNodeRecord[];
  onFleetChanged: () => Promise<void>;
}

export function FleetPanel({
  api,
  selectedTenantId,
  sites,
  selectedSiteId,
  onSelectSite,
  lines,
  edgeNodes,
  onFleetChanged,
}: FleetPanelProps) {
  const [hostname, setHostname] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [lineId, setLineId] = useState("");
  const [tokenLineId, setTokenLineId] = useState("");
  const [tokenTtl, setTokenTtl] = useState("900");
  const [issuedToken, setIssuedToken] = useState<IssuedEnrollmentToken | null>(null);

  const [revokedNodes, setRevokedNodes] = useState<RevokedNodeRecord[]>([]);
  const [printerPools, setPrinterPools] = useState<PrinterPoolRecord[]>([]);
  const [syncMap, setSyncMap] = useState<Record<string, EdgeSyncCursorRecord>>({});
  const [revokeReason, setRevokeReason] = useState("Compromised appliance — rotated out");
  const [feedback, setFeedback] = useState<{ kind: "ok" | "error"; text: string } | null>(
    null,
  );

  const loadTelemetry = useCallback(async () => {
    try {
      const revoked = await api.listRevokedNodes();
      setRevokedNodes(revoked);
    } catch {
      setRevokedNodes([]);
    }

    if (!selectedSiteId) {
      setPrinterPools([]);
      setSyncMap({});
      return;
    }

    try {
      setPrinterPools(await api.listPrinterPools(selectedSiteId));
    } catch {
      setPrinterPools([]);
    }

    try {
      const statuses = await api.listSiteEdgeSyncStatus(selectedSiteId);
      const nextSync: Record<string, EdgeSyncCursorRecord> = {};
      for (const status of statuses) {
        nextSync[status.edge_node_id] = status;
      }
      setSyncMap(nextSync);
    } catch {
      setSyncMap({});
    }
  }, [api, selectedSiteId]);

  useEffect(() => {
    void loadTelemetry();
  }, [loadTelemetry]);

  async function handleRegisterNode(e: FormEvent) {
    e.preventDefault();
    if (!selectedSiteId) return;
    setFeedback(null);
    try {
      const created = await api.createEdgeNode(
        selectedSiteId,
        hostname.trim(),
        displayName.trim(),
        lineId || null,
      );
      setHostname("");
      setDisplayName("");
      await onFleetChanged();
      setFeedback({
        kind: "ok",
        text: `Edge node "${created.display_name}" registered.`,
      });
    } catch (err) {
      setFeedback({
        kind: "error",
        text:
          err instanceof HubApiError && err.status === 403
            ? formatRbacDenialHint("ManageOrg", err.message)
            : err instanceof Error
              ? err.message
              : "Failed to register edge node.",
      });
    }
  }

  async function handleMintToken(e: FormEvent) {
    e.preventDefault();
    if (!selectedTenantId || !selectedSiteId) return;
    setFeedback(null);
    try {
      const ttl = Number.parseInt(tokenTtl, 10);
      const minted = await api.mintEnrollmentToken(
        selectedTenantId,
        selectedSiteId,
        tokenLineId || null,
        Number.isFinite(ttl) && ttl > 0 ? ttl : undefined,
      );
      setIssuedToken(minted);
      setFeedback({
        kind: "ok",
        text: `Single-use Enrollment Token minted (expires ${minted.expires_at}).`,
      });
    } catch (err) {
      setFeedback({
        kind: "error",
        text:
          err instanceof HubApiError && err.status === 403
            ? formatRbacDenialHint("ManageOrg", err.message)
            : err instanceof Error
              ? err.message
              : "Failed to mint enrollment token.",
      });
    }
  }

  async function handleRevokeNode(nodeId: string) {
    setFeedback(null);
    try {
      await api.revokeEdgeNode(
        nodeId,
        revokeReason.trim() || "Revoked via hub-ui",
      );
      await onFleetChanged();
      await loadTelemetry();
      setFeedback({
        kind: "ok",
        text: `Edge node ${nodeId} added to immediate gRPC/mTLS revocation denylist.`,
      });
    } catch (err) {
      setFeedback({
        kind: "error",
        text:
          err instanceof HubApiError && err.status === 403
            ? formatRbacDenialHint("ManageOrg", err.message)
            : err instanceof Error
              ? err.message
              : "Failed to revoke node.",
      });
    }
  }

  const activeSyncRecords = edgeNodes
    .filter((n) => n.status !== "REVOKED")
    .map((n) => syncMap[n.id])
    .filter((rec): rec is EdgeSyncCursorRecord => rec !== undefined);
  const reportedLeader = activeSyncRecords.find((r) => r.raft_role === "RAFT_LEADER");
  const leaderNode = reportedLeader
    ? edgeNodes.find((n) => n.id === reportedLeader.edge_node_id)
    : undefined;
  const activeVotersCount =
    reportedLeader?.raft_voter_count ?? activeSyncRecords[0]?.raft_voter_count ?? 0;
  const hasHealthyQuorum =
    reportedLeader !== undefined && reportedLeader.raft_voter_count >= 3;
  const haStatus =
    reportedLeader !== undefined
      ? hasHealthyQuorum
        ? `QUORUM HEALTHY (${reportedLeader.raft_voter_count}-VOTER RAFT · TERM ${reportedLeader.raft_term})`
        : `RAFT LEADER (${reportedLeader.raft_voter_count} VOTERS · TERM ${reportedLeader.raft_term})`
      : activeSyncRecords.some((r) => r.raft_role === "STANDALONE")
        ? "STANDALONE EDGE"
        : edgeNodes.length === 0
          ? "NO ACTIVE NODES"
          : "AWAITING HEARTBEAT TELEMETRY";

  return (
    <div className="space-y-6">
      {feedback && (
        <div
          role="alert"
          className={
            feedback.kind === "ok"
              ? "rounded-[var(--radius-inner)] border border-[#10b981]/40 bg-[#10b981]/10 px-4 py-3 text-sm text-[#047857] dark:text-[#34d399]"
              : "rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-4 py-3 text-sm text-[#b91c1c] dark:text-[#f87171]"
          }
        >
          {feedback.text}
        </div>
      )}

      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <label className="flex items-center gap-2 text-xs font-medium text-[var(--text-secondary)]">
            Factory Site
            <select
              aria-label="Fleet Site Filter"
              value={selectedSiteId}
              onChange={(e) => onSelectSite(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-3 py-1.5 text-sm text-[var(--text-primary)]"
            >
              {sites.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name} ({s.slug})
                </option>
              ))}
            </select>
          </label>
          <Badge variant={hasHealthyQuorum ? "optical" : "amber"}>
            {haStatus}
          </Badge>
        </div>
        <Button type="button" size="sm" variant="secondary" onClick={() => void loadTelemetry()}>
          <RefreshCw className="h-3.5 w-3.5" />
          Refresh Fleet
        </Button>
      </div>

      <div className="grid gap-6 lg:grid-cols-2">
        <SurfaceCard elevation={1} className="space-y-3">
          <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
            <KeyRound className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            Mint Single-Use Enrollment Token
          </h2>
          <p className="text-xs text-[var(--text-secondary)]">
            Generate a short-TTL cryptographic Enrollment Token to onboard a{" "}
            <code>zetik-edge-enterprise</code> node and issue its Ed25519 mTLS
            client certificate.
          </p>
          <form onSubmit={handleMintToken} className="grid gap-2 sm:grid-cols-3">
            <select
              aria-label="Enrollment Token Line"
              value={tokenLineId}
              onChange={(e) => setTokenLineId(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
            >
              <option value="">Site-wide (no line)</option>
              {lines.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name}
                </option>
              ))}
            </select>
            <input
              type="number"
              min={60}
              max={86400}
              value={tokenTtl}
              onChange={(e) => setTokenTtl(e.target.value)}
              aria-label="Enrollment Token TTL Seconds"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
            />
            <Button
              type="submit"
              size="sm"
              variant="primary"
              disabled={!selectedTenantId || !selectedSiteId}
            >
              Mint Enrollment Token
            </Button>
          </form>
          {issuedToken && (
            <div
              data-testid="minted-enrollment-token"
              className="space-y-1 rounded-[var(--radius-control)] border border-[#10b981]/40 bg-[#10b981]/10 p-3 text-xs"
            >
              <div className="font-semibold text-[#047857] dark:text-[#34d399]">
                Single-Use Token (copy once — expires {issuedToken.expires_at}):
              </div>
              <code className="block break-all font-mono text-[var(--text-primary)]">
                {issuedToken.token}
              </code>
            </div>
          )}
        </SurfaceCard>

        <SurfaceCard elevation={1} className="space-y-3">
          <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
            <Server className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            Edge HA Cluster Raft Health & Node Registration
          </h2>
          <div className="grid grid-cols-3 gap-2 text-xs">
            <div className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5">
              <div className="text-[var(--text-secondary)]">Active Voters</div>
              <div className="mt-1 font-mono text-base font-semibold text-[var(--text-primary)]">
                {activeVotersCount}
              </div>
            </div>
            <div className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5">
              <div className="text-[var(--text-secondary)]">Raft Leader</div>
              <div className="mt-1 truncate font-mono text-sm font-semibold text-[var(--text-primary)]">
                {leaderNode?.hostname ?? reportedLeader?.edge_node_id ?? "None"}
              </div>
            </div>
            <div className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5">
              <div className="text-[var(--text-secondary)]">Printer Pools</div>
              <div className="mt-1 font-mono text-base font-semibold text-[var(--text-primary)]">
                {printerPools.length}
              </div>
            </div>
          </div>

          <form onSubmit={handleRegisterNode} className="grid gap-2 border-t border-[var(--border-subtle)] pt-3 sm:grid-cols-4">
            <input
              type="text"
              value={hostname}
              onChange={(e) => setHostname(e.target.value)}
              placeholder="Hostname (edge-01)"
              aria-label="Edge Node Hostname"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <input
              type="text"
              value={displayName}
              onChange={(e) => setDisplayName(e.target.value)}
              placeholder="Display name"
              aria-label="Edge Node Display Name"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <select
              aria-label="Edge Node Line"
              value={lineId}
              onChange={(e) => setLineId(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
            >
              <option value="">Site-level</option>
              {lines.map((l) => (
                <option key={l.id} value={l.id}>
                  {l.name}
                </option>
              ))}
            </select>
            <Button type="submit" size="sm" variant="secondary" disabled={!selectedSiteId}>
              Register Node
            </Button>
          </form>
        </SurfaceCard>
      </div>

      <SurfaceCard elevation={1} className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="text-base font-semibold text-[var(--text-primary)]">
            Managed Edge Fleet ({edgeNodes.length})
          </h2>
          <input
            type="text"
            value={revokeReason}
            onChange={(e) => setRevokeReason(e.target.value)}
            placeholder="Revocation audit reason"
            aria-label="Revocation Audit Reason"
            className="w-72 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1 text-xs"
          />
        </div>

        <div className="overflow-x-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)]">
          <table className="w-full text-left text-xs">
            <thead className="bg-[var(--surface-2)] text-[var(--text-secondary)]">
              <tr>
                <th className="px-3 py-2">Node</th>
                <th className="px-3 py-2">Status</th>
                <th className="px-3 py-2">HA Role</th>
                <th className="px-3 py-2">Sync & Last Cursor</th>
                <th className="px-3 py-2">mTLS Fingerprint</th>
                <th className="px-3 py-2 text-right">Actions</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              {edgeNodes.map((node) => {
                const sync = syncMap[node.id];
                const isRevoked =
                  node.status === "REVOKED" ||
                  revokedNodes.some((r) => r.edge_node_id === node.id);
                return (
                  <tr key={node.id}>
                    <td className="px-3 py-2">
                      <div className="font-medium text-[var(--text-primary)]">
                        {node.display_name}
                      </div>
                      <div className="font-mono text-[11px] text-[var(--text-secondary)]">
                        {node.hostname} ({node.id})
                      </div>
                    </td>
                    <td className="px-3 py-2">
                      <Badge
                        variant={
                          isRevoked
                            ? "safety"
                            : node.status === "ACTIVE"
                              ? "optical"
                              : "amber"
                        }
                      >
                        {isRevoked ? "REVOKED" : node.status}
                      </Badge>
                    </td>
                    <td className="px-3 py-2 font-mono">
                      {isRevoked ? (
                        "EXCLUDED"
                      ) : sync ? (
                        <div>
                          <div>{sync.raft_role}</div>
                          <div className="text-[11px] text-[var(--text-secondary)]">
                            term {sync.raft_term}
                            {sync.raft_leader_id !== null
                              ? ` · leader #${sync.raft_leader_id}`
                              : ""}
                            {` · ${sync.raft_voter_count} voters`}
                          </div>
                        </div>
                      ) : (
                        "AWAITING_HEARTBEAT"
                      )}
                    </td>
                    <td className="px-3 py-2 font-mono text-[var(--text-secondary)]">
                      {sync
                        ? `tpl #${sync.last_template_cursor} · lease #${sync.last_lease_cursor} · ledger #${sync.last_ledger_seq_no}`
                        : "No sync heartbeat yet"}
                    </td>
                    <td className="px-3 py-2 font-mono text-[11px] text-[var(--text-secondary)]">
                      {node.cert_fingerprint_sha256
                        ? `${node.cert_fingerprint_sha256.slice(0, 16)}...`
                        : "Unenrolled"}
                    </td>
                    <td className="px-3 py-2 text-right">
                      <Button
                        type="button"
                        size="sm"
                        variant="danger"
                        disabled={isRevoked}
                        onClick={() => handleRevokeNode(node.id)}
                      >
                        <ShieldOff className="h-3.5 w-3.5" />
                        Revoke Node
                      </Button>
                    </td>
                  </tr>
                );
              })}
              {edgeNodes.length === 0 && (
                <tr>
                  <td colSpan={6} className="px-3 py-6 text-center text-[var(--text-secondary)]">
                    No Edge nodes registered in this site yet.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </SurfaceCard>

      {revokedNodes.length > 0 && (
        <SurfaceCard elevation={1} className="space-y-2">
          <h3 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
            <ShieldAlert className="h-4 w-4 text-[#ef4444]" />
            Immediate gRPC / mTLS Revocation Denylist ({revokedNodes.length})
          </h3>
          <ul className="space-y-1.5 text-xs">
            {revokedNodes.map((r) => (
              <li
                key={r.edge_node_id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[#ef4444]/30 bg-[#ef4444]/5 px-3 py-2"
              >
                <span className="font-mono font-medium">{r.edge_node_id}</span>
                <span className="text-[var(--text-secondary)]">{r.reason}</span>
                <span className="font-mono text-[11px] text-[var(--text-secondary)]">
                  {r.revoked_at}
                </span>
              </li>
            ))}
          </ul>
        </SurfaceCard>
      )}
    </div>
  );
}
