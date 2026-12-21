export const STUDIO_BASE_URL: "https://studio.zetik.io";
export const TEMPLATE_QUERY_PARAM: "template";
export const TEMPLATE_ID_MAX_LENGTH: 128;
export const TEMPLATE_ID_PATTERN: RegExp;

export function loadCanonicalTemplateIds(repoRoot?: string): Set<string>;
export function isValidTemplateIdFormat(value: unknown): value is string;
export function buildStudioTemplateHref(
  templateId?: string,
  allowedIds?: ReadonlySet<string>,
): string;
