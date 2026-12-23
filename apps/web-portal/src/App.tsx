import { useEffect, useRef, type ComponentType } from "react";
import { I18nProvider, ThemeProvider, type Locale, type ThemeMode } from "@zetik/ui";
import {
  MAX_HANDOFF_FRAGMENT_LENGTH,
  createWorkerWasmClient,
  type WasmClient,
} from "@zetik/wasm-client";
import type { ImageDecodeClient } from "@zetik/wasm-client/decode";
import { PortalLayout } from "./components/PortalLayout.js";
import { DEFAULT_PORTAL_PAGES } from "./pages/registry.js";
import type { PortalPageProps } from "./pages/types.js";
import {
  PortalRouterProvider,
  parsePortalLocation,
  splitPathAndSearch,
  usePortalRouter,
  type PortalRouteId,
} from "./router.js";

const DEFAULT_STUDIO_URL =
  (import.meta as unknown as { env?: Record<string, string | undefined> }).env?.[
    "VITE_STUDIO_URL"
  ] ?? "/studio/";

const DEFAULT_PORTAL_URL = (
  (import.meta as unknown as { env?: Record<string, string | undefined> }).env?.[
    "VITE_PORTAL_URL"
  ] ?? ""
).trim();

const DEFAULT_DOCS_URL = (
  (import.meta as unknown as { env?: Record<string, string | undefined> }).env?.[
    "VITE_DOCS_URL"
  ] ?? ""
).trim();

export interface WebPortalAppProps {
  wasmClient?: WasmClient;
  /** Optional barcode image decoder for deterministic `/checker` tests. */
  imageDecoder?: ImageDecodeClient;
  /** Optional initial path for deterministic routing tests (e.g. "/checker", "/fr/"). */
  initialPath?: string;
  initialLocale?: Locale;
  initialTheme?: ThemeMode;
  studioUrl?: string;
  /** Optional commercial B2B/Partner Portal URL (defaults to VITE_PORTAL_URL when set). */
  portalUrl?: string;
  /** Optional documentation site origin (defaults to VITE_DOCS_URL when set). */
  docsUrl?: string;
  maxHandoffFragmentLength?: number;
  /** Optional deterministic YYYY-MM-DD reference date for Wasm rendering & PDFs. */
  referenceDate?: string;
  /** Optional page overrides for downstream route registration or testing. */
  pages?: Partial<Record<PortalRouteId, ComponentType<PortalPageProps>>>;
  /** Injectable download hook for deterministic testing of .pdf and .zetik.json downloads. */
  onDownloadFile?: (fileName: string, blob: Blob) => void;
  /** Injectable navigation hook for deterministic testing of #ir= Studio handoff URLs. */
  onOpenStudioUrl?: (url: string) => void;
}

function triggerBrowserDownload(fileName: string, blob: Blob): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = fileName;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  URL.revokeObjectURL(url);
}

interface PortalRouteOutletProps extends PortalPageProps {
  pages: Partial<Record<PortalRouteId, ComponentType<PortalPageProps>>>;
  docsUrl?: string;
}

function PortalRouteOutlet({ pages, docsUrl, ...pageProps }: PortalRouteOutletProps) {
  const { location } = usePortalRouter();
  const ActivePage = pages[location.route] ?? DEFAULT_PORTAL_PAGES[location.route];
  return (
    <PortalLayout {...(docsUrl !== undefined ? { docsUrl } : {})}>
      <ActivePage {...pageProps} />
    </PortalLayout>
  );
}

/** Root 6-route bilingual Web Portal application with injectable WasmClient & handoff hooks. */
export function WebPortalApp({
  wasmClient,
  imageDecoder,
  initialPath,
  initialLocale,
  initialTheme,
  studioUrl = DEFAULT_STUDIO_URL,
  portalUrl = DEFAULT_PORTAL_URL,
  docsUrl = DEFAULT_DOCS_URL,
  maxHandoffFragmentLength = MAX_HANDOFF_FRAGMENT_LENGTH,
  referenceDate = new Date().toISOString().slice(0, 10),
  pages = {},
  onDownloadFile = triggerBrowserDownload,
  onOpenStudioUrl = (url: string) => {
    window.open(url, "_blank", "noopener,noreferrer");
  },
}: WebPortalAppProps) {
  const ownedClientRef = useRef<WasmClient | null>(null);
  if (!wasmClient && !ownedClientRef.current) {
    ownedClientRef.current = createWorkerWasmClient();
  }
  const activeClient = wasmClient ?? (ownedClientRef.current as WasmClient);

  useEffect(() => {
    return () => {
      ownedClientRef.current?.dispose();
      ownedClientRef.current = null;
    };
  }, []);

  const effectiveInitialLocale: Locale =
    initialLocale ??
    parsePortalLocation(
      initialPath !== undefined
        ? splitPathAndSearch(initialPath).pathname
        : typeof window !== "undefined"
          ? window.location.pathname
          : "/",
    ).locale;

  return (
    <ThemeProvider {...(initialTheme !== undefined ? { initialTheme } : {})}>
      <I18nProvider initialLocale={effectiveInitialLocale}>
        <PortalRouterProvider {...(initialPath !== undefined ? { initialPath } : {})}>
          <PortalRouteOutlet
            pages={pages}
            docsUrl={docsUrl}
            client={activeClient}
            {...(imageDecoder !== undefined ? { imageDecoder } : {})}
            studioUrl={studioUrl}
            portalUrl={portalUrl}
            maxHandoffFragmentLength={maxHandoffFragmentLength}
            referenceDate={referenceDate}
            onDownloadFile={onDownloadFile}
            onOpenStudioUrl={onOpenStudioUrl}
          />
        </PortalRouterProvider>
      </I18nProvider>
    </ThemeProvider>
  );
}
