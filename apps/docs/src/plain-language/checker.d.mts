import type { SupportedLocale } from "./rules.d.mts";

export type ViolationRule =
  | "banned-jargon"
  | "sentence-too-long"
  | "missing-screenshot"
  | "missing-heading"
  | "heading-order"
  | "missing-alt-text"
  | "screenshot-missing-file"
  | "screenshot-too-large";

export interface PlainLanguageViolation {
  readonly rule: ViolationRule;
  readonly message: string;
  readonly line?: number;
  readonly detail?: string;
}

export interface CheckHowToOptions {
  readonly locale?: SupportedLocale;
  readonly filePath?: string;
  readonly imageSizes?: ReadonlyMap<string, number> | Readonly<Record<string, number>>;
}

export interface ExtractedImage {
  readonly alt: string;
  readonly src: string;
  readonly line: number;
}

export function checkHowToPage(
  source: string,
  options?: CheckHowToOptions,
): PlainLanguageViolation[];

export function extractMarkdownImages(source: string): ExtractedImage[];
