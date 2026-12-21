export interface VerifyDistOptions {
  distDir: string;
  repoRoot: string;
}

export interface VerifyDistResult {
  htmlFileCount: number;
  checkedInternalLinks: number;
  checkedTemplateLinks: number;
  checkedArchiveLinks: number;
  checkedPortalUrls: number;
  errors: string[];
}

export function verifyDist(options: VerifyDistOptions): VerifyDistResult;
