import { useState } from "react";
import { Check, Copy, HardDrive, KeyRound, Package, ShieldCheck, Terminal } from "lucide-react";
import { Badge, SurfaceCard, useI18n } from "@zetik/ui";
import { DOWNLOADS_DICTIONARY } from "../downloads/i18n.js";
import {
  COMMUNITY_PACKAGE_REPOS,
  COMMUNITY_PACKAGE_REPO_BASE_URL,
  COMMUNITY_PACKAGE_REPO_GPG_KEY_URL,
} from "../downloads/package-repo.js";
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

interface CopyButtonProps {
  testId: string;
  copied: boolean;
  label: string;
  copiedLabel: string;
  onCopy: () => void;
  size?: "sm" | "md";
  surface?: "0" | "1";
}

function CopyButton({
  testId,
  copied,
  label,
  copiedLabel,
  onCopy,
  size = "sm",
  surface = "0",
}: CopyButtonProps) {
  const sizeClass =
    size === "md"
      ? "rounded-[var(--radius-inner)] px-3 py-1.5 text-xs font-semibold"
      : "w-fit rounded-[var(--radius-control)] px-2.5 py-1 text-[11px] font-medium";
  const surfaceClass = surface === "1" ? "bg-[var(--surface-1)]" : "bg-[var(--surface-0)]";
  const iconClass = size === "md" ? "h-3.5 w-3.5" : "h-3 w-3";

  return (
    <button
      type="button"
      data-testid={testId}
      onClick={onCopy}
      className={`inline-flex cursor-pointer items-center gap-1.5 border border-[var(--border-strong)] text-[var(--text-primary)] transition-colors hover:border-[var(--color-thermal-orange)] ${sizeClass} ${surfaceClass}`}
    >
      {copied ? (
        <>
          <Check className={`${iconClass} text-[#047857] dark:text-[#34d399]`} />
          {copiedLabel}
        </>
      ) : (
        <>
          <Copy className={iconClass} />
          {label}
        </>
      )}
    </button>
  );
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
              <tr key={`${artifact.id}-${artifact.fileName}`} data-testid={`artifact-row-${artifact.id}`}>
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
                    <CopyButton
                      testId={`copy-sha512-${artifact.id}`}
                      copied={isCopied}
                      label={t("copySha512")}
                      copiedLabel={t("copied")}
                      onCopy={() => void handleCopy(artifact.id, artifact.sha512)}
                    />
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
            <CopyButton
              testId="copy-cold-root-fingerprint"
              copied={copiedId === "cold-root"}
              label={t("copyFingerprint")}
              copiedLabel={t("copied")}
              onCopy={() =>
                void handleCopy("cold-root", RELEASE_MANIFEST.coldRoot.sha512Fingerprint)
              }
              size="md"
            />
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

      {/* Native Linux Packages (Signed Community apt & dnf Repository) */}
      <SurfaceCard
        elevation={1}
        data-testid="downloads-section-pkg-repo"
        className="flex flex-col gap-4"
      >
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div>
            <div className="flex items-center gap-2">
              <Terminal className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              <h2 className="text-sm font-semibold">{t("catPkgRepoTitle")}</h2>
            </div>
            <p className="mt-1 text-xs text-[var(--text-muted)]">{t("catPkgRepoDesc")}</p>
          </div>
          <Badge variant="optical">AGPL-3.0-only · GPG</Badge>
        </div>

        <div className="grid gap-3 text-xs sm:grid-cols-2">
          <div>
            <span className="block text-[11px] uppercase text-[var(--text-muted)]">
              {t("pkgRepoUrlLabel")}
            </span>
            <code className="font-mono font-semibold text-[var(--text-primary)]">
              {COMMUNITY_PACKAGE_REPO_BASE_URL}
            </code>
          </div>
          <div>
            <span className="block text-[11px] uppercase text-[var(--text-muted)]">
              {t("pkgRepoGpgKeyLabel")}
            </span>
            <code className="font-mono font-semibold text-[var(--text-primary)]">
              {COMMUNITY_PACKAGE_REPO_GPG_KEY_URL}
            </code>
          </div>
        </div>

        <div className="grid gap-4 lg:grid-cols-2">
          {COMMUNITY_PACKAGE_REPOS.map((repo) => {
            const copyKey = `pkg-repo-${repo.id}`;
            const isCopied = copiedId === copyKey;
            const title = locale === "fr" ? repo.titleFr : repo.titleEn;
            const distros = locale === "fr" ? repo.distrosFr : repo.distrosEn;
            const copyLabel = repo.id === "apt" ? t("pkgRepoCopyApt") : t("pkgRepoCopyDnf");

            return (
              <div
                key={repo.id}
                data-testid={`pkg-repo-${repo.id}`}
                className="flex flex-col gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <h3 className="text-xs font-semibold text-[var(--text-primary)]">{title}</h3>
                    <p className="text-[11px] text-[var(--text-muted)]">{distros}</p>
                  </div>
                  <Badge variant="neutral">{repo.badge}</Badge>
                </div>

                <pre
                  data-testid={`pkg-repo-${repo.id}-commands`}
                  className="overflow-x-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2.5 font-mono text-[11px] leading-relaxed text-[var(--text-secondary)]"
                >
                  <code>{repo.commands}</code>
                </pre>

                <CopyButton
                  testId={`copy-pkg-repo-${repo.id}`}
                  copied={isCopied}
                  label={copyLabel}
                  copiedLabel={t("copied")}
                  onCopy={() => void handleCopy(copyKey, repo.commands)}
                  surface="1"
                />
              </div>
            );
          })}
        </div>

        <p className="text-[11px] text-[var(--text-muted)]">{t("pkgRepoStaticHint")}</p>
      </SurfaceCard>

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
