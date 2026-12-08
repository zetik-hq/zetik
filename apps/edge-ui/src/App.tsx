import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Activity,
  FolderSync,
  KeyRound,
  LogOut,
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
import {
  createEdgeApiClient,
  type CreateWatchedFolderInput,
  type EdgeApiClient,
} from "./api.js";
import { ApiKeysPanel } from "./components/ApiKeysPanel.js";
import { AssistBanner } from "./components/AssistBanner.js";
import { AssistStartModal } from "./components/AssistStartModal.js";
import { AuthGate } from "./components/AuthGate.js";
import { PoolMap, type FailoverFeedItem } from "./components/PoolMap.js";
import { WatchedFolderMapper } from "./components/WatchedFolderMapper.js";
import type {
  ApiKeyRecord,
  ApiKeyScope,
  AssistStatusResponse,
  AuthStatusResponse,
  EdgeEvent,
  LedgerVerifyResponse,
  PoolOverview,
  PrinterSnapshot,
  TemplateRecord,
  WatchedFolderRuleRecord,
} from "./types.js";
import { computeWearSummary } from "./wear.js";

const INACTIVE_ASSIST: AssistStatusResponse = {
  active: false,
  session_id: null,
  code: null,
  level: null,
  allowed_printer_id: null,
  expires_at: null,
};

export interface EdgeCockpitAppProps {
  apiClient?: EdgeApiClient;
}

function applyEdgeEventToPools(
  pools: PoolOverview[],
  event: EdgeEvent,
): PoolOverview[] {
  switch (event.type) {
    case "pool_state": {
      const updates = new Map(event.pools.map((p) => [p.pool_id, p.printers]));
      return pools.map((overview) => {
        const nextPrinters = updates.get(overview.pool.id);
        if (!nextPrinters) return overview;
        return {
          ...overview,
          live_printers: nextPrinters,
        };
      });
    }
    case "printer_faulted": {
      return pools.map((overview) => {
        if (overview.pool.id !== event.pool_id) return overview;
        return {
          ...overview,
          live_printers: overview.live_printers.map((p) =>
            p.id === event.printer_id
              ? { ...p, health: { state: "faulted", reason: event.reason } }
              : p,
          ),
        };
      });
    }
    case "odometer_updated": {
      return pools.map((overview) => {
        if (overview.pool.id !== event.pool_id) return overview;
        return {
          ...overview,
          live_printers: overview.live_printers.map((p) => {
            if (p.id !== event.printer_id) return p;
            const summary = computeWearSummary(
              event.head_odometer_mm,
              event.head_limit_mm,
            );
            return {
              ...p,
              head_odometer_mm: event.head_odometer_mm,
              total_um: event.total_um,
              head_limit_mm: event.head_limit_mm,
              wear_level: summary.level,
            };
          }),
        };
      });
    }
    case "wear_alert": {
      return pools.map((overview) => {
        if (overview.pool.id !== event.pool_id) return overview;
        return {
          ...overview,
          live_printers: overview.live_printers.map((p) =>
            p.id === event.alert.printer_id
              ? {
                  ...p,
                  head_odometer_mm: event.alert.head_odometer_mm,
                  head_limit_mm: event.alert.head_limit_mm,
                  wear_level: event.alert.level,
                }
              : p,
          ),
        };
      });
    }
    default:
      return pools;
  }
}

const MAX_FAILOVER_FEED_ITEMS = 20;

function prependFailoverFeedItem(
  prev: FailoverFeedItem[],
  poolId: string,
  record: FailoverFeedItem["record"],
  now: Date = new Date(),
): FailoverFeedItem[] {
  return [
    {
      id: `${poolId}-${record.from_printer_id}-${now.getTime()}`,
      pool_id: poolId,
      timestamp: now.toISOString().slice(11, 19),
      record,
    },
    ...prev.slice(0, MAX_FAILOVER_FEED_ITEMS - 1),
  ];
}

function EdgeCockpitInner({ api }: { api: EdgeApiClient }) {
  const [authStatus, setAuthStatus] = useState<AuthStatusResponse | null>(null);
  const [authBusy, setAuthBusy] = useState(false);
  const [authError, setAuthError] = useState<string | null>(null);

  const [pools, setPools] = useState<PoolOverview[]>([]);
  const [templates, setTemplates] = useState<TemplateRecord[]>([]);
  const [watchedFolders, setWatchedFolders] = useState<WatchedFolderRuleRecord[]>([]);
  const [apiKeys, setApiKeys] = useState<ApiKeyRecord[]>([]);
  const [assistStatus, setAssistStatus] = useState<AssistStatusResponse>(INACTIVE_ASSIST);
  const [ledger, setLedger] = useState<LedgerVerifyResponse | null>(null);
  const [failoverFeed, setFailoverFeed] = useState<FailoverFeedItem[]>([]);
  const [sseConnected, setSseConnected] = useState(false);

  const [assistModalOpen, setAssistModalOpen] = useState(false);
  const [assistBusy, setAssistBusy] = useState(false);
  const [assistError, setAssistError] = useState<string | null>(null);

  const loadAuthStatus = useCallback(async () => {
    try {
      const status = await api.getAuthStatus();
      setAuthStatus(status);
    } catch (err) {
      setAuthError(
        err instanceof Error ? err.message : "Failed to reach zetik-edge daemon",
      );
      setAuthStatus({
        bootstrapped: true,
        authenticated: false,
        actor_id: null,
        scope: null,
      });
    }
  }, [api]);

  const loadWorkspaceData = useCallback(async () => {
    const [poolsRes, templatesRes, ledgerRes] = await Promise.allSettled([
      api.listPools(),
      api.listTemplates(),
      api.verifyLedger(),
    ]);
    if (poolsRes.status === "fulfilled") setPools(poolsRes.value);
    if (templatesRes.status === "fulfilled") setTemplates(templatesRes.value);
    if (ledgerRes.status === "fulfilled") setLedger(ledgerRes.value);

    // Admin-scoped resources fail gracefully for `supervise`-only principals.
    const [wfRes, keysRes, assistRes] = await Promise.allSettled([
      api.listWatchedFolders(),
      api.listApiKeys(),
      api.getAssistStatus(),
    ]);
    if (wfRes.status === "fulfilled") setWatchedFolders(wfRes.value);
    if (keysRes.status === "fulfilled") setApiKeys(keysRes.value);
    if (assistRes.status === "fulfilled") setAssistStatus(assistRes.value);
  }, [api]);

  useEffect(() => {
    void loadAuthStatus();
  }, [loadAuthStatus]);

  useEffect(() => {
    if (!authStatus?.authenticated) return;

    void loadWorkspaceData();

    const unsubscribe = api.subscribeEvents(
      (event) => {
        setPools((prev) => applyEdgeEventToPools(prev, event));

        if (event.type === "failover_triggered") {
          setFailoverFeed((prev) =>
            prependFailoverFeedItem(prev, event.pool_id, event.record),
          );
        } else if (event.type === "assist_session_started") {
          setAssistStatus({
            active: true,
            session_id: event.session_id,
            code: event.code,
            level: event.level,
            allowed_printer_id: event.allowed_printer_id,
            expires_at: event.expires_at,
          });
        } else if (event.type === "assist_session_extended") {
          setAssistStatus((prev) => ({
            ...prev,
            expires_at: event.expires_at,
          }));
        } else if (event.type === "assist_session_ended") {
          setAssistStatus(INACTIVE_ASSIST);
        }
      },
      (connected) => setSseConnected(connected),
    );

    return unsubscribe;
  }, [api, authStatus?.authenticated, loadWorkspaceData]);

  const allEndpoints = useMemo(
    () => pools.flatMap((p) => p.endpoints),
    [pools],
  );

  const lockedPrinterLabel = useMemo(() => {
    if (!assistStatus.allowed_printer_id) return null;
    const ep = allEndpoints.find((p) => p.id === assistStatus.allowed_printer_id);
    return ep ? `${ep.name} · ${ep.host}:${ep.port}` : assistStatus.allowed_printer_id;
  }, [allEndpoints, assistStatus.allowed_printer_id]);

  const handleBootstrap = async (username: string, password: string) => {
    setAuthBusy(true);
    setAuthError(null);
    try {
      await api.bootstrapAdmin(username, password);
      await api.loginAdmin(username, password);
      await loadAuthStatus();
    } catch (err) {
      setAuthError(err instanceof Error ? err.message : "Bootstrap failed");
    } finally {
      setAuthBusy(false);
    }
  };

  const handleLogin = async (username: string, password: string) => {
    setAuthBusy(true);
    setAuthError(null);
    try {
      await api.loginAdmin(username, password);
      await loadAuthStatus();
    } catch (err) {
      setAuthError(err instanceof Error ? err.message : "Authentication failed");
    } finally {
      setAuthBusy(false);
    }
  };

  const handleLogout = async () => {
    try {
      await api.logoutAdmin();
    } finally {
      setAuthStatus((prev) =>
        prev ? { ...prev, authenticated: false, actor_id: null, scope: null } : null,
      );
      setAssistStatus(INACTIVE_ASSIST);
    }
  };

  const handleStartAssist = async (
    level: "level1" | "level2",
    printerId?: string | null,
  ) => {
    setAssistBusy(true);
    setAssistError(null);
    try {
      const started = await api.startAssistSession(level, printerId);
      setAssistStatus({
        active: true,
        session_id: started.session_id,
        code: started.code,
        level: started.level,
        allowed_printer_id: started.allowed_printer_id,
        expires_at: started.expires_at,
      });
      setAssistModalOpen(false);
    } catch (err) {
      setAssistError(err instanceof Error ? err.message : "Failed to start session");
    } finally {
      setAssistBusy(false);
    }
  };

  const handleExtendAssist = async () => {
    setAssistBusy(true);
    try {
      const extended = await api.extendAssistSession(60);
      setAssistStatus((prev) => ({
        ...prev,
        expires_at: extended.expires_at,
      }));
    } finally {
      setAssistBusy(false);
    }
  };

  const handleKillAssist = async () => {
    setAssistBusy(true);
    try {
      await api.killAssistSession("operator_kill_switch");
      setAssistStatus(INACTIVE_ASSIST);
    } finally {
      setAssistBusy(false);
    }
  };

  const handleTriggerFailover = async (
    poolId: string,
    fromPrinterId: string,
    reason?: string,
  ) => {
    const record = await api.triggerManualFailover(poolId, fromPrinterId, reason);
    setFailoverFeed((prev) => prependFailoverFeedItem(prev, poolId, record));
    const refreshed = await api.listPools();
    setPools(refreshed);
  };

  const handleRecoverPrinter = async (poolId: string, printerId: string) => {
    const updated = await api.recoverPrinter(poolId, printerId);
    setPools((prev) =>
      prev.map((p) => (p.pool.id === poolId ? updated : p)),
    );
  };

  const handleCreateWatchedFolder = async (input: CreateWatchedFolderInput) => {
    const created = await api.createWatchedFolder(input);
    setWatchedFolders((prev) => [...prev, created]);
    return created;
  };

  const handleToggleWatchedFolder = async (rule: WatchedFolderRuleRecord) => {
    const updated = await api.updateWatchedFolder(rule.id, {
      name: rule.name,
      directory_path: rule.directory_path,
      file_format: rule.file_format,
      template_id: rule.template_id,
      pool_id: rule.pool_id,
      field_mapping: rule.field_mapping,
      enabled: !rule.enabled,
    });
    setWatchedFolders((prev) =>
      prev.map((r) => (r.id === updated.id ? updated : r)),
    );
  };

  const handleDeleteWatchedFolder = async (id: string) => {
    await api.deleteWatchedFolder(id);
    setWatchedFolders((prev) => prev.filter((r) => r.id !== id));
  };

  const handleCreateApiKey = async (name: string, scope: ApiKeyScope) => {
    const issued = await api.createApiKey(name, scope);
    setApiKeys((prev) => [issued.record, ...prev]);
    return issued;
  };

  const handleRotateApiKey = async (id: string) => {
    const issued = await api.rotateApiKey(id);
    const refreshed = await api.listApiKeys();
    setApiKeys(refreshed);
    return issued;
  };

  const handleRevokeApiKey = async (id: string) => {
    await api.revokeApiKey(id);
    const refreshed = await api.listApiKeys();
    setApiKeys(refreshed);
  };

  if (authStatus === null) {
    return (
      <div className="flex min-h-screen items-center justify-center bg-[var(--surface-0)] text-xs font-mono text-[var(--text-muted)]">
        Connecting to zetik-edge...
      </div>
    );
  }

  if (!authStatus.authenticated) {
    return (
      <AuthGate
        bootstrapped={authStatus.bootstrapped}
        busy={authBusy}
        error={authError}
        onBootstrap={handleBootstrap}
        onLogin={handleLogin}
      />
    );
  }

  const totalPrinters = pools.reduce(
    (sum, p) => sum + Math.max(p.live_printers.length, p.endpoints.length),
    0,
  );
  const faultedCount = pools.reduce(
    (sum, p) =>
      sum +
      p.live_printers.filter(
        (pr: PrinterSnapshot) => pr.health.state === "faulted",
      ).length,
    0,
  );

  return (
    <div className="min-h-screen bg-[var(--surface-0)] text-[var(--text-primary)]">
      <AssistBanner
        status={assistStatus}
        printerLabel={lockedPrinterLabel}
        busy={assistBusy}
        onExtend={handleExtendAssist}
        onKill={handleKillAssist}
      />

      <header className="border-b border-[var(--border-subtle)] bg-[var(--surface-1)]">
        <div className="mx-auto flex max-w-7xl flex-wrap items-center justify-between gap-3 px-4 py-3">
          <div className="flex items-center gap-3">
            <span className="inline-flex h-8 w-8 items-center justify-center rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] font-mono text-sm font-bold text-white">
              ZE
            </span>
            <div>
              <h1 className="text-sm font-bold tracking-tight text-[var(--text-primary)]">
                Zetik Edge · Fleet Supervision Cockpit
              </h1>
              <div className="flex flex-wrap items-center gap-2 text-xs text-[var(--text-muted)]">
                <span className="font-mono">{authStatus.actor_id}</span>
                <span>·</span>
                <span className="font-mono">
                  {pools.length} pool(s) / {totalPrinters} printer(s)
                </span>
                {faultedCount > 0 && (
                  <Badge variant="safety">{faultedCount} FAULTED</Badge>
                )}
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Badge
              variant={sseConnected ? "optical" : "amber"}
              data-testid="sse-status-badge"
            >
              <Radio className="h-3 w-3" />
              {sseConnected ? "SSE Live" : "SSE Reconnecting"}
            </Badge>

            {ledger && (
              <Badge variant={ledger.valid ? "optical" : "safety"}>
                <ShieldCheck className="h-3 w-3" />
                Ledger #{ledger.last_seq_no}
              </Badge>
            )}

            {!assistStatus.active && (
              <Button
                type="button"
                size="sm"
                variant="outline"
                data-testid="open-assist-modal-btn"
                onClick={() => {
                  setAssistError(null);
                  setAssistModalOpen(true);
                }}
              >
                <ShieldAlert className="h-3.5 w-3.5 text-[#F59E0B]" />
                zetik-assist
              </Button>
            )}

            <ThemeToggle />

            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => void handleLogout()}
            >
              <LogOut className="h-3.5 w-3.5" />
              Sign Out
            </Button>
          </div>
        </div>
      </header>

      <main className="mx-auto max-w-7xl px-4 py-5">
        <Tabs defaultValue="pools" className="space-y-4">
          <TabsList>
            <TabsTrigger value="pools" data-testid="tab-pools">
              <Activity className="mr-1.5 h-3.5 w-3.5" />
              Fleet Pools
            </TabsTrigger>
            <TabsTrigger value="watched-folders" data-testid="tab-watched-folders">
              <FolderSync className="mr-1.5 h-3.5 w-3.5" />
              Watched Folders
            </TabsTrigger>
            <TabsTrigger value="api-keys" data-testid="tab-api-keys">
              <KeyRound className="mr-1.5 h-3.5 w-3.5" />
              API Keys
            </TabsTrigger>
          </TabsList>

          <TabsContent value="pools">
            <PoolMap
              pools={pools}
              failoverFeed={failoverFeed}
              onTriggerFailover={handleTriggerFailover}
              onRecoverPrinter={handleRecoverPrinter}
            />
          </TabsContent>

          <TabsContent value="watched-folders">
            <WatchedFolderMapper
              rules={watchedFolders}
              pools={pools}
              templates={templates}
              onPreview={api.previewWatchedFolder}
              onCreateRule={handleCreateWatchedFolder}
              onToggleRule={handleToggleWatchedFolder}
              onDeleteRule={handleDeleteWatchedFolder}
            />
          </TabsContent>

          <TabsContent value="api-keys">
            <ApiKeysPanel
              keys={apiKeys}
              onCreateKey={handleCreateApiKey}
              onCreatePairingKey={() => api.createPairingKey("odoo-connector")}
              onRotateKey={handleRotateApiKey}
              onRevokeKey={handleRevokeApiKey}
            />
          </TabsContent>
        </Tabs>
      </main>

      <AssistStartModal
        open={assistModalOpen}
        printers={allEndpoints}
        busy={assistBusy}
        error={assistError}
        onClose={() => setAssistModalOpen(false)}
        onStart={handleStartAssist}
      />
    </div>
  );
}

/** Root Screen 4 Fleet Supervision Cockpit application wrapped in Antigravity ThemeProvider. */
export function EdgeCockpitApp({ apiClient }: EdgeCockpitAppProps) {
  const api = useMemo(() => apiClient ?? createEdgeApiClient(), [apiClient]);
  return (
    <ThemeProvider>
      <EdgeCockpitInner api={api} />
    </ThemeProvider>
  );
}
