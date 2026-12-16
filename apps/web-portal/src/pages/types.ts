import type { WasmClient } from "@zetik/wasm-client";

/** Shared props contract injected into every registered portal page component. */
export interface PortalPageProps {
  client: WasmClient;
  studioUrl: string;
  /** Optional commercial B2B/Partner Portal base URL (EPIC 4.4, from VITE_PORTAL_URL). */
  portalUrl?: string;
  maxHandoffFragmentLength: number;
  referenceDate: string;
  onDownloadFile: (fileName: string, blob: Blob) => void;
  onOpenStudioUrl: (url: string) => void;
}
