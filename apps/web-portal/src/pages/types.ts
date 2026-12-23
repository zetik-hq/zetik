import type { WasmClient } from "@zetik/wasm-client";
import type { ImageDecodeClient } from "@zetik/wasm-client/decode";

/** Shared props contract injected into every registered portal page component. */
export interface PortalPageProps {
  client: WasmClient;
  /** Replaces the worker-backed barcode image decoder of `/checker` in tests. */
  imageDecoder?: ImageDecodeClient;
  studioUrl: string;
  /** Optional commercial B2B/Partner Portal base URL (EPIC 4.4, from VITE_PORTAL_URL). */
  portalUrl?: string;
  maxHandoffFragmentLength: number;
  referenceDate: string;
  onDownloadFile: (fileName: string, blob: Blob) => void;
  onOpenStudioUrl: (url: string) => void;
}
