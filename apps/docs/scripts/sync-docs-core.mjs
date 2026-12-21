import fs from "node:fs";
import path from "node:path";

const COMMUNITY_REPO_BLOB_BASE =
  "https://github.com/zetik-hq/zetik/blob/main";

const ROOT_DOC_FILES = new Set([
  "CHANGELOG.md",
  "CLA.md",
  "CODE_OF_CONDUCT.md",
  "CONTRIBUTING.md",
  "GLOSSARY.md",
  "LICENSE",
  "README.md",
  "SECURITY.md",
]);

const SYNCED_SECTIONS = ["migrate"];
const REMOVED_SYNCED_SECTIONS = ["ops", "adr"];

/**
 * Quote a YAML scalar safely using JSON double-quoted syntax.
 */
function yamlString(value) {
  return JSON.stringify(String(value));
}

/**
 * Parse simple leading YAML frontmatter (`--- ... ---`) if present.
 */
function splitFrontmatter(raw) {
  const normalized = raw.replace(/\r\n/g, "\n");
  if (!normalized.startsWith("---\n")) {
    return { meta: {}, body: normalized };
  }
  const endIdx = normalized.indexOf("\n---\n", 4);
  if (endIdx === -1) {
    return { meta: {}, body: normalized };
  }
  const fmBlock = normalized.slice(4, endIdx);
  const body = normalized.slice(endIdx + 5).replace(/^\n+/, "");
  const meta = {};
  for (const line of fmBlock.split("\n")) {
    const match = /^([A-Za-z0-9_-]+):\s*(.*)$/.exec(line.trim());
    if (match) {
      const key = match[1];
      const val = match[2].replace(/^["']|["']$/g, "").trim();
      meta[key] = val;
    }
  }
  return { meta, body };
}

/**
 * Extract the first `# Heading` from Markdown body and return `{ title, bodyWithoutH1 }`.
 */
function extractTitleAndStripH1(body, fallbackSlug) {
  const lines = body.split("\n");
  for (let i = 0; i < lines.length; i += 1) {
    const match = /^#\s+(.+?)\s*$/.exec(lines[i]);
    if (match) {
      const title = match[1].trim();
      const remaining = [...lines.slice(0, i), ...lines.slice(i + 1)]
        .join("\n")
        .replace(/^\n+/, "");
      return { title, bodyWithoutH1: remaining };
    }
  }
  const title = fallbackSlug
    .split("-")
    .map((part) => (part ? part[0].toUpperCase() + part.slice(1) : ""))
    .join(" ");
  return { title, bodyWithoutH1: body };
}

/**
 * Derive a concise plain-text description from the first prose paragraph.
 */
function deriveDescription(body, fallbackTitle) {
  const lines = body.split("\n");
  const paragraphLines = [];
  let inFence = false;
  for (const rawLine of lines) {
    const trimmed = rawLine.trim();
    if (trimmed.startsWith("```") || trimmed.startsWith("~~~")) {
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;
    if (!trimmed) {
      if (paragraphLines.length > 0) break;
      continue;
    }
    if (
      trimmed.startsWith("#") ||
      trimmed.startsWith("|") ||
      trimmed.startsWith("- ") ||
      trimmed.startsWith("* ") ||
      trimmed.startsWith(">")
    ) {
      if (paragraphLines.length > 0) break;
      continue;
    }
    paragraphLines.push(trimmed);
  }
  const plain = paragraphLines
    .join(" ")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/\*([^*]+)\*/g, "$1")
    .replace(/\s+/g, " ")
    .trim();

  if (!plain) return fallbackTitle;
  if (plain.length <= 160) return plain;
  return `${plain.slice(0, 157).trimEnd()}...`;
}

/**
 * Rewrite relative `.md` links in a single non-fenced markdown line.
 */
function rewriteLineLinks(line, section) {
  return line.replace(
    /(?<!!)\[([^\]]+)\]\(([^)\s]+)\)/g,
    (fullMatch, label, rawTarget) => {
      if (
        rawTarget.startsWith("http://") ||
        rawTarget.startsWith("https://") ||
        rawTarget.startsWith("mailto:") ||
        rawTarget.startsWith("#") ||
        rawTarget.startsWith("/")
      ) {
        return fullMatch;
      }

      const hashIdx = rawTarget.indexOf("#");
      const targetPath =
        hashIdx === -1 ? rawTarget : rawTarget.slice(0, hashIdx);
      const anchor = hashIdx === -1 ? "" : rawTarget.slice(hashIdx);

      // Resolve relative to virtual `docs/<section>/`
      const resolved = path.posix.normalize(
        path.posix.join("docs", section, targetPath),
      );

      // Links targeting synced migration docs (`docs/migrate/*.md`)
      const migrateMatch = /^docs\/migrate\/([^/]+)\.md$/.exec(resolved);
      if (migrateMatch) {
        const targetSlug = migrateMatch[1];
        return `[${label}](/migrate/${targetSlug}/${anchor})`;
      }

      // Links targeting unsynced repository docs (`docs/ops/*.md`, `docs/adr/*.md`)
      const mirrorDocMatch = /^docs\/(ops|adr)\/([^/]+)\.md$/.exec(resolved);
      if (mirrorDocMatch) {
        const targetSection = mirrorDocMatch[1];
        const targetFile = mirrorDocMatch[2];
        return `[${label}](${COMMUNITY_REPO_BLOB_BASE}/docs/${targetSection}/${targetFile}.md${anchor})`;
      }

      // Links targeting root repository files (e.g. `../SECURITY.md`, `../../LICENSE`)
      const baseName = path.posix.basename(resolved);
      if (ROOT_DOC_FILES.has(baseName)) {
        return `[${label}](${COMMUNITY_REPO_BLOB_BASE}/${baseName}${anchor})`;
      }

      return fullMatch;
    },
  );
}

/**
 * Rewrite relative `.md` links outside fenced code blocks for Starlight routing.
 */
export function rewriteMarkdownLinks(markdown, section) {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  let fenceMarker = null;
  const rewritten = lines.map((line) => {
    const trimmed = line.trimStart();
    if (!fenceMarker) {
      const openMatch = /^(`{3,}|~{3,})/.exec(trimmed);
      if (openMatch) {
        fenceMarker = openMatch[1][0];
        return line;
      }
      return rewriteLineLinks(line, section);
    }
    if (trimmed.startsWith(fenceMarker.repeat(3))) {
      fenceMarker = null;
    }
    return line;
  });
  return rewritten.join("\n");
}

function writeFileIfChanged(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  if (fs.existsSync(filePath)) {
    const existing = fs.readFileSync(filePath, "utf-8");
    if (existing === content) return;
  }
  fs.writeFileSync(filePath, content, "utf-8");
}

function cleanStaleFiles(dirPath, keepNames) {
  if (!fs.existsSync(dirPath)) return;
  for (const entry of fs.readdirSync(dirPath)) {
    if (!keepNames.has(entry)) {
      fs.rmSync(path.join(dirPath, entry), { recursive: true, force: true });
    }
  }
}

function syncStandardSection(repoRoot, contentDocsDir, section) {
  const srcDir = path.join(repoRoot, "docs", section);
  const dstDir = path.join(contentDocsDir, section);
  fs.mkdirSync(dstDir, { recursive: true });

  const slugs = [];
  const keepNames = new Set();

  if (fs.existsSync(srcDir)) {
    const files = fs
      .readdirSync(srcDir)
      .filter((f) => f.endsWith(".md"))
      .sort();

    for (const fname of files) {
      const slug = fname.slice(0, -3);
      slugs.push(slug);
      keepNames.add(fname);

      const raw = fs.readFileSync(path.join(srcDir, fname), "utf-8");
      const { body } = splitFrontmatter(raw);
      const { title, bodyWithoutH1 } = extractTitleAndStripH1(body, slug);
      const rewrittenBody = rewriteMarkdownLinks(bodyWithoutH1, section);
      const description = deriveDescription(rewrittenBody, title);

      const out = [
        "---",
        `title: ${yamlString(title)}`,
        `description: ${yamlString(description)}`,
        "---",
        "",
        `<!-- Synced from docs/${section}/${fname}. Edit the source file under docs/. -->`,
        "",
        rewrittenBody.trimEnd(),
        "",
      ].join("\n");

      writeFileIfChanged(path.join(dstDir, fname), out);
    }
  }

  cleanStaleFiles(dstDir, keepNames);
  return slugs;
}

/**
 * Synchronize authoritative English migration docs from `<repoRoot>/docs/migrate`
 * into Starlight's `<contentDocsDir>/migrate` directory, and remove any stale
 * previously synced `ops/` or `adr/` directories.
 */
export function syncDocs({ repoRoot, contentDocsDir }) {
  for (const removed of REMOVED_SYNCED_SECTIONS) {
    fs.rmSync(path.join(contentDocsDir, removed), {
      recursive: true,
      force: true,
    });
  }
  for (const section of SYNCED_SECTIONS) {
    fs.mkdirSync(path.join(contentDocsDir, section), { recursive: true });
  }
  const migrate = syncStandardSection(repoRoot, contentDocsDir, "migrate");
  return { migrate };
}
