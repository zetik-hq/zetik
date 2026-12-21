import {
  BANNED_JARGON,
  HOWTO_HEADINGS,
  MAX_SCREENSHOT_BYTES,
  MAX_SENTENCE_WORDS,
} from "./rules.mjs";

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function resolveLocale(options) {
  if (options.locale === "fr" || options.locale === "en") {
    return options.locale;
  }
  if (typeof options.filePath === "string") {
    const normalized = options.filePath.replace(/\\/g, "/");
    if (normalized.startsWith("fr/") || normalized.includes("/fr/")) {
      return "fr";
    }
  }
  return "en";
}

function lookupImageSize(imageSizes, src) {
  if (imageSizes instanceof Map) {
    return imageSizes.get(src);
  }
  if (Object.prototype.hasOwnProperty.call(imageSizes, src)) {
    return imageSizes[src];
  }
  return undefined;
}

/**
 * Splits off YAML frontmatter while keeping line numbering faithful to the file.
 */
function stripFrontmatter(source) {
  const lines = source.split(/\r?\n/);
  if (lines[0]?.trim() !== "---") {
    return { lines, bodyStartIndex: 0 };
  }
  for (let i = 1; i < lines.length; i += 1) {
    if (lines[i].trim() === "---") {
      return { lines, bodyStartIndex: i + 1 };
    }
  }
  return { lines, bodyStartIndex: 0 };
}

/**
 * Replaces fenced code blocks (` ``` ` / `~~~`) with empty lines so line numbers
 * remain exact while code content is excluded from prose, heading, and image checks.
 */
function maskFencedCodeBlocks(lines, startIndex) {
  const masked = lines.slice();
  for (let i = 0; i < startIndex; i += 1) {
    masked[i] = "";
  }
  let activeFence = null;
  for (let i = startIndex; i < masked.length; i += 1) {
    const line = masked[i];
    const fenceMatch = /^\s*(`{3,}|~{3,})/.exec(line);
    if (activeFence === null) {
      if (fenceMatch) {
        activeFence = fenceMatch[1][0];
        masked[i] = "";
      }
    } else {
      masked[i] = "";
      if (fenceMatch && fenceMatch[1][0] === activeFence && /^\s*(`{3,}|~{3,})\s*$/.test(line)) {
        activeFence = null;
      }
    }
  }
  return masked;
}

/**
 * Strips inline code spans (supporting arbitrary backtick run lengths),
 * replacing them with `placeholder`.
 */
function stripInlineCodeSpans(text, placeholder = " ") {
  let out = "";
  let i = 0;
  while (i < text.length) {
    if (text[i] !== "`") {
      out += text[i];
      i += 1;
      continue;
    }
    let tickCount = 0;
    while (i + tickCount < text.length && text[i + tickCount] === "`") {
      tickCount += 1;
    }
    const closer = "`".repeat(tickCount);
    const closeIdx = text.indexOf(closer, i + tickCount);
    if (closeIdx === -1) {
      out += text.slice(i, i + tickCount);
      i += tickCount;
      continue;
    }
    out += placeholder;
    i = closeIdx + tickCount;
  }
  return out;
}

function stripMarkdownImageSyntax(text) {
  return text.replace(/!\[[^\]]*\]\([^)]*\)/g, " ");
}

function stripMarkdownLinkTargets(text) {
  return text.replace(/\[([^\]]+)\]\([^)]*\)/g, "$1");
}

function stripJsxAndHtmlTags(text) {
  return text.replace(/<\/?[A-Za-z][A-Za-z0-9:.-]*(?:\s+[^>]*)?\/?>/g, " ");
}

function isModuleDirective(line) {
  return /^\s*(import|export)\s+/.test(line);
}

function isHtmlOnlyLine(line) {
  const stripped = stripJsxAndHtmlTags(line).trim();
  return line.trim().length > 0 && stripped.length === 0;
}

function isTableSeparatorLine(line) {
  return /^\s*\|?(?:\s*:?-+:?\s*\|)+\s*:?-+:?\s*\|?\s*$/.test(line);
}

function extractHtmlImages(line, lineNumber) {
  const results = [];
  const imgRe = /<img\b([^>]*)>/gi;
  let match;
  while ((match = imgRe.exec(line)) !== null) {
    const attrs = match[1];
    const srcMatch = /\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)')/i.exec(attrs);
    const altMatch = /\balt\s*=\s*(?:"([^"]*)"|'([^']*)')/i.exec(attrs);
    results.push({
      alt: altMatch ? (altMatch[1] ?? altMatch[2] ?? "") : "",
      src: srcMatch ? (srcMatch[1] ?? srcMatch[2] ?? "") : "",
      line: lineNumber,
    });
  }
  return results;
}

/**
 * Extracts Markdown (`![alt](src)`) and HTML (`<img ...>`) images outside fenced
 * code blocks and inline code spans.
 */
export function extractMarkdownImages(source) {
  const { lines, bodyStartIndex } = stripFrontmatter(source);
  const masked = maskFencedCodeBlocks(lines, bodyStartIndex);
  const images = [];
  const mdImgRe = /!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g;

  for (let i = 0; i < masked.length; i += 1) {
    const cleanLine = stripInlineCodeSpans(masked[i], " ");
    let match;
    mdImgRe.lastIndex = 0;
    while ((match = mdImgRe.exec(cleanLine)) !== null) {
      images.push({
        alt: match[1] ?? "",
        src: match[2] ?? "",
        line: i + 1,
      });
    }
    images.push(...extractHtmlImages(cleanLine, i + 1));
  }

  return images;
}

function extractH2Headings(maskedLines) {
  const headings = [];
  for (let i = 0; i < maskedLines.length; i += 1) {
    const match = /^##\s+(.+?)\s*$/.exec(maskedLines[i]);
    if (match) {
      headings.push({ text: match[1].trim(), line: i + 1 });
    }
  }
  return headings;
}

function checkHeadings(headings, locale, violations) {
  const required = HOWTO_HEADINGS[locale];
  const positions = [];

  for (const expected of required) {
    const index = headings.findIndex((h) => h.text === expected);
    if (index === -1) {
      violations.push({
        rule: "missing-heading",
        message: `Missing required heading "## ${expected}".`,
        detail: expected,
      });
    } else {
      positions.push({ expected, index, line: headings[index].line });
    }
  }

  for (let i = 1; i < positions.length; i += 1) {
    if (positions[i].index < positions[i - 1].index) {
      violations.push({
        rule: "heading-order",
        message: `Heading "## ${positions[i].expected}" appears before "## ${positions[i - 1].expected}".`,
        line: positions[i].line,
        detail: positions[i].expected,
      });
    }
  }
}

function checkBannedJargon(maskedLines, locale, violations) {
  const compiled = BANNED_JARGON.filter((entry) => entry.locales.includes(locale)).map(
    (entry) => ({
      term: entry.term,
      replacement: entry.replacement[locale],
      regex: new RegExp(
        `(?<![\\p{L}\\p{N}_-])${escapeRegExp(entry.term)}(?![\\p{L}\\p{N}_-])`,
        "iu",
      ),
    }),
  );

  for (let i = 0; i < maskedLines.length; i += 1) {
    const raw = maskedLines[i];
    if (!raw.trim() || isModuleDirective(raw) || /^#{1,6}\s+/.test(raw)) {
      continue;
    }
    const prose = stripJsxAndHtmlTags(
      stripMarkdownLinkTargets(stripMarkdownImageSyntax(stripInlineCodeSpans(raw, " "))),
    );
    for (const entry of compiled) {
      if (entry.regex.test(prose)) {
        violations.push({
          rule: "banned-jargon",
          message: `Avoid "${entry.term}" in prose; use "${entry.replacement}" instead.`,
          line: i + 1,
          detail: entry.term,
        });
      }
    }
  }
}

function splitSentences(paragraph) {
  const protectedText = paragraph
    .replace(/\be\.g\./gi, "eg")
    .replace(/\bi\.e\./gi, "ie")
    .replace(/\betc\./gi, "etc")
    .replace(/([A-Za-z0-9])\.(?=[A-Za-z0-9])/g, "$1_DOT_");
  return protectedText
    .split(/(?<=[.!?])\s+/)
    .map((s) => s.replace(/_DOT_/g, ".").trim())
    .filter((s) => s.length > 0);
}

function countWords(sentence) {
  const tokens = sentence.replace(/[*_`~]/g, "").split(/\s+/);
  let count = 0;
  for (const token of tokens) {
    if (/[\p{L}\p{N}]/u.test(token)) {
      count += 1;
    }
  }
  return count;
}

function checkSentenceLengths(maskedLines, violations) {
  let blockText = "";
  let blockLine = 1;

  const flush = () => {
    if (!blockText.trim()) {
      blockText = "";
      return;
    }
    for (const sentence of splitSentences(blockText)) {
      const words = countWords(sentence);
      if (words > MAX_SENTENCE_WORDS) {
        const excerpt = sentence.length > 80 ? `${sentence.slice(0, 77)}...` : sentence;
        violations.push({
          rule: "sentence-too-long",
          message: `Sentence has ${words} words (max ${MAX_SENTENCE_WORDS}): "${excerpt}".`,
          line: blockLine,
          detail: String(words),
        });
      }
    }
    blockText = "";
  };

  for (let i = 0; i < maskedLines.length; i += 1) {
    const raw = maskedLines[i];
    if (
      !raw.trim() ||
      isModuleDirective(raw) ||
      /^#{1,6}\s+/.test(raw) ||
      isHtmlOnlyLine(raw) ||
      isTableSeparatorLine(raw) ||
      /^\s*!\[/.test(raw)
    ) {
      flush();
      continue;
    }

    const listMatch = /^\s*(?:[-*+]|\d+\.)\s+(.*)$/.exec(raw);
    const cleanedSource = listMatch ? listMatch[1] : raw;
    if (listMatch) {
      flush();
    }

    const prose = stripJsxAndHtmlTags(
      stripMarkdownLinkTargets(stripMarkdownImageSyntax(stripInlineCodeSpans(cleanedSource, "CODE"))),
    ).trim();

    if (!prose) {
      flush();
      continue;
    }

    if (!blockText) {
      blockLine = i + 1;
      blockText = prose;
    } else {
      blockText = `${blockText} ${prose}`;
    }
  }
  flush();
}

function checkImages(images, options, violations) {
  if (images.length === 0) {
    violations.push({
      rule: "missing-screenshot",
      message: "How-to pages must include at least one screenshot.",
    });
    return;
  }

  for (const img of images) {
    if (!img.alt.trim()) {
      violations.push({
        rule: "missing-alt-text",
        message: `Screenshot "${img.src}" is missing descriptive alt text.`,
        line: img.line,
        detail: img.src,
      });
    }

    if (options.imageSizes !== undefined) {
      const size = lookupImageSize(options.imageSizes, img.src);
      if (size === undefined) {
        violations.push({
          rule: "screenshot-missing-file",
          message: `Screenshot file "${img.src}" does not exist.`,
          line: img.line,
          detail: img.src,
        });
      } else if (size > MAX_SCREENSHOT_BYTES) {
        violations.push({
          rule: "screenshot-too-large",
          message: `Screenshot "${img.src}" is ${size} bytes (max ${MAX_SCREENSHOT_BYTES} bytes).`,
          line: img.line,
          detail: String(size),
        });
      }
    }
  }
}

/**
 * Checks one how-to page source string against the shared plain-language rules.
 * Independent of the Astro build.
 */
export function checkHowToPage(source, options = {}) {
  const locale = resolveLocale(options);
  const { lines, bodyStartIndex } = stripFrontmatter(source);
  const masked = maskFencedCodeBlocks(lines, bodyStartIndex);
  const violations = [];

  checkHeadings(extractH2Headings(masked), locale, violations);
  checkImages(extractMarkdownImages(source), options, violations);
  checkBannedJargon(masked, locale, violations);
  checkSentenceLengths(masked, violations);

  return violations;
}
