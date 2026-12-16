import {
  buildStudioHandoffUrl,
  encodeIrHandoffFragment,
  type IsoOpticalGrade,
  type LabelDocument,
} from "@zetik/wasm-client";

export type GradeBadgeVariant = "optical" | "amber" | "safety";

/** Maps an ISO optical grade to its Antigravity badge semantic variant. */
export function gradeBadgeVariant(grade: IsoOpticalGrade): GradeBadgeVariant {
  if (grade === "A") {
    return "optical";
  }
  if (grade === "B" || grade === "C") {
    return "amber";
  }
  return "safety";
}

export interface StudioHandoffOptions {
  document: LabelDocument;
  sampleData: Record<string, unknown>;
  name?: string;
  fallbackFileName?: string;
  studioUrl: string;
  maxHandoffFragmentLength: number;
  onOpenStudioUrl: (url: string) => void;
  onDownloadFile: (fileName: string, blob: Blob) => void;
}

export interface StudioHandoffOutcome {
  /** True when the compressed `#ir=` fragment exceeded the safe URL limit and fell back to `.zetik.json`. */
  usedFallbackDownload: boolean;
}

/**
 * Encodes a Zetik IR document + sample data into a compressed `#ir=` URL fragment
 * and opens Zetik Studio, falling back to a `.zetik.json` download when oversized.
 */
export async function handoffDocumentToStudio({
  document,
  sampleData,
  name,
  fallbackFileName = "zetik-label.zetik.json",
  studioUrl,
  maxHandoffFragmentLength,
  onOpenStudioUrl,
  onDownloadFile,
}: StudioHandoffOptions): Promise<StudioHandoffOutcome> {
  const envelopeJson = JSON.stringify({
    document,
    sampleData,
    ...(name ? { name } : {}),
  });

  const encoded = await encodeIrHandoffFragment(envelopeJson, {
    maxFragmentLength: maxHandoffFragmentLength,
  });

  if (encoded.exceedsLimit) {
    const jsonBlob = new Blob([JSON.stringify(document, null, 2)], {
      type: "application/json",
    });
    onDownloadFile(fallbackFileName, jsonBlob);
    return { usedFallbackDownload: true };
  }

  const targetUrl = buildStudioHandoffUrl(studioUrl, encoded.fragment);
  onOpenStudioUrl(targetUrl);
  return { usedFallbackDownload: false };
}
