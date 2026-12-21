import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import {
  Activity,
  Database,
  Factory,
  FolderSync,
  KeyRound,
  LogOut,
  MonitorSmartphone,
  QrCode,
  Radio,
  ShieldAlert,
  ShieldCheck,
} from "lucide-react";
import {
  Badge,
  Button,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  ThemeProvider,
  ThemeToggle,
} from "@zetik/ui";
import { createEdgeApiClient, type EdgeApiClient } from "./api.js";
import {
  createEdgeCockpitStore,
  type EdgeCockpitStore,
} from "./cockpit-store.js";
import { AirGapPanel } from "./airgap/AirGapPanel.js";
import { LicenseBanner } from "./airgap/LicenseBanner.js";
import { OtPanel } from "./ot/OtPanel.js";
import { ErpPanel } from "./erp/ErpPanel.js";
import { ApiKeysPanel } from "./components/ApiKeysPanel.js";
import { AssistBanner } from "./components/AssistBanner.js";
import { AssistStartModal } from "./components/AssistStartModal.js";
import { AuthGate } from "./components/AuthGate.js";
import { PoolMap } from "./components/PoolMap.js";
import { WatchedFolderMapper } from "./components/WatchedFolderMapper.js";
import { StationsTab } from "./stations/StationsTab.js";
import type { PrinterSnapshot } from "./types.js";

export interface EdgeCockpitAppProps {
  apiClient?: EdgeApiClient;
  store?: EdgeCockpitStore;
}

function EdgeCockpitInner({
  api,
  store,
}: {
  api: EdgeApiClient;
  store: EdgeCockpitStore;
}) {
  const state = useSyncExternalStore(store.subscribe, store.getSnapshot);
  const [assistModalOpen, setAssistModalOpen] = useState(false);

  useEffect(() => {
    void store.loadAuthStatus();
  }, [store]);

  useEffect(() => {
    if (!state.authStatus?.authenticated) return;
    void store.hydrate();
    return store.connectEvents();
  }, [store, state.authStatus?.authenticated]);

  const allEndpoints = useMemo(
    () => state.pools.flatMap((p) => p.endpoints),
    [state.pools],
  );

  const lockedPrinterLabel = useMemo(() => {
    if (!state.assistStatus.allowed_printer_id) return null;
    const ep = allEndpoints.find(
      (p) => p.id === state.assistStatus.allowed_printer_id,
    );
    return ep
      ? `${ep.name} · ${ep.host}:${ep.port}`
      : state.assistStatus.allowed_printer_id;
  }, [allEndpoints, state.assistStatus.allowed_printer_id]);

  const handleStartAssist = async (
    level: "level1" | "level2",
    printerId?: string | null,
  ) => {
    const started = await store.startAssistSession(level, printerId);
    if (started) {
      setAssistModalOpen(false);
    }
  };

  if (state.authStatus === null) {
    return (
      <div className="flex min-h-screen items-center justify-center bg-[var(--surface-0)] text-xs font-mono text-[var(--text-muted)]">
        Connecting to zetik-edge...
      </div>
    );
  }

  if (!state.authStatus.authenticated) {
    return (
      <AuthGate
        bootstrapped={state.authStatus.bootstrapped}
        busy={state.authBusy}
        error={state.authError}
        onBootstrap={store.bootstrapAdmin}
        onLogin={store.loginAdmin}
      />
    );
  }

  const totalPrinters = state.pools.reduce(
    (sum, p) => sum + Math.max(p.live_printers.length, p.endpoints.length),
    0,
  );
  const faultedCount = state.pools.reduce(
    (sum, p) =>
      sum +
      p.live_printers.filter(
        (pr: PrinterSnapshot) => pr.health.state === "faulted",
      ).length,
    0,
  );

  return (
    <div className="min-h-screen bg-[var(--surface-0)] text-[var(--text-primary)]">
      <LicenseBanner license={state.license} />
      <AssistBanner
        status={state.assistStatus}
        printerLabel={lockedPrinterLabel}
        busy={state.assistBusy}
        onExtend={store.extendAssistSession}
        onKill={store.killAssistSession}
      />

      <header className="border-b border-[var(--border-subtle)] bg-[var(--surface-1)]">
        <div className="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div className="flex items-center gap-3">
            <span className="inline-flex h-8 w-8 items-center justify-center rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] font-mono text-sm font-bold text-[var(--color-thermal-orange-ink)]">
              ZE
            </span>
            <div>
              <h1 className="text-sm font-bold tracking-tight text-[var(--text-primary)]">
                Zetik Edge · Fleet Supervision Cockpit
              </h1>
              <div className="flex flex-wrap items-center gap-2 text-xs text-[var(--text-muted)]">
                <span className="font-mono">{state.authStatus.actor_id}</span>
                <span>·</span>
                <span className="font-mono">
                  {state.pools.length} pool(s) / {totalPrinters} printer(s)
                </span>
                {faultedCount > 0 && (
                  <Badge variant="safety">{faultedCount} FAULTED</Badge>
                )}
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Badge
              variant={state.sseConnected ? "optical" : "amber"}
              data-testid="sse-status-badge"
            >
              <Radio className="h-3 w-3" />
              {state.sseConnected ? "SSE Live" : "SSE Reconnecting"}
            </Badge>

            {state.ledger && (
              <Badge variant={state.ledger.valid ? "optical" : "safety"}>
                <ShieldCheck className="h-3 w-3" />
                Ledger #{state.ledger.last_seq_no}
              </Badge>
            )}

            {!state.assistStatus.active && (
              <Button
                type="button"
                size="sm"
                variant="outline"
                data-testid="open-assist-modal-btn"
                onClick={() => {
                  store.clearAssistError();
                  setAssistModalOpen(true);
                }}
              >
                <ShieldAlert className="h-3.5 w-3.5 text-[var(--color-amber-text)]" />
                zetik-assist
              </Button>
            )}

            <ThemeToggle />

            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => void store.logoutAdmin()}
            >
              <LogOut className="h-3.5 w-3.5" />
              Sign Out
            </Button>
          </div>
        </div>
      </header>

      <main className="mx-auto max-w-7xl px-4 py-5">
        <Tabs defaultValue="pools" className="space-y-4">
          <TabsList className="flex flex-wrap gap-1">
            <TabsTrigger value="pools" data-testid="tab-pools">
              <Activity className="mr-1.5 h-3.5 w-3.5" />
              Fleet Pools
            </TabsTrigger>
            <TabsTrigger value="watched-folders" data-testid="tab-watched-folders">
              <FolderSync className="mr-1.5 h-3.5 w-3.5" />
              Watched Folders
            </TabsTrigger>
            <TabsTrigger value="stations" data-testid="tab-stations">
              <MonitorSmartphone className="mr-1.5 h-3.5 w-3.5" />
              Stations
            </TabsTrigger>
            <TabsTrigger value="api-keys" data-testid="tab-api-keys">
              <KeyRound className="mr-1.5 h-3.5 w-3.5" />
              API Keys
            </TabsTrigger>
            <TabsTrigger value="air-gap" data-testid="tab-air-gap">
              <QrCode className="mr-1.5 h-3.5 w-3.5" />
              Air-Gap
            </TabsTrigger>
            <TabsTrigger value="ot" data-testid="tab-ot">
              <Factory className="mr-1.5 h-3.5 w-3.5" />
              OT Lines
            </TabsTrigger>
            <TabsTrigger value="erp" data-testid="tab-erp">
              <Database className="mr-1.5 h-3.5 w-3.5" />
              ERP Connectors
            </TabsTrigger>
          </TabsList>

          <TabsContent value="pools">
            <PoolMap
              pools={state.pools}
              failoverFeed={state.failoverFeed}
              onTriggerFailover={store.triggerFailover}
              onRecoverPrinter={store.recoverPrinter}
              onSaveRfidCalibration={store.saveRfidCalibration}
              onLoadPrinterVoids={(poolId, printerId) =>
                api.listPrinterVoids(poolId, printerId)
              }
              pausedRfidJobs={state.pausedRfidJobs}
              onResumeRfidJob={store.resumeRfidJob}
            />
          </TabsContent>

          <TabsContent value="watched-folders">
            <WatchedFolderMapper
              rules={state.watchedFolders}
              pools={state.pools}
              templates={state.templates}
              onPreview={api.previewWatchedFolder}
              onCreateRule={store.createWatchedFolder}
              onToggleRule={store.toggleWatchedFolder}
              onDeleteRule={store.deleteWatchedFolder}
            />
          </TabsContent>

          <TabsContent value="stations">
            <StationsTab
              profiles={state.stationProfiles}
              products={state.stationProducts}
              workOrders={state.stationWorkOrders}
              operators={state.stationOperators}
              scales={state.scales}
              liveScaleReadings={state.liveScaleReadings}
              templates={state.templates}
              pools={state.pools}
              onCreateProfile={store.createStationProfile}
              onUpdateProfile={store.updateStationProfile}
              onDeleteProfile={store.deleteStationProfile}
              onCreateProduct={store.createStationProduct}
              onUpdateProduct={store.updateStationProduct}
              onDeleteProduct={store.deleteStationProduct}
              onCreateWorkOrder={store.createStationWorkOrder}
              onUpdateWorkOrder={store.updateStationWorkOrder}
              onDeleteWorkOrder={store.deleteStationWorkOrder}
              onCreateOperator={store.createStationOperator}
              onUpdateOperator={store.updateStationOperator}
              onDeleteOperator={store.deleteStationOperator}
              onCreateScale={store.createScale}
              onUpdateScale={store.updateScale}
              onDeleteScale={store.deleteScale}
              onTareScale={store.tareScale}
              onZeroScale={store.zeroScale}
            />
          </TabsContent>

          <TabsContent value="api-keys">
            <ApiKeysPanel
              keys={state.apiKeys}
              onCreateKey={store.createApiKey}
              onCreatePairingKey={() => api.createPairingKey("odoo-connector")}
              onRotateKey={store.rotateApiKey}
              onRevokeKey={store.revokeApiKey}
            />
          </TabsContent>

          <TabsContent value="air-gap">
            <AirGapPanel
              license={state.license}
              api={api}
              onLicenseChange={store.setLicense}
            />
          </TabsContent>

          <TabsContent value="ot">
            <OtPanel api={api} />
          </TabsContent>

          <TabsContent value="erp">
            <ErpPanel api={api} />
          </TabsContent>
        </Tabs>
      </main>

      <AssistStartModal
        open={assistModalOpen}
        printers={allEndpoints}
        busy={state.assistBusy}
        error={state.assistError}
        onClose={() => setAssistModalOpen(false)}
        onStart={handleStartAssist}
      />
    </div>
  );
}

/** Root Screen 4 Fleet Supervision Cockpit application wrapped in Antigravity ThemeProvider. */
export function EdgeCockpitApp({ apiClient, store }: EdgeCockpitAppProps) {
  const api = useMemo(() => apiClient ?? createEdgeApiClient(), [apiClient]);
  const cockpitStore = useMemo(
    () => store ?? createEdgeCockpitStore(api),
    [api, store],
  );
  return (
    <ThemeProvider>
      <EdgeCockpitInner api={api} store={cockpitStore} />
    </ThemeProvider>
  );
}
