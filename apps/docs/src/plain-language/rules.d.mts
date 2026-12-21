export const MAX_SENTENCE_WORDS: number;
export const MAX_SCREENSHOT_BYTES: number;

export type SupportedLocale = "en" | "fr";

export const HOWTO_HEADINGS: Readonly<Record<SupportedLocale, readonly string[]>>;

export interface BannedJargonEntry {
  readonly term: string;
  readonly locales: readonly SupportedLocale[];
  readonly replacement: Readonly<Record<SupportedLocale, string>>;
}

export const BANNED_JARGON: readonly BannedJargonEntry[];
