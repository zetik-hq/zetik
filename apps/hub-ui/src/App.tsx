import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Building2,
  ClipboardCheck,
  FileKey2,
  FileSearch,
  Hash,
  KeyRound,
  LogOut,
  Microscope,
  Server,
  ShieldCheck,
} from "lucide-react";
import type { WasmClient } from "@zetik/wasm-client";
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
import { createHubApiClient, type HubApiClient } from "./api.js";
import { AuthScreen } from "./components/AuthScreen.js";
import { FleetPanel } from "./components/FleetPanel.js";
import { InspectionPanel } from "./components/InspectionPanel.js";
import { LedgerExplorerPanel } from "./components/LedgerExplorerPanel.js";
import { LicensePanel } from "./components/LicensePanel.js";
import { OrgRbacPanel } from "./components/OrgRbacPanel.js";
import { QualificationPanel } from "./components/QualificationPanel.js";
import { SerialLeasesPanel } from "./components/SerialLeasesPanel.js";
import { SsoPkiPanel } from "./components/SsoPkiPanel.js";
import type {
  AuthMeResponse,
  EdgeNodeRecord,
  LineRecord,
  PublicAuthDiscoveryResponse,
  SiteRecord,
  TenantRecord,
} from "./types.js";

export interface HubControlPlaneAppProps {
  apiClient?: HubApiClient;
  /** Four-Eyes comparator Wasm client factory; defaults to the Web Worker client. */
  createWasmClient?: () => WasmClient;
}

function HubControlPlaneShell({
  api,
  createWasmClient,
}: {
  api: HubApiClient;
  createWasmClient?: (() => WasmClient) | undefined;
}) {
  const [loading, setLoading] = useState(true);
  const [discovery, setDiscovery] = useState<PublicAuthDiscoveryResponse>({
    break_glass_bootstrapped: false,
    providers: [],
  });
  const [me, setMe] = useState<AuthMeResponse | null>(null);
  const [activeTab, setActiveTab] = useState("org");

  const [tenants, setTenants] = useState<TenantRecord[]>([]);
  const [selectedTenantId, setSelectedTenantId] = useState("");
  const [sites, setSites] = useState<SiteRecord[]>([]);
  const [selectedSiteId, setSelectedSiteId] = useState("");
  const [lines, setLines] = useState<LineRecord[]>([]);
  const [edgeNodes, setEdgeNodes] = useState<EdgeNodeRecord[]>([]);

  const loadDiscovery = useCallback(async () => {
    try {
      setDiscovery(await api.getAuthDiscovery());
    } catch {
      // Keep default discovery state on transient error.
    }
  }, [api]);

  const loadHierarchy = useCallback(async () => {
    try {
      const tenantList = await api.listTenants();
      setTenants(tenantList);
      const nextTenantId =
        tenantList.find((t) => t.id === selectedTenantId)?.id ??
        tenantList[0]?.id ??
        "";
      setSelectedTenantId(nextTenantId);

      if (!nextTenantId) {
        setSites([]);
        setSelectedSiteId("");
        setLines([]);
        setEdgeNodes([]);
        return;
      }

      const siteList = await api.listSites(nextTenantId);
      setSites(siteList);
      const nextSiteId =
        siteList.find((s) => s.id === selectedSiteId)?.id ??
        siteList[0]?.id ??
        "";
      setSelectedSiteId(nextSiteId);

      if (!nextSiteId) {
        setLines([]);
        setEdgeNodes([]);
        return;
      }

      const [lineList, nodeList] = await Promise.all([
        api.listLines(nextSiteId).catch(() => []),
        api.listEdgeNodes(nextSiteId).catch(() => []),
      ]);
      setLines(lineList);
      setEdgeNodes(nodeList);
    } catch {
      setTenants([]);
    }
  }, [api, selectedTenantId, selectedSiteId]);

  useEffect(() => {
    void (async () => {
      setLoading(true);
      await loadDiscovery();
      if (api.getToken()) {
        try {
          const principal = await api.getMe();
          setMe(principal);
        } catch {
          api.setToken(null);
          setMe(null);
        }
      }
      setLoading(false);
    })();
  }, [api, loadDiscovery]);

  useEffect(() => {
    if (me) {
      void loadHierarchy();
    }
  }, [me, loadHierarchy]);

  async function handleAuthenticated(token: string) {
    api.setToken(token);
    const principal = await api.getMe();
    setMe(principal);
    await loadHierarchy();
  }

  async function handleLogout() {
    try {
      await api.logout();
    } catch {
      // Clear local session regardless.
    }
    api.setToken(null);
    setMe(null);
    setTenants([]);
    setSites([]);
    setLines([]);
    setEdgeNodes([]);
    await loadDiscovery();
  }

  async function handleSelectTenant(tenantId: string) {
    setSelectedTenantId(tenantId);
    setSelectedSiteId("");
    try {
      const siteList = await api.listSites(tenantId);
      setSites(siteList);
      const firstSite = siteList[0]?.id ?? "";
      setSelectedSiteId(firstSite);
      if (firstSite) {
        const [lineList, nodeList] = await Promise.all([
          api.listLines(firstSite).catch(() => []),
          api.listEdgeNodes(firstSite).catch(() => []),
        ]);
        setLines(lineList);
        setEdgeNodes(nodeList);
      } else {
        setLines([]);
        setEdgeNodes([]);
      }
    } catch {
      setSites([]);
      setLines([]);
      setEdgeNodes([]);
    }
  }

  async function handleSelectSite(siteId: string) {
    setSelectedSiteId(siteId);
    if (!siteId) {
      setLines([]);
      setEdgeNodes([]);
      return;
    }
    try {
      const [lineList, nodeList] = await Promise.all([
        api.listLines(siteId).catch(() => []),
        api.listEdgeNodes(siteId).catch(() => []),
      ]);
      setLines(lineList);
      setEdgeNodes(nodeList);
    } catch {
      setLines([]);
      setEdgeNodes([]);
    }
  }

  if (loading) {
    return (
      <div className="flex min-h-screen items-center justify-center bg-[var(--surface-0)] text-sm text-[var(--text-secondary)]">
        Connecting to Zetik Hub Control Plane...
      </div>
    );
  }

  if (!me) {
    return (
      <div className="min-h-screen bg-[var(--surface-0)] text-[var(--text-primary)]">
        <header className="flex items-center justify-between border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-6 py-3">
          <div className="flex items-center gap-2 font-semibold">
            <ShieldCheck className="h-5 w-5 text-[var(--color-thermal-orange)]" />
            <span>Zetik Hub</span>
          </div>
          <ThemeToggle />
        </header>
        <AuthScreen
          api={api}
          discovery={discovery}
          onAuthenticated={handleAuthenticated}
          onDiscoveryRefresh={loadDiscovery}
        />
      </div>
    );
  }

  return (
    <div className="min-h-screen bg-[var(--surface-0)] text-[var(--text-primary)]">
      <header className="sticky top-0 z-10 flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border-subtle)] bg-[var(--surface-1)] px-6 py-3">
        <div className="flex flex-wrap items-center gap-3">
          <div className="flex items-center gap-2 font-semibold">
            <ShieldCheck className="h-5 w-5 text-[var(--color-thermal-orange)]" />
            <span>Zetik Hub Control Plane</span>
          </div>
          <Badge variant={me.is_break_glass ? "amber" : "optical"}>
            {me.username}
            {me.is_break_glass ? " (BREAK-GLASS)" : ""}
          </Badge>
          <div className="flex flex-wrap gap-1">
            {me.assignments.slice(0, 3).map((a, idx) => (
              <Badge key={`${a.role}-${a.scope_type}-${idx}`} variant="neutral">
                {a.role}@{a.scope_type}
              </Badge>
            ))}
          </div>
        </div>

        <div className="flex items-center gap-2">
          {tenants.length > 0 && (
            <select
              aria-label="Active Tenant"
              value={selectedTenantId}
              onChange={(e) => void handleSelectTenant(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs text-[var(--text-primary)]"
            >
              {tenants.map((t) => (
                <option key={t.id} value={t.id}>
                  Tenant: {t.name}
                </option>
              ))}
            </select>
          )}
          <ThemeToggle />
          <Button type="button" size="sm" variant="outline" onClick={() => void handleLogout()}>
            <LogOut className="h-3.5 w-3.5" />
            Sign Out
          </Button>
        </div>
      </header>

      <main className="mx-auto max-w-7xl px-4 py-6 sm:px-6">
        <Tabs value={activeTab} onValueChange={setActiveTab} className="space-y-6">
          <TabsList className="flex flex-wrap gap-1">
            <TabsTrigger value="org" className="gap-1.5">
              <Building2 className="h-3.5 w-3.5" />
              Organization & RBAC
            </TabsTrigger>
            <TabsTrigger value="fleet" className="gap-1.5">
              <Server className="h-3.5 w-3.5" />
              Edge Fleet & HA
            </TabsTrigger>
            <TabsTrigger value="leases" className="gap-1.5">
              <Hash className="h-3.5 w-3.5" />
              Serial Pools & Leases
            </TabsTrigger>
            <TabsTrigger value="ledger" className="gap-1.5">
              <FileSearch className="h-3.5 w-3.5" />
              Print Ledger & WORM
            </TabsTrigger>
            <TabsTrigger value="sso" className="gap-1.5">
              <KeyRound className="h-3.5 w-3.5" />
              SSO & Trust Anchors
            </TabsTrigger>
            <TabsTrigger value="inspection" className="gap-1.5">
              <Microscope className="h-3.5 w-3.5" />
              Sanitary Inspection
            </TabsTrigger>
            <TabsTrigger value="qualification" className="gap-1.5">
              <ClipboardCheck className="h-3.5 w-3.5" />
              Qualification & Homologation
            </TabsTrigger>
            <TabsTrigger value="license" className="gap-1.5" data-testid="hub-tab-license">
              <FileKey2 className="h-3.5 w-3.5" />
              License
            </TabsTrigger>
          </TabsList>

          <TabsContent value="license">
            <LicensePanel api={api} />
          </TabsContent>

          <TabsContent value="org">
            <OrgRbacPanel
              api={api}
              me={me}
              tenants={tenants}
              selectedTenantId={selectedTenantId}
              onSelectTenant={(id) => void handleSelectTenant(id)}
              sites={sites}
              selectedSiteId={selectedSiteId}
              onSelectSite={(id) => void handleSelectSite(id)}
              lines={lines}
              onHierarchyChanged={loadHierarchy}
              createWasmClient={createWasmClient}
            />
          </TabsContent>

          <TabsContent value="fleet">
            <FleetPanel
              api={api}
              selectedTenantId={selectedTenantId}
              sites={sites}
              selectedSiteId={selectedSiteId}
              onSelectSite={(id) => void handleSelectSite(id)}
              lines={lines}
              edgeNodes={edgeNodes}
              onFleetChanged={loadHierarchy}
            />
          </TabsContent>

          <TabsContent value="leases">
            <SerialLeasesPanel
              api={api}
              selectedTenantId={selectedTenantId}
              sites={sites}
              edgeNodes={edgeNodes}
            />
          </TabsContent>

          <TabsContent value="ledger">
            <LedgerExplorerPanel
              api={api}
              selectedTenantId={selectedTenantId}
              sites={sites}
              selectedSiteId={selectedSiteId}
              onSelectSite={(id) => void handleSelectSite(id)}
              lines={lines}
              edgeNodes={edgeNodes}
            />
          </TabsContent>

          <TabsContent value="sso">
            <SsoPkiPanel api={api} selectedTenantId={selectedTenantId} />
          </TabsContent>

          <TabsContent value="inspection">
            <InspectionPanel api={api} selectedTenantId={selectedTenantId} />
          </TabsContent>

          <TabsContent value="qualification">
            <QualificationPanel api={api} selectedTenantId={selectedTenantId} />
          </TabsContent>
        </Tabs>
      </main>
    </div>
  );
}

export function HubControlPlaneApp({ apiClient, createWasmClient }: HubControlPlaneAppProps) {
  const api = useMemo(() => apiClient ?? createHubApiClient(), [apiClient]);
  return (
    <ThemeProvider>
      <HubControlPlaneShell api={api} createWasmClient={createWasmClient} />
    </ThemeProvider>
  );
}
