import { useState } from "react";
import { Check, Copy, HardDrive, KeyRound, Package, ShieldCheck, Terminal } from "lucide-react";
import { Badge, SurfaceCard, useI18n } from "@zetik/ui";
import { DOWNLOADS_DICTIONARY } from "../downloads/i18n.js";
import {
  RELEASE_MANIFEST,
  type ReleaseArtifact,
  type ReleaseArtifactCategory,
} from "../downloads/release-manifest.js";

async function copyTextToClipboard(text: string): Promise<boolean> {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      return false;
    }
  }
  return false;
}

/**
 * Air-Gap Download Center & Open Documentation (`/downloads`, `/fr/downloads`).
 * Populated strictly from the statically bundled versioned JSON release manifest
 * with zero runtime external network calls.
 */
export function DownloadsPage() {
  const { locale, t } = useI18n(DOWNLOADS_DICTIONARY);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const handleCopy = async (id: string, value: string) => {
    await copyTextToClipboard(value);
    setCopiedId(id);
  };

  const sections: ReadonlyArray<{
    category: ReleaseArtifactCategory;
    title: string;
    desc: string;
    icon: typeof HardDrive;
    testId: string;
  }> = [
    {
      category: "appliance",
      title: t("catApplianceTitle"),
      desc: t("catApplianceDesc"),
      icon: HardDrive,
      testId: "downloads-section-appliance",
    },
    {
      category: "edge_binary",
      title: t("catEdgeTitle"),
      desc: t("catEdgeDesc"),
      icon: Terminal,
      testId: "downloads-section-edge",
    },
    {
      category: "erp_addon",
      title: t("catErpTitle"),
      desc: t("catErpDesc"),
      icon: Package,
      testId: "downloads-section-erp",
    },
  ];

  const renderArtifactTable = (artifacts: readonly ReleaseArtifact[]) => (
    <div className="overflow-x-auto">
      <table className="w-full border-collapse text-left text-xs">
        <thead>
          <tr className="border-b border-[var(--border-strong)] text-[11px] uppercase text-[var(--text-muted)]">
            <th className="py-2 pr-3 font-semibold">{t("colArtifact")}</th>
            <th className="py-2 pr-3 font-semibold">{t("colPlatform")}</th>
            <th className="py-2 pr-3 font-semibold">{t("colLicense")}</th>
            <th className="py-2 font-semibold">{t("colChecksum")}</th>
          </tr>
        </thead>
        <tbody className="divide-y divide-[var(--border-subtle)]">
          {artifacts.map((artifact) => {
            const isCopied = copiedId === artifact.id;
            const label = locale === "fr" ? artifact.nameFr : artifact.name;
            const summary = locale === "fr" ? artifact.targetSummaryFr : artifact.targetSummary;
            return (
              <tr key={artifact.id} data-testid={`artifact-row-${artifact.id}`}>
                <td className="py-3 pr-3 align-top">
                  <div className="font-semibold text-[var(--text-primary)]">{label}</div>
                  <div className="mt-0.5 text-[11px] text-[var(--text-muted)]">{summary}</div>
                  <div className="mt-1 font-mono text-[11px] text-[var(--text-secondary)]">
                    <a
                      href={artifact.downloadPath}
                      download={artifact.fileName}
                      data-testid={`artifact-link-${artifact.id}`}
                      className="text-[var(--color-thermal-orange)] hover:underline"
                    >
                      {artifact.fileName}
                    </a>
                  </div>
                </td>
                <td className="py-3 pr-3 align-top">
                  <div className="flex flex-wrap gap-1.5">
                    <Badge variant="neutral">{artifact.format}</Badge>
                    <Badge variant="optical">{artifact.arch}</Badge>
                  </div>
                </td>
                <td className="py-3 pr-3 align-top font-mono text-[11px]">
                  <div>{artifact.license}</div>
                  <div className="text-[var(--text-muted)]">{artifact.sizeLabel}</div>
                </td>
                <td className="py-3 align-top">
                  <div className="flex flex-col gap-1.5">
                    <code
                      data-testid={`artifact-sha512-${artifact.id}`}
                      className="max-w-[260px] break-all rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2 py-1 font-mono text-[10px] text-[var(--text-secondary)]"
                    >
                      {artifact.sha512}
                    </code>
                    <button
                      type="button"
                      data-testid={`copy-sha512-${artifact.id}`}
                      onClick={() => void handleCopy(artifact.id, artifact.sha512)}
                      className="inline-flex w-fit cursor-pointer items-center gap-1.5 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-2.5 py-1 text-[11px] font-medium text-[var(--text-primary)] transition-colors hover:border-[var(--color-thermal-orange)]"
                    >
                      {isCopied ? (
                        <>
                          <Check className="h-3 w-3 text-[#047857] dark:text-[#34d399]" />
                          {t("copied")}
                        </>
                      ) : (
                        <>
                          <Copy className="h-3 w-3" />
                          {t("copySha512")}
                        </>
                      )}
                    </button>
                  </div>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );

  return (
    <div data-testid="downloads-page" className="flex flex-col gap-5">
      {/* Header */}
      <section className="flex flex-col gap-3 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Badge variant="optical">{t("eyebrow")}</Badge>
          <span data-testid="downloads-release-meta" className="font-mono text-xs text-[var(--text-muted)]">
            {t("releaseMeta", {
              version: RELEASE_MANIFEST.releaseVersion,
              manifestVersion: RELEASE_MANIFEST.manifestVersion,
              date: RELEASE_MANIFEST.releaseDate,
            })}
          </span>
        </div>
        <h1 className="text-xl font-semibold tracking-tight sm:text-2xl">{t("title")}</h1>
        <p className="max-w-3xl text-sm text-[var(--text-secondary)]">{t("subtitle")}</p>
      </section>

      {/* Public Zetik Cold Root Fingerprint Card */}
      <SurfaceCard elevation={1} data-testid="cold-root-card" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <KeyRound className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            <h2 className="text-sm font-semibold">{t("coldRootTitle")}</h2>
          </div>
          <Badge variant="optical">{RELEASE_MANIFEST.coldRoot.suite}</Badge>
        </div>

        <div className="grid gap-3 text-xs sm:grid-cols-2">
          <div>
            <span className="block text-[11px] uppercase text-[var(--text-muted)]">
              {t("coldRootKeyIdLabel")}
            </span>
            <span className="font-mono font-semibold">{RELEASE_MANIFEST.coldRoot.keyId}</span>
          </div>
          <div>
            <span className="block text-[11px] uppercase text-[var(--text-muted)]">
              {t("coldRootSuiteLabel")}
            </span>
            <span className="font-mono font-semibold">{RELEASE_MANIFEST.coldRoot.standard}</span>
          </div>
        </div>

        <div className="flex flex-col gap-2">
          <span className="text-[11px] uppercase text-[var(--text-muted)]">
            {t("coldRootFingerprintLabel")}
          </span>
          <code
            data-testid="cold-root-fingerprint"
            className="break-all rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3 font-mono text-[11px] text-[var(--text-primary)]"
          >
            {RELEASE_MANIFEST.coldRoot.sha512Fingerprint}
          </code>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <button
              type="button"
              data-testid="copy-cold-root-fingerprint"
              onClick={() =>
                void handleCopy("cold-root", RELEASE_MANIFEST.coldRoot.sha512Fingerprint)
              }
              className="inline-flex cursor-pointer items-center gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-0)] px-3 py-1.5 text-xs font-semibold text-[var(--text-primary)] transition-colors hover:border-[var(--color-thermal-orange)]"
            >
              {copiedId === "cold-root" ? (
                <>
                  <Check className="h-3.5 w-3.5 text-[#047857] dark:text-[#34d399]" />
                  {t("copied")}
                </>
              ) : (
                <>
                  <Copy className="h-3.5 w-3.5" />
                  {t("copyFingerprint")}
                </>
              )}
            </button>
            <span className="text-[11px] text-[var(--text-muted)]">{t("verifyHint")}</span>
          </div>
          <pre className="overflow-x-auto rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5 font-mono text-[11px] text-[var(--text-secondary)]">
            {`sha512sum -c SHA512SUMS\nzetik-image verify-release --trust-root ${RELEASE_MANIFEST.coldRoot.keyId}.pub --release-dir .`}
          </pre>
        </div>
      </SurfaceCard>

      {/* Artifact Categories */}
      {sections.map(({ category, title, desc, icon: Icon, testId }) => {
        const items = RELEASE_MANIFEST.artifacts.filter((a) => a.category === category);
        return (
          <SurfaceCard key={category} elevation={1} data-testid={testId} className="flex flex-col gap-3">
            <div>
              <div className="flex items-center gap-2">
                <Icon className="h-4 w-4 text-[var(--color-thermal-orange)]" />
                <h2 className="text-sm font-semibold">{title}</h2>
              </div>
              <p className="mt-1 text-xs text-[var(--text-muted)]">{desc}</p>
            </div>
            {renderArtifactTable(items)}
          </SurfaceCard>
        );
      })}

      {/* NIS2 / ANSSI Post-Quantum Compliance Matrix */}
      <SurfaceCard
        elevation={1}
        data-testid="nis2-compliance-matrix"
        className="flex flex-col gap-3"
      >
        <div>
          <div className="flex items-center gap-2">
            <ShieldCheck className="h-4 w-4 text-[#047857] dark:text-[#34d399]" />
            <h2 className="text-sm font-semibold">{t("nis2Title")}</h2>
          </div>
          <p className="mt-1 text-xs text-[var(--text-muted)]">{t("nis2Desc")}</p>
        </div>

        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-left text-xs">
            <thead>
              <tr className="border-b border-[var(--border-strong)] text-[11px] uppercase text-[var(--text-muted)]">
                <th className="py-2 pr-3 font-semibold">{t("colRequirement")}</th>
                <th className="py-2 pr-3 font-semibold">{t("colResponse")}</th>
                <th className="py-2 font-semibold">{t("colProof")}</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              {RELEASE_MANIFEST.nis2ComplianceMatrix.map((row) => (
                <tr key={row.id} data-testid={`nis2-row-${row.id}`}>
                  <td className="py-2.5 pr-3 align-top font-semibold text-[var(--text-primary)]">
                    {locale === "fr" ? row.requirementFr : row.requirementEn}
                  </td>
                  <td className="py-2.5 pr-3 align-top text-[var(--text-secondary)]">
                    {locale === "fr" ? row.responseFr : row.responseEn}
                  </td>
                  <td className="py-2.5 align-top text-[var(--text-primary)]">
                    {locale === "fr" ? row.proofFr : row.proofEn}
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
