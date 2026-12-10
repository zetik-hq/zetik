import { useCallback, useEffect, useState, type FormEvent } from "react";
import { AlertTriangle, Hash, Layers, Plus } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import { HubApiError, type HubApiClient } from "../api.js";
import { formatRbacDenialHint } from "../rbac.js";
import {
  ALL_SERIAL_SCHEMES,
  type EdgeNodeRecord,
  type SerialLeaseRecord,
  type SerialPoolRecord,
  type SerialScheme,
  type SiteRecord,
} from "../types.js";

export interface SerialLeasesPanelProps {
  api: HubApiClient;
  selectedTenantId: string;
  sites: SiteRecord[];
  edgeNodes: EdgeNodeRecord[];
}

export function computeLeaseConsumptionPct(lease: SerialLeaseRecord): number {
  const total = Math.max(1, lease.range_end - lease.range_start + 1);
  return Math.min(100, Math.round((lease.consumed_count / total) * 100));
}

export function SerialLeasesPanel({
  api,
  selectedTenantId,
  sites,
  edgeNodes,
}: SerialLeasesPanelProps) {
  const [pools, setPools] = useState<SerialPoolRecord[]>([]);
  const [selectedPoolId, setSelectedPoolId] = useState("");
  const [leases, setLeases] = useState<SerialLeaseRecord[]>([]);

  const [poolName, setPoolName] = useState("");
  const [scheme, setScheme] = useState<SerialScheme>("SSCC_18");
  const [prefix, setPrefix] = useState("03456789");
  const [siteId, setSiteId] = useState("");
  const [maxValue, setMaxValue] = useState("100000");
  const [sliceSize, setSliceSize] = useState("1000");
  const [watermarkPct, setWatermarkPct] = useState("70");
  const [lowWatermark, setLowWatermark] = useState("5000");

  const [allocEdgeNodeId, setAllocEdgeNodeId] = useState("");
  const [allocSliceSize, setAllocSliceSize] = useState("");
  const [feedback, setFeedback] = useState<{ kind: "ok" | "error"; text: string } | null>(
    null,
  );

  const loadPools = useCallback(async () => {
    if (!selectedTenantId) {
      setPools([]);
      setSelectedPoolId("");
      setLeases([]);
      return;
    }
    try {
      const list = await api.listSerialPools(selectedTenantId);
      setPools(list);
      if (list.length > 0 && !list.some((p) => p.id === selectedPoolId)) {
        setSelectedPoolId(list[0]?.id ?? "");
      } else if (list.length === 0) {
        setSelectedPoolId("");
        setLeases([]);
      }
    } catch {
      setPools([]);
    }
  }, [api, selectedTenantId, selectedPoolId]);

  const loadLeases = useCallback(async () => {
    if (!selectedPoolId) {
      setLeases([]);
      return;
    }
    try {
      setLeases(await api.listSerialLeases(selectedPoolId));
    } catch {
      setLeases([]);
    }
  }, [api, selectedPoolId]);

  useEffect(() => {
    void loadPools();
  }, [loadPools]);

  useEffect(() => {
    void loadLeases();
  }, [loadLeases]);

  useEffect(() => {
    if (edgeNodes.length > 0 && !edgeNodes.some((n) => n.id === allocEdgeNodeId)) {
      setAllocEdgeNodeId(edgeNodes[0]?.id ?? "");
    }
  }, [edgeNodes, allocEdgeNodeId]);

  async function handleCreatePool(e: FormEvent) {
    e.preventDefault();
    if (!selectedTenantId) return;
    setFeedback(null);
    try {
      const created = await api.createSerialPool(selectedTenantId, {
        site_id: siteId || null,
        name: poolName.trim(),
        scheme,
        prefix: prefix.trim() || undefined,
        min_value: 1,
        max_value: Number.parseInt(maxValue, 10) || 100_000,
        step: 1,
        default_slice_size: Number.parseInt(sliceSize, 10) || 1000,
        watermark_pct: Number.parseInt(watermarkPct, 10) || 70,
        low_watermark: Number.parseInt(lowWatermark, 10) || 0,
      });
      setPoolName("");
      await loadPools();
      setSelectedPoolId(created.id);
      setFeedback({ kind: "ok", text: `Serial pool "${created.name}" created.` });
    } catch (err) {
      setFeedback({
        kind: "error",
        text:
          err instanceof HubApiError && err.status === 403
            ? formatRbacDenialHint("ManageSerialPools", err.message)
            : err instanceof Error
              ? err.message
              : "Failed to create serial pool.",
      });
    }
  }

  async function handleAllocateLease(e: FormEvent) {
    e.preventDefault();
    if (!selectedPoolId || !allocEdgeNodeId) return;
    setFeedback(null);
    try {
      const parsedSlice = Number.parseInt(allocSliceSize, 10);
      const lease = await api.allocateSerialLease(
        selectedPoolId,
        allocEdgeNodeId,
        Number.isFinite(parsedSlice) && parsedSlice > 0 ? parsedSlice : undefined,
      );
      await Promise.all([loadPools(), loadLeases()]);
      setFeedback({
        kind: "ok",
        text: `Allocated exclusive Range Lease [${lease.range_start}..${lease.range_end}] to ${lease.edge_node_id}.`,
      });
    } catch (err) {
      setFeedback({
        kind: "error",
        text:
          err instanceof HubApiError && err.status === 403
            ? formatRbacDenialHint("ManageSerialPools", err.message)
            : err instanceof Error
              ? err.message
              : "Failed to allocate Range Lease.",
      });
    }
  }

  async function handleCloseLease(lease: SerialLeaseRecord) {
    setFeedback(null);
    try {
      await api.closeSerialLease(
        lease.id,
        "RELEASED",
        lease.cursor,
        "Operator explicit lease return via hub-ui",
      );
      await loadLeases();
      setFeedback({ kind: "ok", text: `Range Lease ${lease.id} closed (RELEASED).` });
    } catch (err) {
      setFeedback({
        kind: "error",
        text: err instanceof Error ? err.message : "Failed to close Range Lease.",
      });
    }
  }

  const activePool = pools.find((p) => p.id === selectedPoolId);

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

      <div className="grid gap-6 lg:grid-cols-2">
        <SurfaceCard elevation={1} className="space-y-3">
          <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
            <Hash className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            Central Serial Pools ({pools.length})
          </h2>

          <div className="space-y-2">
            {pools.map((p) => {
              const remaining = Math.max(0, p.max_value - p.next_value + 1);
              const isLowBuffer = remaining <= p.low_watermark;
              return (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => setSelectedPoolId(p.id)}
                  className={`flex w-full flex-col gap-1 rounded-[var(--radius-control)] border p-3 text-left text-xs transition-colors ${
                    p.id === selectedPoolId
                      ? "border-[var(--color-thermal-orange)] bg-[var(--surface-2)]"
                      : "border-[var(--border-subtle)] bg-[var(--surface-0)] hover:bg-[var(--surface-2)]"
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-sm font-semibold text-[var(--text-primary)]">
                      {p.name}
                    </span>
                    <div className="flex items-center gap-1.5">
                      <Badge variant="neutral">{p.scheme}</Badge>
                      {isLowBuffer && (
                        <Badge variant="safety">
                          <AlertTriangle className="h-3 w-3" />
                          LOW BUFFER
                        </Badge>
                      )}
                    </div>
                  </div>
                  <div className="flex flex-wrap gap-3 font-mono text-[11px] text-[var(--text-secondary)]">
                    <span>next: {p.next_value}</span>
                    <span>max: {p.max_value}</span>
                    <span>remaining: {remaining}</span>
                    <span>watermark: {p.watermark_pct}%</span>
                  </div>
                </button>
              );
            })}
            {pools.length === 0 && (
              <div className="rounded-[var(--radius-control)] border border-dashed border-[var(--border-subtle)] p-4 text-xs text-[var(--text-secondary)]">
                No central serial pools configured for this tenant yet.
              </div>
            )}
          </div>
        </SurfaceCard>

        <SurfaceCard elevation={1} className="space-y-3">
          <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
            <Plus className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            Create Central Serial Pool
          </h2>
          <form onSubmit={handleCreatePool} className="grid gap-2 sm:grid-cols-2">
            <input
              type="text"
              value={poolName}
              onChange={(e) => setPoolName(e.target.value)}
              placeholder="Pool name (e.g. EU-SSCC-Pallets)"
              aria-label="Serial Pool Name"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <select
              aria-label="Serial Scheme"
              value={scheme}
              onChange={(e) => setScheme(e.target.value as SerialScheme)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            >
              {ALL_SERIAL_SCHEMES.map((s) => (
                <option key={s} value={s}>
                  {s}
                </option>
              ))}
            </select>
            <input
              type="text"
              value={prefix}
              onChange={(e) => setPrefix(e.target.value)}
              placeholder="GS1 / Scheme Prefix"
              aria-label="Serial Pool Prefix"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            />
            <select
              aria-label="Serial Pool Site"
              value={siteId}
              onChange={(e) => setSiteId(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
            >
              <option value="">Tenant-wide pool</option>
              {sites.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </select>
            <input
              type="number"
              value={maxValue}
              onChange={(e) => setMaxValue(e.target.value)}
              placeholder="Max serial value"
              aria-label="Serial Pool Max Value"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              required
            />
            <input
              type="number"
              value={sliceSize}
              onChange={(e) => setSliceSize(e.target.value)}
              placeholder="Default slice size"
              aria-label="Default Slice Size"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            />
            <input
              type="number"
              min={1}
              max={99}
              value={watermarkPct}
              onChange={(e) => setWatermarkPct(e.target.value)}
              placeholder="Pre-fetch watermark %"
              aria-label="Watermark Percentage"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            />
            <input
              type="number"
              min={0}
              value={lowWatermark}
              onChange={(e) => setLowWatermark(e.target.value)}
              placeholder="Low buffer alert threshold"
              aria-label="Low Watermark Alert"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            />
            <Button
              type="submit"
              size="sm"
              variant="primary"
              className="sm:col-span-2"
              disabled={!selectedTenantId}
            >
              Create Serial Pool
            </Button>
          </form>
        </SurfaceCard>
      </div>

      <SurfaceCard elevation={1} className="space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
            <Layers className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            Offline Collision-Free Range Leases
            {activePool ? ` — ${activePool.name}` : ""}
          </h2>
          {activePool && (
            <form onSubmit={handleAllocateLease} className="flex flex-wrap items-center gap-2">
              <select
                aria-label="Target Edge Node for Lease"
                value={allocEdgeNodeId}
                onChange={(e) => setAllocEdgeNodeId(e.target.value)}
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
              >
                {edgeNodes.map((n) => (
                  <option key={n.id} value={n.id}>
                    {n.display_name} ({n.hostname})
                  </option>
                ))}
              </select>
              <input
                type="number"
                value={allocSliceSize}
                onChange={(e) => setAllocSliceSize(e.target.value)}
                placeholder={`Slice (${activePool.default_slice_size})`}
                aria-label="Lease Slice Size Override"
                className="w-28 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              />
              <Button
                type="submit"
                size="sm"
                variant="primary"
                disabled={!allocEdgeNodeId}
              >
                Allocate Range Lease
              </Button>
            </form>
          )}
        </div>

        <div className="overflow-x-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)]">
          <table className="w-full text-left text-xs">
            <thead className="bg-[var(--surface-2)] text-[var(--text-secondary)]">
              <tr>
                <th className="px-3 py-2">Edge Node</th>
                <th className="px-3 py-2">Range Slice</th>
                <th className="px-3 py-2">Status & Slot</th>
                <th className="px-3 py-2">Consumption vs Watermark</th>
                <th className="px-3 py-2 text-right">Actions</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              {leases.map((lease, idx) => {
                const pct = computeLeaseConsumptionPct(lease);
                const threshold = activePool?.watermark_pct ?? 70;
                const lowBufferAlert = lease.status === "ACTIVE" && pct >= threshold;
                const node = edgeNodes.find((n) => n.id === lease.edge_node_id);
                return (
                  <tr key={lease.id}>
                    <td className="px-3 py-2 font-medium">
                      {node ? node.display_name : lease.edge_node_id}
                    </td>
                    <td className="px-3 py-2 font-mono">
                      [{lease.range_start} .. {lease.range_end}]
                    </td>
                    <td className="px-3 py-2">
                      <div className="flex items-center gap-1.5">
                        <Badge
                          variant={
                            lease.status === "ACTIVE"
                              ? "optical"
                              : lease.status === "EXHAUSTED"
                                ? "amber"
                                : "neutral"
                          }
                        >
                          {lease.status}
                        </Badge>
                        {lease.status === "ACTIVE" && (
                          <Badge variant="neutral">
                            {idx === 0 ? "ACTIVE SLICE" : "STANDBY SLICE"}
                          </Badge>
                        )}
                      </div>
                    </td>
                    <td className="px-3 py-2">
                      <div className="flex items-center gap-2 font-mono">
                        <span>{pct}%</span>
                        <span className="text-[var(--text-secondary)]">
                          (watermark {threshold}%)
                        </span>
                        {lowBufferAlert && (
                          <Badge variant="safety">PRE-FETCH ALERT</Badge>
                        )}
                      </div>
                    </td>
                    <td className="px-3 py-2 text-right">
                      {lease.status === "ACTIVE" && (
                        <Button
                          type="button"
                          size="sm"
                          variant="outline"
                          onClick={() => handleCloseLease(lease)}
                        >
                          Return Lease
                        </Button>
                      )}
                    </td>
                  </tr>
                );
              })}
              {leases.length === 0 && (
                <tr>
                  <td colSpan={5} className="px-3 py-6 text-center text-[var(--text-secondary)]">
                    No Range Leases allocated for this pool yet.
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
