export const PORTAL_URLS_FIXTURE_REL: string;

export interface VerifyPortalUrlsOptions {
  distDir: string;
  repoRoot: string;
}

export interface VerifyPortalUrlsResult {
  checkedUrls: number;
  directCount: number;
  redirectCount: number;
  errors: string[];
}

export function collectBuiltPortalUrls(distDir: string): string[];
export function loadPortalUrlsFixture(repoRoot?: string): string[];
export function verifyPortalUrls(options: VerifyPortalUrlsOptions): VerifyPortalUrlsResult;
