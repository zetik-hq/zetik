export interface SyncDocsOptions {
  repoRoot: string;
  contentDocsDir: string;
}

export interface SyncDocsSummary {
  migrate: string[];
}

export function rewriteMarkdownLinks(
  markdown: string,
  section: "migrate",
): string;

export function syncDocs(options: SyncDocsOptions): SyncDocsSummary;
