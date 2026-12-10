import { useCallback, useEffect, useState } from "react";
import { Archive, CheckCircle2, FileSearch, ShieldCheck } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import { HubApiError, type HubApiClient } from "../api.js";
import { formatRbacDenialHint } from "../rbac.js";
import type {
  AuditLedgerEntry,
  EdgeLedgerEntryRecord,
  EdgeLedgerSegmentRecord,
  EdgeLedgerVerificationReport,
  EdgeNodeRecord,
  LineRecord,
  S3ArchiveOutboxRecord,
  SiteRecord,
} from "../types.js";

export interface LedgerExplorerPanelProps {
  api: HubApiClient;
  selectedTenantId: string;
  sites: SiteRecord[];
  selectedSiteId: string;
  onSelectSite: (id: string) => void;
  lines: LineRecord[];
  edgeNodes: EdgeNodeRecord[];
}

export function LedgerExplorerPanel({
  api,
  selectedTenantId,
  sites,
  selectedSiteId,
  onSelectSite,
  lines,
  edgeNodes,
}: LedgerExplorerPanelProps) {
  const [lineFilter, setLineFilter] = useState("");
  const [selectedEdgeId, setSelectedEdgeId] = useState("");
  const [segments, setSegments] = useState<EdgeLedgerSegmentRecord[]>([]);
  const [entries, setEntries] = useState<EdgeLedgerEntryRecord[]>([]);
  const [outbox, setOutbox] = useState<S3ArchiveOutboxRecord[]>([]);
  const [hubAudit, setHubAudit] = useState<AuditLedgerEntry[]>([]);
  const [verifyReport, setVerifyReport] =
    useState<EdgeLedgerVerificationReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [verifying, setVerifying] = useState(false);

  const filteredNodes = lineFilter
    ? edgeNodes.filter((n) => n.line_id === lineFilter)
    : edgeNodes;

  useEffect(() => {
    if (
      filteredNodes.length > 0 &&
      !filteredNodes.some((n) => n.id === selectedEdgeId)
    ) {
      setSelectedEdgeId(filteredNodes[0]?.id ?? "");
    } else if (filteredNodes.length === 0) {
      setSelectedEdgeId("");
    }
  }, [filteredNodes, selectedEdgeId]);

  const loadLedgerData = useCallback(async () => {
    setError(null);
    try {
      const [auditRows, outboxRows] = await Promise.all([
        api.listAuditLedger(50).catch(() => []),
        api
          .listS3Outbox({ tenantId: selectedTenantId || undefined, limit: 50 })
          .catch(() => []),
      ]);
      setHubAudit(auditRows);
      setOutbox(outboxRows);
    } catch {
      // Handled per-request above.
    }

    if (!selectedEdgeId) {
      setSegments([]);
      setEntries([]);
      setVerifyReport(null);
      return;
    }

    try {
      const [segs, ents] = await Promise.all([
        api.listEdgeLedgerSegments(selectedEdgeId, 50),
        api.listEdgeLedgerEntries(selectedEdgeId, 1, 100),
      ]);
      setSegments(segs);
      setEntries(ents);
    } catch (err) {
      setError(
        err instanceof HubApiError && err.status === 403
          ? formatRbacDenialHint("ReadAuditLedger", err.message)
          : err instanceof Error
            ? err.message
            : "Failed to load Edge print_ledger.",
      );
    }
  }, [api, selectedTenantId, selectedEdgeId]);

  useEffect(() => {
    void loadLedgerData();
  }, [loadLedgerData]);

  async function handleVerifyChain() {
    if (!selectedEdgeId) return;
    setError(null);
    setVerifying(true);
    try {
      const report = await api.verifyEdgeLedger(selectedEdgeId);
      setVerifyReport(report);
    } catch (err) {
      setVerifyReport(null);
      setError(
        err instanceof HubApiError && err.status === 403
          ? formatRbacDenialHint("ReadAuditLedger", err.message)
          : err instanceof Error
            ? err.message
            : "Cryptographic verification failed.",
      );
    } finally {
      setVerifying(false);
    }
  }

  return (
    <div className="space-y-6">
      {error && (
        <div
          role="alert"
          className="rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-4 py-3 text-sm text-[#b91c1c] dark:text-[#f87171]"
        >
          {error}
        </div>
      )}

      <SurfaceCard elevation={1} className="space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-3">
            <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
              <FileSearch className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              Consolidated Print Ledger & WORM Explorer
            </h2>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <select
              aria-label="Ledger Site Filter"
              value={selectedSiteId}
              onChange={(e) => {
                onSelectSite(e.target.value);
                setLineFilter("");
              }}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
            >
              {sites.map((s) => (
                <option key={s.id} value={s.id}>
                  Site: {s.name}
                </option>
              ))}
            </select>
            <select
              aria-label="Ledger Line Filter"
              value={lineFilter}
              onChange={(e) => setLineFilter(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
            >
              <option value="">All Lines</option>
              {lines.map((l) => (
                <option key={l.id} value={l.id}>
                  Line: {l.name}
                </option>
              ))}
            </select>
            <select
              aria-label="Ledger Edge Node Filter"
              value={selectedEdgeId}
              onChange={(e) => {
                setSelectedEdgeId(e.target.value);
                setVerifyReport(null);
              }}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
            >
              {filteredNodes.map((n) => (
                <option key={n.id} value={n.id}>
                  Edge: {n.display_name}
                </option>
              ))}
            </select>
            <Button
              type="button"
              size="sm"
              variant="primary"
              disabled={!selectedEdgeId || verifying}
              onClick={() => void handleVerifyChain()}
            >
              <ShieldCheck className="h-4 w-4" />
              Verify SHA-512 Chain & PQC Seals
            </Button>
          </div>
        </div>

        {verifyReport && (
          <div
            data-testid="ledger-verification-report"
            className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[#10b981]/40 bg-[#10b981]/10 px-4 py-3 text-xs text-[#047857] dark:text-[#34d399]"
          >
            <div className="flex items-center gap-2 font-semibold">
              <CheckCircle2 className="h-4 w-4" />
              Cryptographic Verification PASSED ({verifyReport.total_entries} entries,{" "}
              {verifyReport.sealed_entries} Ed25519+ML-DSA-65 seals)
            </div>
            <div className="font-mono">
              tip #{verifyReport.last_seq_no} · {verifyReport.last_entry_hash_hex.slice(0, 24)}...
            </div>
          </div>
        )}

        <div className="grid gap-4 lg:grid-cols-2">
          <div className="space-y-2">
            <h3 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
              Ingested Zstd Ledger Segments ({segments.length})
            </h3>
            <div className="max-h-60 overflow-y-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)]">
              <table className="w-full text-left text-xs">
                <thead className="bg-[var(--surface-2)] text-[var(--text-secondary)]">
                  <tr>
                    <th className="px-3 py-2">Seq Range</th>
                    <th className="px-3 py-2">Seals</th>
                    <th className="px-3 py-2">WORM Status</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--border-subtle)]">
                  {segments.map((seg) => (
                    <tr key={seg.id}>
                      <td className="px-3 py-2 font-mono">
                        #{seg.first_seq_no}..#{seg.last_seq_no} ({seg.entry_count})
                      </td>
                      <td className="px-3 py-2 font-mono">{seg.sealed_count}</td>
                      <td className="px-3 py-2">
                        <Badge
                          variant={
                            seg.outbox_status === "ARCHIVED"
                              ? "optical"
                              : seg.outbox_status === "FAILED"
                                ? "safety"
                                : "amber"
                          }
                        >
                          {seg.outbox_status ?? "PENDING"}
                          {seg.retention_mode ? ` (${seg.retention_mode})` : ""}
                        </Badge>
                      </td>
                    </tr>
                  ))}
                  {segments.length === 0 && (
                    <tr>
                      <td colSpan={3} className="px-3 py-4 text-center text-[var(--text-secondary)]">
                        No uploaded Ledger Segments for this Edge node yet.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </div>

          <div className="space-y-2">
            <h3 className="flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
              <Archive className="h-3.5 w-3.5" />
              S3 Object Lock WORM Outbox ({outbox.length})
            </h3>
            <div className="max-h-60 overflow-y-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)]">
              <table className="w-full text-left text-xs">
                <thead className="bg-[var(--surface-2)] text-[var(--text-secondary)]">
                  <tr>
                    <th className="px-3 py-2">Artifact</th>
                    <th className="px-3 py-2">Status</th>
                    <th className="px-3 py-2">Object Key</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--border-subtle)]">
                  {outbox.map((item) => (
                    <tr key={item.id}>
                      <td className="px-3 py-2 font-mono">{item.artifact_kind}</td>
                      <td className="px-3 py-2">
                        <Badge
                          variant={
                            item.status === "ARCHIVED"
                              ? "optical"
                              : item.status === "FAILED"
                                ? "safety"
                                : "amber"
                          }
                        >
                          {item.status}
                        </Badge>
                      </td>
                      <td className="px-3 py-2 font-mono text-[11px] text-[var(--text-secondary)]">
                        {item.s3_object_key}
                      </td>
                    </tr>
                  ))}
                  {outbox.length === 0 && (
                    <tr>
                      <td colSpan={3} className="px-3 py-4 text-center text-[var(--text-secondary)]">
                        No S3 WORM archive outbox items queued yet.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </div>
        </div>

        <div className="space-y-2">
          <h3 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
            Edge Print Ledger Entries ({entries.length})
          </h3>
          <div className="max-h-52 overflow-y-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)]">
            <table className="w-full text-left text-xs">
              <thead className="bg-[var(--surface-2)] text-[var(--text-secondary)]">
                <tr>
                  <th className="px-3 py-2">Seq</th>
                  <th className="px-3 py-2">Event</th>
                  <th className="px-3 py-2">Actor</th>
                  <th className="px-3 py-2">Seal</th>
                  <th className="px-3 py-2">SHA-512 Entry Hash</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--border-subtle)]">
                {entries.map((entry) => (
                  <tr key={`${entry.edge_node_id}-${entry.seq_no}`}>
                    <td className="px-3 py-2 font-mono">#{entry.seq_no}</td>
                    <td className="px-3 py-2 font-medium">{entry.event_type}</td>
                    <td className="px-3 py-2 font-mono text-[var(--text-secondary)]">
                      {entry.actor_id}
                    </td>
                    <td className="px-3 py-2">
                      {entry.has_seal ? (
                        <Badge variant="optical">PQC SEALED</Badge>
                      ) : (
                        <Badge variant="neutral">CHAINED</Badge>
                      )}
                    </td>
                    <td className="px-3 py-2 font-mono text-[11px] text-[var(--text-secondary)]">
                      {entry.entry_hash_hex.slice(0, 24)}...
                    </td>
                  </tr>
                ))}
                {entries.length === 0 && (
                  <tr>
                    <td colSpan={5} className="px-3 py-4 text-center text-[var(--text-secondary)]">
                      No print ledger entries ingested for the selected Edge node yet.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        </div>
      </SurfaceCard>

      <SurfaceCard elevation={1} className="space-y-2">
        <h3 className="text-sm font-semibold text-[var(--text-primary)]">
          Central Hub Control-Plane Audit Ledger ({hubAudit.length})
        </h3>
        <div className="max-h-56 overflow-y-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)]">
          <table className="w-full text-left text-xs">
            <thead className="bg-[var(--surface-2)] text-[var(--text-secondary)]">
              <tr>
                <th className="px-3 py-2">Seq</th>
                <th className="px-3 py-2">Event</th>
                <th className="px-3 py-2">Actor</th>
                <th className="px-3 py-2">Timestamp</th>
                <th className="px-3 py-2">SHA-512 Hash</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              {hubAudit.map((row) => (
                <tr key={row.seq_no}>
                  <td className="px-3 py-2 font-mono">#{row.seq_no}</td>
                  <td className="px-3 py-2 font-medium">{row.event_type}</td>
                  <td className="px-3 py-2 font-mono text-[var(--text-secondary)]">
                    {row.actor_kind}
                  </td>
                  <td className="px-3 py-2 font-mono text-[11px] text-[var(--text-secondary)]">
                    {row.occurred_at}
                  </td>
                  <td className="px-3 py-2 font-mono text-[11px] text-[var(--text-secondary)]">
                    {row.entry_hash_hex.slice(0, 20)}...
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </SurfaceCard>
    </div>
  );
}
