import { useState } from "react";
import { ClipboardCheck, Download, FileCheck2, PackageSearch, PlayCircle } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import { HubApiError, type HubApiClient } from "../api.js";
import { formatRbacDenialHint } from "../rbac.js";
import { saveBlob } from "./InspectionPanel.js";
import type {
  ArchivedQualificationReport,
  InstallationQualificationRecord,
  IqProbeStatus,
  OperationalQualificationRecord,
  QualificationRun,
  SbomExportResponse,
  SbomVerificationResponse,
} from "../types.js";

export interface QualificationPanelProps {
  api: HubApiClient;
  selectedTenantId: string;
}

const IQ_BADGE: Record<IqProbeStatus, "optical" | "amber" | "neutral"> = {
  PASS: "optical",
  WARN: "amber",
  FAIL: "amber",
  SKIPPED_DEV_UNSIGNED: "neutral",
};

/** Counts each status so reviewers see the breakdown at a glance. */
export function countStatuses(statuses: readonly string[]): [string, number][] {
  const counts = new Map<string, number>();
  for (const s of statuses) counts.set(s, (counts.get(s) ?? 0) + 1);
  return [...counts.entries()];
}

function decodeBase64(b64: string): Uint8Array<ArrayBuffer> {
  const bin = atob(b64);
  const bytes = new Uint8Array(new ArrayBuffer(bin.length));
  for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

function downloadReport(report: ArchivedQualificationReport, kind: "iq" | "oq") {
  saveBlob(new Blob([decodeBase64(report.pdf_base64)], { type: "application/pdf" }), `${kind}-report-${report.run_id}.pdf`);
}

function describeError(err: unknown): string {
  if (err instanceof HubApiError && err.status === 403) {
    return formatRbacDenialHint("RunQualification", err.message);
  }
  return err instanceof Error ? err.message : "Request failed.";
}

function Breakdown({ statuses, testId }: { statuses: readonly string[]; testId: string }) {
  return (
    <div data-testid={testId} className="flex flex-wrap gap-1.5">
      {countStatuses(statuses).map(([status, n]) => (
        <Badge key={status} variant={status === "PASS" ? "optical" : status === "SKIPPED_DEV_UNSIGNED" ? "neutral" : "amber"}>
          {status}: {n}
        </Badge>
      ))}
    </div>
  );
}

/**
 * Qualification & Homologation: one-click IQ and OQ runs with signed PDF
 * reports, plus the CycloneDX 1.6 SBOM export and its signature check.
 */
export function QualificationPanel({ api, selectedTenantId }: QualificationPanelProps) {
  const [iq, setIq] = useState<QualificationRun<InstallationQualificationRecord> | null>(null);
  const [oq, setOq] = useState<QualificationRun<OperationalQualificationRecord> | null>(null);
  const [sbom, setSbom] = useState<SbomExportResponse | null>(null);
  const [sbomCheck, setSbomCheck] = useState<SbomVerificationResponse | null>(null);
  const [busy, setBusy] = useState<"iq" | "oq" | "sbom" | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function run<T>(kind: "iq" | "oq" | "sbom", op: () => Promise<T>, onDone: (v: T) => void) {
    setBusy(kind);
    setError(null);
    try {
      onDone(await op());
    } catch (err) {
      setError(describeError(err));
    } finally {
      setBusy(null);
    }
  }

  async function handleSbom() {
    await run(
      "sbom",
      async () => {
        const exported = await api.exportSbom();
        const verified = await api.verifySbom(exported.sbom_base64, exported.envelope_base64);
        return { exported, verified };
      },
      ({ exported, verified }) => {
        setSbom(exported);
        setSbomCheck(verified);
      },
    );
  }

  function handleSbomDownload() {
    if (!sbom) return;
    saveBlob(new Blob([decodeBase64(sbom.sbom_base64)], { type: "application/vnd.cyclonedx+json" }), "zetik-sbom.cdx.json");
    saveBlob(new Blob([decodeBase64(sbom.envelope_base64)], { type: "application/json" }), "zetik-sbom.sig.json");
  }

  return (
    <div className="space-y-4" data-testid="qualification-panel">
      {error && (
        <div role="alert" className="rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-4 py-3 text-sm text-[#b91c1c] dark:text-[#f87171]">
          {error}
        </div>
      )}
      <div className="grid gap-4 lg:grid-cols-2">
        <SurfaceCard elevation={1} className="space-y-3 text-xs" data-testid="iq-card">
          <div className="flex items-center justify-between gap-2">
            <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
              <ClipboardCheck className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              Installation Qualification (IQ)
            </h2>
            <Button
              type="button"
              size="sm"
              variant="primary"
              disabled={busy !== null || !selectedTenantId}
              onClick={() => void run("iq", () => api.runInstallationQualification(selectedTenantId), setIq)}
            >
              <PlayCircle className="h-3.5 w-3.5" />
              Run IQ
            </Button>
          </div>
          {iq && (
            <div className="space-y-2">
              <div className="flex flex-wrap items-center gap-2">
                <Badge variant={iq.qualification.passed ? "optical" : "amber"}>
                  {iq.qualification.passed ? "IQ PASSED" : "IQ FAILED"}
                </Badge>
                {iq.qualification.non_production && <Badge variant="amber">NON-PRODUCTION</Badge>}
                <span className="text-[var(--text-secondary)]">
                  {iq.qualification.environment} · {iq.duration_ms} ms
                </span>
              </div>
              <Breakdown statuses={iq.qualification.probes.map((p) => p.status)} testId="iq-breakdown" />
              {iq.qualification.probes.map((p) => (
                <div key={p.id} data-testid="iq-probe" className="flex flex-wrap items-center gap-2">
                  <Badge variant={IQ_BADGE[p.status]}>{p.status}</Badge>
                  <span className="font-mono">{p.id}</span>
                  <span>{p.name}</span>
                  <span className="text-[var(--text-secondary)]">{p.detail}</span>
                </div>
              ))}
              <Button type="button" size="sm" variant="secondary" onClick={() => downloadReport(iq.report, "iq")}>
                <Download className="h-3.5 w-3.5" />
                Download IQ PDF
              </Button>
            </div>
          )}
        </SurfaceCard>

        <SurfaceCard elevation={1} className="space-y-3 text-xs" data-testid="oq-card">
          <div className="flex items-center justify-between gap-2">
            <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
              <FileCheck2 className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              Operational Qualification (OQ)
            </h2>
            <Button
              type="button"
              size="sm"
              variant="primary"
              disabled={busy !== null || !selectedTenantId}
              onClick={() => void run("oq", () => api.runOperationalQualification(selectedTenantId), setOq)}
            >
              <PlayCircle className="h-3.5 w-3.5" />
              Run OQ
            </Button>
          </div>
          {oq && (
            <div className="space-y-2">
              <div className="flex flex-wrap items-center gap-2">
                <Badge variant={oq.qualification.passed ? "optical" : "amber"}>
                  {oq.qualification.passed ? "OQ PASSED" : "OQ FAILED"}
                </Badge>
                <span className="text-[var(--text-secondary)]">
                  {oq.qualification.checks.length} checks · {oq.duration_ms} ms
                </span>
              </div>
              <Breakdown
                statuses={oq.qualification.checks.map((c) => (c.passed ? "PASS" : "FAIL"))}
                testId="oq-breakdown"
              />
              <div className="max-h-64 space-y-1 overflow-auto">
                {oq.qualification.checks.map((c) => (
                  <div key={c.id} data-testid="oq-check" className="flex flex-wrap items-center gap-2">
                    <Badge variant={c.passed ? "optical" : "amber"}>{c.passed ? "PASS" : "FAIL"}</Badge>
                    <span className="font-mono">{c.id}</span>
                    <span>{c.name}</span>
                  </div>
                ))}
              </div>
              <Button type="button" size="sm" variant="secondary" onClick={() => downloadReport(oq.report, "oq")}>
                <Download className="h-3.5 w-3.5" />
                Download OQ PDF
              </Button>
            </div>
          )}
        </SurfaceCard>
      </div>

      <SurfaceCard elevation={1} className="space-y-3 text-xs" data-testid="sbom-card">
        <div className="flex items-center justify-between gap-2">
          <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
            <PackageSearch className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            Software Bill of Materials
          </h2>
          <Button type="button" size="sm" variant="primary" disabled={busy !== null} onClick={() => void handleSbom()}>
            Export & Verify SBOM
          </Button>
        </div>
        {sbom && (
          <div className="space-y-2">
            <div className="flex flex-wrap items-center gap-2">
              <Badge variant="neutral">
                {sbom.format} {sbom.spec_version}
              </Badge>
              <span className="font-mono text-[11px] text-[var(--text-secondary)]">
                SHA-512 {sbom.sbom_sha512.slice(0, 32)}...
              </span>
            </div>
            {sbomCheck && (
              <div data-testid="sbom-verification" className="space-y-1">
                <Badge variant={sbomCheck.valid ? "optical" : "amber"}>
                  {sbomCheck.valid ? "SIGNATURE VALID" : "SIGNATURE INVALID"}
                </Badge>
                {sbomCheck.checks.map((c) => (
                  <div key={c.kind} className="flex gap-2">
                    <span className="font-mono">{c.kind}</span>
                    <span>{c.status}</span>
                  </div>
                ))}
              </div>
            )}
            <Button type="button" size="sm" variant="secondary" onClick={handleSbomDownload}>
              <Download className="h-3.5 w-3.5" />
              Download SBOM + Signature
            </Button>
          </div>
        )}
      </SurfaceCard>
    </div>
  );
}
