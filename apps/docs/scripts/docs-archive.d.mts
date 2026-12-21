export const PORTAL_RELEASES_ORIGIN: string;
export const DOCS_ARCHIVE_PREFIX: string;
export const DOCS_ARCHIVE_EXT: string;
export const DOCS_SEMVER_RE: RegExp;

export function isValidDocsSemver(value: unknown): value is string;
export function readDocsPackageVersion(docsRoot?: string): string;
export function buildDocsArchiveFilename(version: string): string;
export function buildDocsArchiveUrl(version: string): string;
export function isValidDocsArchiveUrl(
  rawUrl: unknown,
  expectedVersion?: string,
): boolean;
