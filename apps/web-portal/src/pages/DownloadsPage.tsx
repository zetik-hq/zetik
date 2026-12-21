import { useState } from "react";
import {
  BookOpen,
  Download,
  HardDrive,
  KeyRound,
  Package,
  ShieldCheck,
  Terminal,
} from "lucide-react";
import { Badge, SurfaceCard, useI18n } from "@zetik/ui";
import { CopyButton, copyTextToClipboard } from "../components/CopyButton.js";
import { RouteHero } from "../components/RouteHero.js";
import { DOWNLOADS_DICTIONARY } from "../downloads/i18n.js";
import {
  COMMUNITY_PACKAGE_REPOS,
  COMMUNITY_PACKAGE_REPO_BASE_URL,
  COMMUNITY_PACKAGE_REPO_GPG_KEY_URL,
  type PackageManagerId,
} from "../downloads/package-repo.js";
import {
  RELEASE_MANIFEST,
  type ReleaseArtifact,
  type ReleaseManifest,
} from "../downloads/release-manifest.js";
import type { PortalPageProps } from "./types.js";

type EdgeArchFilter = "all" | "x86_64" | "ARM64";
type PkgRepoFilter = "all" | PackageManagerId;

export interface DownloadsPageProps extends Partial<PortalPageProps> {
  /** Optional manifest override for testing upcoming sealed releases (defaults to bundled manifest). */
  manifest?: ReleaseManifest;
}
/**
 * Air-Gap Download Center (`/downloads`, `/fr/downloads`).
 * Populated strictly from the statically bundled versioned JSON release manifest
 * (zero runtime external network calls). Renders the offline documentation archive
 * section automatically whenever the manifest includes `documentation` entries.
 */
export function DownloadsPage({ manifest = RELEASE_MANIFEST }: DownloadsPageProps = {}) {
  const { locale, t } = useI18n(DOWNLOADS_DICTIONARY);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [edgeArchFilter, setEdgeArchFilter] = useState<EdgeArchFilter>("all");
  const [pkgRepoFilter, setPkgRepoFilter] = useState<PkgRepoFilter>("all");

  const handleCopy = async (id: string, value: string) => {
    await copyTextToClipboard(value);
    setCopiedId(id);
  };

  const appliances = manifest.artifacts.filter((a) => a.category === "appliance");
  const allEdgeBinaries = manifest.artifacts.filter((a) => a.category === "edge_binary");
  const visibleEdgeBinaries =
    edgeArchFilter === "all"
      ? allEdgeBinaries
      : allEdgeBinaries.filter((a) => a.arch === edgeArchFilter);
  const erpAddons = manifest.artifacts.filter((a) => a.category === "erp_addon");
  const docsArtifacts = manifest.artifacts.filter((a) => a.category === "documentation");
  const nis2SectionNumber = docsArtifacts.length > 0 ? "6" : "5";
  const visibleRepos =
    pkgRepoFilter === "all"
      ? COMMUNITY_PACKAGE_REPOS
      : COMMUNITY_PACKAGE_REPOS.filter((repo) => repo.id === pkgRepoFilter);

  const renderArtifactChecksum = (artifact: ReleaseArtifact, copyKey: string) => {
    const isCopied = copiedId === copyKey;
    return (
      <div className="flex flex-col gap-1.5">
        <code
          data-testid={`artifact-sha512-${artifact.id}`}
          className="break-all rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2 py-1 font-mono text-[10px] leading-relaxed text-[var(--text-secondary)]"
        >
          {artifact.sha512}
        </code>
        <CopyButton
          testId={`copy-sha512-${artifact.id}`}
          copied={isCopied}
          label={t("copySha512")}
          copiedLabel={t("copied")}
          onCopy={() => void handleCopy(copyKey, artifact.sha512)}
          surface="1"
        />
      </div>
    );
  };

  return (
    <div data-testid="downloads-page" className="flex flex-col gap-5">
      <RouteHero
        id="release-manifest"
        testId="downloads-hero"
        eyebrow={t("eyebrow")}
        title={t("title")}
        subtitle={t("subtitle")}
        meta={
          <span
            data-testid="downloads-release-meta"
            className="font-mono text-xs text-[var(--text-muted)]"
          >
            {t("releaseMeta", {
              version: manifest.releaseVersion,
              manifestVersion: manifest.manifestVersion,
              date: manifest.releaseDate,
            })}
          </span>
        }
      >
        <Badge variant="neutral">v{manifest.releaseVersion}</Badge>
        <Badge variant="neutral">{t("chipDisk")}</Badge>
        <Badge variant="neutral">{t("chipRam")}</Badge>
        <Badge variant="optical">{manifest.coldRoot.suite}</Badge>
      </RouteHero>

      {/* 1. Zetik OS Appliance Cards (signed images from the release manifest) */}
      <SurfaceCard
        elevation={1}
        id="appliances"
        data-testid="downloads-section-appliance"
        className="flex min-w-0 flex-col gap-4"
      >
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div>
            <div className="flex items-center gap-2">
              <HardDrive
                aria-hidden="true"
                className="h-4 w-4 text-[var(--color-thermal-orange-text)]"
                strokeWidth={1.75}
              />
              <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                {t("catApplianceTitle")}
              </h2>
            </div>
            <p className="mt-1 text-xs text-[var(--text-secondary)]">{t("catApplianceDesc")}</p>
          </div>
          <Badge variant="optical">A/B · SquashFS</Badge>
        </div>

        <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-4">
          {appliances.map((artifact, index) => {
            const label = locale === "fr" ? artifact.nameFr : artifact.name;
            const summary = locale === "fr" ? artifact.targetSummaryFr : artifact.targetSummary;
            const isPrimary = index === 0;
            return (
              <article
                key={`${artifact.id}-${artifact.fileName}`}
                data-testid={`artifact-row-${artifact.id}`}
                className={`flex flex-col gap-3 rounded-[var(--radius-inner)] border bg-[var(--surface-0)] p-3.5 ${
                  isPrimary
                    ? "border-[var(--color-thermal-orange)]/70 border-t-2 border-t-[var(--color-thermal-orange)]"
                    : "border-[var(--border-subtle)]"
                }`}
              >
                <div className="flex flex-wrap items-center justify-between gap-1.5">
                  <div className="flex flex-wrap gap-1.5">
                    <Badge variant="neutral">{artifact.format.toUpperCase()}</Badge>
                    <Badge variant="optical">{artifact.arch}</Badge>
                  </div>
                  <span className="font-mono text-[11px] font-semibold text-[var(--text-muted)]">
                    {artifact.sizeLabel}
                  </span>
                </div>

                <div className="flex flex-col gap-1">
                  <h3 className="text-xs font-semibold leading-snug text-[var(--text-primary)]">
                    {label}
                  </h3>
                  <p className="text-[11px] leading-relaxed text-[var(--text-muted)]">{summary}</p>
                  <span className="font-mono text-[10px] text-[var(--text-secondary)]">
                    {artifact.license}
                  </span>
                </div>

                <div className="mt-auto flex flex-col gap-2.5 pt-1">
                  <a
                    href={artifact.downloadPath}
                    download={artifact.fileName}
                    data-testid={`artifact-link-${artifact.id}`}
                    className={`zetik-transition-fast zetik-press inline-flex min-h-[44px] w-full items-center justify-center gap-1.5 rounded-[var(--radius-inner)] px-3 text-xs font-semibold sm:min-h-[36px] ${
                      isPrimary
                        ? "bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)] hover:bg-[var(--color-thermal-orange-hover)]"
                        : "border border-[var(--border-strong)] bg-[var(--surface-1)] text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)]"
                    }`}
                  >
                    <Download aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                    <span>{t("downloadAction", { format: artifact.format })}</span>
                  </a>

                  {renderArtifactChecksum(artifact, artifact.id)}
                </div>
              </article>
            );
          })}
        </div>
      </SurfaceCard>

      {/* 2 & 3. Static Linux Binaries (with Arch Filter Tabs) + ERP Addons */}
      <div className="grid gap-4 lg:grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)]">
        {/* Static Linux musl Binaries */}
        <SurfaceCard
          elevation={1}
          data-testid="downloads-section-edge"
          className="flex min-w-0 flex-col gap-3"
        >
          <div className="flex flex-wrap items-start justify-between gap-2">
            <div>
              <div className="flex items-center gap-2">
                <Terminal
                  aria-hidden="true"
                  className="h-4 w-4 text-[var(--color-thermal-orange-text)]"
                  strokeWidth={1.75}
                />
                <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                  {t("catEdgeTitle")}
                </h2>
              </div>
              <p className="mt-1 text-xs text-[var(--text-secondary)]">{t("catEdgeDesc")}</p>
            </div>

            <div
              role="tablist"
              aria-label={t("edgeFilterLabel")}
              className="inline-flex rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-0.5"
            >
              {(["all", "x86_64", "ARM64"] as const).map((arch) => {
                const active = edgeArchFilter === arch;
                return (
                  <button
                    key={arch}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    data-testid={`downloads-edge-tab-${arch}`}
                    onClick={() => setEdgeArchFilter(arch)}
                    className={`zetik-transition-fast min-h-[44px] cursor-pointer rounded-[var(--radius-control)] px-2.5 font-mono text-[11px] font-semibold sm:min-h-[28px] ${
                      active
                        ? "bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)]"
                        : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {arch === "all" ? t("filterAll") : arch}
                  </button>
                );
              })}
            </div>
          </div>

          <div className="flex flex-col gap-2.5">
            {visibleEdgeBinaries.map((artifact) => {
              const label = locale === "fr" ? artifact.nameFr : artifact.name;
              const summary = locale === "fr" ? artifact.targetSummaryFr : artifact.targetSummary;
              return (
                <div
                  key={`${artifact.id}-${artifact.fileName}`}
                  data-testid={`artifact-row-${artifact.id}`}
                  className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <div className="text-xs font-semibold text-[var(--text-primary)]">
                        {label}
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)]">{summary}</div>
                      <a
                        href={artifact.downloadPath}
                        download={artifact.fileName}
                        data-testid={`artifact-link-${artifact.id}`}
                        className="mt-1 inline-flex min-h-[24px] items-center gap-1 font-mono text-[10.5px] font-medium [overflow-wrap:anywhere] text-[var(--color-thermal-orange-text)] hover:underline"
                      >
                        <Download aria-hidden="true" className="h-3 w-3 shrink-0" />
                        {artifact.fileName}
                      </a>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                      <Badge variant="neutral">{artifact.format}</Badge>
                      <Badge variant="optical">{artifact.arch}</Badge>
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {artifact.sizeLabel}
                      </span>
                    </div>
                  </div>
                  {renderArtifactChecksum(artifact, artifact.id)}
                </div>
              );
            })}
          </div>
        </SurfaceCard>

        {/* External ERP Addons */}
        <SurfaceCard
          elevation={1}
          data-testid="downloads-section-erp"
          className="flex min-w-0 flex-col gap-3"
        >
          <div>
            <div className="flex items-center gap-2">
              <Package
                aria-hidden="true"
                className="h-4 w-4 text-[var(--color-thermal-orange-text)]"
                strokeWidth={1.75}
              />
              <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                {t("catErpTitle")}
              </h2>
            </div>
            <p className="mt-1 text-xs text-[var(--text-secondary)]">{t("catErpDesc")}</p>
          </div>

          <div className="flex flex-col gap-2.5">
            {erpAddons.map((artifact) => {
              const label = locale === "fr" ? artifact.nameFr : artifact.name;
              const summary = locale === "fr" ? artifact.targetSummaryFr : artifact.targetSummary;
              const copyKey = `${artifact.id}-${artifact.fileName}`;
              return (
                <div
                  key={copyKey}
                  data-testid={`artifact-row-${artifact.id}`}
                  className="flex flex-col gap-2 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <div className="text-xs font-semibold text-[var(--text-primary)]">
                        {label}
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)]">{summary}</div>
                      <a
                        href={artifact.downloadPath}
                        download={artifact.fileName}
                        data-testid={`artifact-link-${artifact.id}`}
                        className="mt-1 inline-flex min-h-[24px] items-center gap-1 font-mono text-[10.5px] font-medium [overflow-wrap:anywhere] text-[var(--color-thermal-orange-text)] hover:underline"
                      >
                        <Download aria-hidden="true" className="h-3 w-3 shrink-0" />
                        {artifact.fileName}
                      </a>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                      <Badge variant="neutral">{artifact.format}</Badge>
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {artifact.sizeLabel}
                      </span>
                    </div>
                  </div>
                  {renderArtifactChecksum(artifact, copyKey)}
                </div>
              );
            })}
          </div>
        </SurfaceCard>
      </div>

      {/* 4. Native Linux Packages (Signed Community apt & dnf Repository) */}
      <SurfaceCard
        elevation={1}
        data-testid="downloads-section-pkg-repo"
        className="flex min-w-0 flex-col gap-4"
      >
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <Terminal
                aria-hidden="true"
                className="h-4 w-4 text-[var(--color-thermal-orange-text)]"
                strokeWidth={1.75}
              />
              <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                {t("catPkgRepoTitle")}
              </h2>
            </div>
            <p className="mt-1 text-xs text-[var(--text-secondary)]">{t("catPkgRepoDesc")}</p>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Badge variant="optical">AGPL-3.0-only · GPG</Badge>
            <div
              role="tablist"
              aria-label={t("pkgFilterLabel")}
              className="inline-flex rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-0.5"
            >
              {(["all", "apt", "dnf"] as const).map((tab) => {
                const active = pkgRepoFilter === tab;
                return (
                  <button
                    key={tab}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    data-testid={`downloads-pkg-tab-${tab}`}
                    onClick={() => setPkgRepoFilter(tab)}
                    className={`zetik-transition-fast min-h-[44px] cursor-pointer rounded-[var(--radius-control)] px-2.5 font-mono text-[11px] font-semibold sm:min-h-[28px] ${
                      active
                        ? "bg-[var(--color-thermal-orange)] text-[var(--color-thermal-orange-ink)]"
                        : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {tab === "all" ? t("filterAll") : tab}
                  </button>
                );
              })}
            </div>
          </div>
        </div>

        <div className="grid gap-3 text-xs sm:grid-cols-2">
          <div>
            <span className="block text-[11px] uppercase text-[var(--text-muted)]">
              {t("pkgRepoUrlLabel")}
            </span>
            <code className="break-all font-mono font-semibold text-[var(--text-primary)]">
              {COMMUNITY_PACKAGE_REPO_BASE_URL}
            </code>
          </div>
          <div>
            <span className="block text-[11px] uppercase text-[var(--text-muted)]">
              {t("pkgRepoGpgKeyLabel")}
            </span>
            <code className="break-all font-mono font-semibold text-[var(--text-primary)]">
              {COMMUNITY_PACKAGE_REPO_GPG_KEY_URL}
            </code>
          </div>
        </div>

        <div className={pkgRepoFilter === "all" ? "grid gap-4 lg:grid-cols-2" : "grid gap-4"}>
          {visibleRepos.map((repo) => {
            const copyKey = `pkg-repo-${repo.id}`;
            const isCopied = copiedId === copyKey;
            const title = locale === "fr" ? repo.titleFr : repo.titleEn;
            const distros = locale === "fr" ? repo.distrosFr : repo.distrosEn;
            const copyLabel = repo.id === "apt" ? t("pkgRepoCopyApt") : t("pkgRepoCopyDnf");

            return (
              <div
                key={repo.id}
                data-testid={`pkg-repo-${repo.id}`}
                className="flex min-w-0 flex-col gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3.5"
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

      {/* 5. Offline Documentation Archive (rendered when present in the sealed manifest) */}
      {docsArtifacts.length > 0 && (
        <SurfaceCard
          elevation={1}
          id="documentation"
          data-testid="downloads-section-documentation"
          className="flex min-w-0 flex-col gap-3"
        >
          <div className="flex flex-wrap items-start justify-between gap-2">
            <div>
              <div className="flex items-center gap-2">
                <BookOpen
                  aria-hidden="true"
                  className="h-4 w-4 text-[var(--color-thermal-orange-text)]"
                  strokeWidth={1.75}
                />
                <h2 className="text-sm font-semibold text-[var(--text-primary)]">
                  {t("catDocsTitle")}
                </h2>
              </div>
              <p className="mt-1 text-xs text-[var(--text-secondary)]">{t("catDocsDesc")}</p>
            </div>
            <Badge variant="optical">EN / FR · Pagefind</Badge>
          </div>

          <div className="flex flex-col gap-2.5">
            {docsArtifacts.map((artifact) => {
              const label = locale === "fr" ? artifact.nameFr : artifact.name;
              const summary = locale === "fr" ? artifact.targetSummaryFr : artifact.targetSummary;
              const copyKey = `${artifact.id}-${artifact.fileName}`;
              return (
                <article
                  key={copyKey}
                  data-testid={`artifact-row-${artifact.id}`}
                  className="flex flex-col gap-2.5 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3.5"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <h3 className="text-xs font-semibold text-[var(--text-primary)]">{label}</h3>
                      <p className="text-[11px] text-[var(--text-muted)]">{summary}</p>
                      <span className="font-mono text-[10px] text-[var(--text-secondary)]">
                        {artifact.license}
                      </span>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                      <Badge variant="neutral">{artifact.format}</Badge>
                      <Badge variant="optical">{artifact.arch}</Badge>
                      <span className="font-mono text-[11px] text-[var(--text-muted)]">
                        {artifact.sizeLabel}
                      </span>
                    </div>
                  </div>
                  <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
                    <a
                      href={artifact.downloadPath}
                      download={artifact.fileName}
                      data-testid={`artifact-link-${artifact.id}`}
                      className="zetik-transition-fast zetik-press inline-flex min-h-[44px] w-fit items-center justify-center gap-1.5 rounded-[var(--radius-inner)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-3 text-xs font-semibold text-[var(--text-primary)] hover:border-[var(--color-thermal-orange)] sm:min-h-[34px]"
                    >
                      <Download aria-hidden="true" className="h-3.5 w-3.5" strokeWidth={1.75} />
                      <span>{artifact.fileName}</span>
                    </a>
                  </div>
                  {renderArtifactChecksum(artifact, copyKey)}
                </article>
              );
            })}
          </div>
        </SurfaceCard>
      )}

      {/* Public Zetik Cold Root Fingerprint Card */}
      <SurfaceCard
        elevation={1}
        id="cold-root"
        data-testid="cold-root-card"
        className="flex flex-col gap-3"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <KeyRound
              aria-hidden="true"
              className="h-4 w-4 text-[var(--color-thermal-orange-text)]"
              strokeWidth={1.75}
            />
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              {t("coldRootTitle")}
            </h2>
          </div>
          <Badge variant="optical">{manifest.coldRoot.suite}</Badge>
        </div>

        <div className="grid gap-3 text-xs sm:grid-cols-2">
          <div>
            <span className="block text-[11px] uppercase text-[var(--text-muted)]">
              {t("coldRootKeyIdLabel")}
            </span>
            <span className="font-mono font-semibold text-[var(--text-primary)]">
              {manifest.coldRoot.keyId}
            </span>
          </div>
          <div>
            <span className="block text-[11px] uppercase text-[var(--text-muted)]">
              {t("coldRootSuiteLabel")}
            </span>
            <span className="font-mono font-semibold text-[var(--text-primary)]">
              {manifest.coldRoot.standard}
            </span>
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
            {manifest.coldRoot.sha512Fingerprint}
          </code>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <CopyButton
              testId="copy-cold-root-fingerprint"
              copied={copiedId === "cold-root"}
              label={t("copyFingerprint")}
              copiedLabel={t("copied")}
              onCopy={() =>
                void handleCopy("cold-root", manifest.coldRoot.sha512Fingerprint)
              }
              size="md"
            />
            <span className="text-[11px] text-[var(--text-muted)]">{t("verifyHint")}</span>
          </div>
          <pre className="overflow-x-auto rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5 font-mono text-[11px] text-[var(--text-secondary)]">
            {`sha512sum -c SHA512SUMS\nzetik-image verify-release --trust-root ${manifest.coldRoot.keyId}.pub --release-dir .`}
          </pre>
        </div>
      </SurfaceCard>

      {/* NIS2 / ANSSI Post-Quantum Compliance Matrix (plain matte surface, zero drafting grid) */}
      <SurfaceCard
        elevation={1}
        id="nis2"
        data-testid="nis2-compliance-matrix"
        className="flex flex-col gap-3"
      >
        <div>
          <div className="flex items-center gap-2">
            <ShieldCheck
              aria-hidden="true"
              className="h-4 w-4 text-[var(--color-optical-text)]"
              strokeWidth={1.75}
            />
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              {t("nis2Title", { num: nis2SectionNumber })}
            </h2>
          </div>
          <p className="mt-1 text-xs text-[var(--text-secondary)]">{t("nis2Desc")}</p>
        </div>

        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-left text-xs">
            <thead>
              <tr className="border-b border-[var(--border-strong)] text-[11px] uppercase text-[var(--text-muted)]">
                <th className="py-2.5 pr-3 font-semibold">{t("colRequirement")}</th>
                <th className="py-2.5 pr-3 font-semibold">{t("colResponse")}</th>
                <th className="py-2.5 font-semibold">{t("colProof")}</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              {manifest.nis2ComplianceMatrix.map((row) => (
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
