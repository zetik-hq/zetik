import { useState, type FormEvent } from "react";
import { BadgeCheck, Download, Search, ShieldAlert } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type { HubApiClient } from "../api.js";
import type { InspectionRecord, InspectionSearchQuery } from "../types.js";

export interface InspectionPanelProps {
  api: HubApiClient;
  selectedTenantId: string;
}

type QueryKind = "lot" | "sscc";

/** Saves a Blob through a transient object URL, with no network round trip. */
export function saveBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  anchor.rel = "noopener";
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(url);
}

function LabelDuplicate({ record }: { record: InspectionRecord }) {
  const dup = record.label_duplicate;
  if (!dup) {
    return <p className="text-[var(--text-secondary)]">No archived label duplicate for this print.</p>;
  }
  const isImage = dup.content_type.startsWith("image/");
  return (
    <div data-testid="inspection-label-duplicate" className="space-y-1">
      <div className="flex flex-wrap items-center gap-2">
        <Badge variant="neutral">{dup.source}</Badge>
        <span className="font-mono text-[11px] text-[var(--text-secondary)]">
          SHA-256 {dup.sha256_hex.slice(0, 16)}...
        </span>
      </div>
      {isImage ? (
        <img
          src={`data:${dup.content_type};base64,${dup.content_b64}`}
          alt={`Label duplicate for ${record.entry_id}`}
          className="max-h-48 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-white"
        />
      ) : (
        <pre className="max-h-32 overflow-auto rounded-[var(--radius-control)] bg-[var(--surface-1)] p-2 text-[11px]">
          {dup.content_type} ({dup.content_b64.length} base64 chars)
        </pre>
      )}
    </div>
  );
}

/**
 * Sanitary Inspection view: search a recall scope by lot (AI 10) or SSCC
 * (AI 00), show each print's label duplicate and verified approval chain,
 * and download the PDF/A-2b inspection dossier.
 */
export function InspectionPanel({ api, selectedTenantId }: InspectionPanelProps) {
  const [kind, setKind] = useState<QueryKind>("lot");
  const [value, setValue] = useState("");
  const [records, setRecords] = useState<InspectionRecord[] | null>(null);
  const [elapsedMs, setElapsedMs] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [downloading, setDownloading] = useState<string | null>(null);
  const [lastQuery, setLastQuery] = useState<InspectionSearchQuery | null>(null);
  const [nextCursor, setNextCursor] = useState<string | null>(null);

  async function handleSearch(e: FormEvent) {
    e.preventDefault();
    const query = value.trim();
    if (!query || !selectedTenantId) return;
    setBusy(true);
    setError(null);
    const started = performance.now();
    const search: InspectionSearchQuery = kind === "lot" ? { lot: query } : { sscc: query };
    try {
      const res = await api.searchInspection(selectedTenantId, search);
      setRecords(res.records);
      setLastQuery(search);
      setNextCursor(res.next_cursor ?? null);
      setElapsedMs(Math.round(performance.now() - started));
    } catch (err) {
      setRecords(null);
      setNextCursor(null);
      setError(err instanceof Error ? err.message : "Inspection search failed.");
    } finally {
      setBusy(false);
    }
  }

  async function handleLoadMore() {
    if (!lastQuery || !nextCursor || !selectedTenantId) return;
    setBusy(true);
    setError(null);
    try {
      const res = await api.searchInspection(selectedTenantId, { ...lastQuery, cursor: nextCursor });
      setRecords((prev) => [...(prev ?? []), ...res.records]);
      setNextCursor(res.next_cursor ?? null);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Inspection search failed.");
    } finally {
      setBusy(false);
    }
  }

  async function handleDossier(entryId: string) {
    setDownloading(entryId);
    setError(null);
    try {
      const blob = await api.downloadInspectionDossier(entryId);
      saveBlob(blob, `inspection-dossier-${entryId}.pdf`);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Dossier download failed.");
    } finally {
      setDownloading(null);
    }
  }

  return (
    <div className="space-y-4" data-testid="inspection-panel">
      <SurfaceCard elevation={1} className="space-y-3">
        <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
          <Search className="h-4 w-4 text-[var(--color-thermal-orange)]" />
          Sanitary Inspection
        </h2>
        <form onSubmit={(e) => void handleSearch(e)} className="flex flex-wrap gap-2">
          <select
            aria-label="Inspection Query Kind"
            value={kind}
            onChange={(e) => setKind(e.target.value as QueryKind)}
            className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
          >
            <option value="lot">Lot (AI 10)</option>
            <option value="sscc">SSCC (AI 00)</option>
          </select>
          <input
            type="text"
            aria-label="Inspection Query"
            value={value}
            onChange={(e) => setValue(e.target.value)}
            placeholder={kind === "lot" ? "LOT-2026-001" : "00376123450000000018"}
            className="min-w-0 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-sm"
            required
          />
          <Button type="submit" size="sm" variant="primary" disabled={busy || !selectedTenantId}>
            <Search className="h-3.5 w-3.5" />
            Search
          </Button>
        </form>
        {error && (
          <p role="alert" className="text-xs text-[#b91c1c] dark:text-[#f87171]">
            {error}
          </p>
        )}
        {records && (
          <p data-testid="inspection-summary" className="text-xs text-[var(--text-secondary)]">
            {records.length} print record(s) found in {elapsedMs} ms
            {nextCursor ? "; more records match." : "."}
          </p>
        )}
      </SurfaceCard>

      {records?.map((r) => (
        <SurfaceCard key={r.entry_id} elevation={1} className="space-y-3 text-xs" data-testid="inspection-record">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="space-y-0.5">
              <div className="font-mono font-semibold text-[var(--text-primary)]">
                {r.lot_number ? `Lot ${r.lot_number}` : ""} {r.sscc ? `SSCC ${r.sscc}` : ""}
              </div>
              <div className="text-[var(--text-secondary)]">
                {r.event_type} · seq {r.seq_no} · {r.occurred_at} · node {r.edge_node_id}
              </div>
              <div className="font-mono text-[11px] text-[var(--text-secondary)]">
                Ledger {r.ledger_anchor.segment_id} · entry {r.ledger_anchor.entry_hash_hex.slice(0, 16)}...
                {r.ledger_anchor.seal_seq_no !== null ? ` · sealed #${r.ledger_anchor.seal_seq_no}` : " · unsealed"}
              </div>
            </div>
            <Button
              type="button"
              size="sm"
              variant="secondary"
              disabled={downloading === r.entry_id}
              onClick={() => void handleDossier(r.entry_id)}
            >
              <Download className="h-3.5 w-3.5" />
              Download PDF/A-2b Dossier
            </Button>
          </div>

          <LabelDuplicate record={r} />

          <div className="space-y-1" data-testid="inspection-approval-chain">
            <div className="font-semibold text-[var(--text-primary)]">Approval chain</div>
            {r.approval_chain.length === 0 && (
              <p className="text-[var(--text-secondary)]">No approval recorded for this template commit.</p>
            )}
            {r.approval_chain.map((a) => (
              <div
                key={a.approval_id}
                data-testid="inspection-approval"
                className="flex flex-wrap items-center gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] px-2 py-1"
              >
                {a.verified ? (
                  <Badge variant="optical">
                    <BadgeCheck className="h-3 w-3" />
                    PQC VERIFIED
                  </Badge>
                ) : (
                  <Badge variant="amber">
                    <ShieldAlert className="h-3 w-3" />
                    UNVERIFIED
                  </Badge>
                )}
                <span>{a.target_kind}</span>
                <span className="font-mono">{a.decision}</span>
                {a.signature_meaning && <span>{a.signature_meaning}</span>}
                <span className="text-[var(--text-secondary)]">
                  {a.approver_role} {a.approver_id} · {a.signed_at}
                </span>
              </div>
            ))}
          </div>
        </SurfaceCard>
      ))}

      {nextCursor && (
        <Button
          type="button"
          size="sm"
          variant="secondary"
          disabled={busy}
          onClick={() => void handleLoadMore()}
          data-testid="inspection-load-more"
        >
          Load more records
        </Button>
      )}
    </div>
  );
}
