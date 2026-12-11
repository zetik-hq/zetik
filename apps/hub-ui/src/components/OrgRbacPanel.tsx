import { useEffect, useState, type FormEvent } from "react";
import {
  Building2,
  CheckCircle2,
  FileCode2,
  Plus,
  ShieldAlert,
  Trash2,
  UserPlus,
} from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import type { WasmClient } from "@zetik/wasm-client";
import { HubApiError, type HubApiClient } from "../api.js";
import {
  MIN_COMPLIANCE_PIN_CHARS,
  SELF_APPROVAL_HINT,
  transitionAction,
  type FourEyesFeedback,
} from "../four-eyes.js";
import { formatRbacDenialHint, isAuthorized, type ScopeTarget } from "../rbac.js";
import { FourEyesReview, type FourEyesReviewTarget } from "./FourEyesReview.js";
import { MasterFragmentsCard } from "./MasterFragmentsCard.js";
import {
  ALL_ROLES,
  ALL_SCOPE_TYPES,
  type AuthMeResponse,
  type FragmentCommitRecord,
  type FragmentRecord,
  type LifecycleState,
  type LineRecord,
  type RbacAssignmentRecord,
  type Role,
  type ScopeType,
  type SiteRecord,
  type TemplateCommitRecord,
  type TemplateRecord,
  type TenantRecord,
  type UserRecord,
} from "../types.js";

export interface OrgRbacPanelProps {
  api: HubApiClient;
  me: AuthMeResponse;
  tenants: TenantRecord[];
  selectedTenantId: string;
  onSelectTenant: (id: string) => void;
  sites: SiteRecord[];
  selectedSiteId: string;
  onSelectSite: (id: string) => void;
  lines: LineRecord[];
  onHierarchyChanged: () => Promise<void>;
  /** Factory for the Four-Eyes comparator Wasm client; defaults to the Web Worker client. */
  createWasmClient?: (() => WasmClient) | undefined;
}

const LIFECYCLE_BADGE: Record<
  LifecycleState,
  "neutral" | "amber" | "optical" | "safety"
> = {
  DRAFT: "neutral",
  QA_REVIEW: "amber",
  APPROVED_PROD: "optical",
  RETIRED: "safety",
};

export function OrgRbacPanel({
  api,
  me,
  tenants,
  selectedTenantId,
  onSelectTenant,
  sites,
  selectedSiteId,
  onSelectSite,
  lines,
  onHierarchyChanged,
  createWasmClient,
}: OrgRbacPanelProps) {
  const [tenantSlug, setTenantSlug] = useState("");
  const [tenantName, setTenantName] = useState("");
  const [siteSlug, setSiteSlug] = useState("");
  const [siteName, setSiteName] = useState("");
  const [siteTz, setSiteTz] = useState("UTC");
  const [lineSlug, setLineSlug] = useState("");
  const [lineName, setLineName] = useState("");

  const [users, setUsers] = useState<UserRecord[]>([]);
  const [assignments, setAssignments] = useState<RbacAssignmentRecord[]>([]);
  const [newUsername, setNewUsername] = useState("");
  const [newDisplayName, setNewDisplayName] = useState("");
  const [newEmail, setNewEmail] = useState("");
  const [assignUserId, setAssignUserId] = useState("");
  const [assignRole, setAssignRole] = useState<Role>("QUALITY_APPROVER");
  const [assignScopeType, setAssignScopeType] = useState<ScopeType>("TENANT");
  const [assignScopeId, setAssignScopeId] = useState("");
  const [issuedSessionToken, setIssuedSessionToken] = useState<string | null>(null);
  const [compliancePin, setCompliancePin] = useState("");

  const [templates, setTemplates] = useState<TemplateRecord[]>([]);
  const [selectedTemplateId, setSelectedTemplateId] = useState("");
  const [commits, setCommits] = useState<TemplateCommitRecord[]>([]);
  const [tplSlug, setTplSlug] = useState("");
  const [tplName, setTplName] = useState("");
  const [commitMessage, setCommitMessage] = useState("Initial label revision");
  const [irPayload, setIrPayload] = useState('{"schema_version":1,"name":"GS1 Carton"}');

  const [feedback, setFeedback] = useState<FourEyesFeedback | null>(null);
  const [review, setReview] = useState<FourEyesReviewTarget | null>(null);
  const [fragmentsRefreshKey, setFragmentsRefreshKey] = useState(0);

  const canManageRbac = me.assignments.some(
    (a) => a.role === "SUPER_ADMIN" || a.role === "SITE_ADMIN",
  );

  useEffect(() => {
    if (!canManageRbac) {
      setUsers([]);
      setAssignments([]);
      return;
    }
    void (async () => {
      try {
        const [u, a] = await Promise.all([
          api.listUsers(),
          api.listRbacAssignments(),
        ]);
        setUsers(u);
        setAssignments(a);
        if (u.length > 0 && !assignUserId) {
          setAssignUserId(u[0]?.id ?? "");
        }
      } catch {
        // Ignore if scoped user lacks global list access.
      }
    })();
  }, [api, canManageRbac, assignUserId]);

  useEffect(() => {
    if (!selectedTenantId) {
      setTemplates([]);
      setSelectedTemplateId("");
      setCommits([]);
      return;
    }
    void (async () => {
      try {
        const list = await api.listTemplates(selectedTenantId);
        setTemplates(list);
        if (list.length > 0 && !list.some((t) => t.id === selectedTemplateId)) {
          setSelectedTemplateId(list[0]?.id ?? "");
        } else if (list.length === 0) {
          setSelectedTemplateId("");
          setCommits([]);
        }
      } catch {
        setTemplates([]);
      }
    })();
  }, [api, selectedTenantId, selectedTemplateId]);

  useEffect(() => {
    if (!selectedTemplateId) {
      setCommits([]);
      return;
    }
    void (async () => {
      try {
        setCommits(await api.listTemplateCommits(selectedTemplateId));
      } catch {
        setCommits([]);
      }
    })();
  }, [api, selectedTemplateId]);

  useEffect(() => {
    if (assignScopeType === "GLOBAL") {
      setAssignScopeId("*");
    } else if (assignScopeType === "TENANT" && selectedTenantId) {
      setAssignScopeId(selectedTenantId);
    } else if (assignScopeType === "SITE" && selectedSiteId) {
      setAssignScopeId(selectedSiteId);
    } else if (assignScopeType === "LINE" && lines[0]) {
      setAssignScopeId(lines[0].id);
    }
  }, [assignScopeType, selectedTenantId, selectedSiteId, lines]);

  async function handleCreateTenant(e: FormEvent) {
    e.preventDefault();
    setFeedback(null);
    try {
      const created = await api.createTenant(tenantSlug.trim(), tenantName.trim());
      setTenantSlug("");
      setTenantName("");
      await onHierarchyChanged();
      onSelectTenant(created.id);
      setFeedback({ kind: "ok", text: `Tenant "${created.name}" created.` });
    } catch (err) {
      reportActionError(err, "ManageTenants");
    }
  }

  async function handleCreateSite(e: FormEvent) {
    e.preventDefault();
    if (!selectedTenantId) return;
    setFeedback(null);
    try {
      const created = await api.createSite(
        selectedTenantId,
        siteSlug.trim(),
        siteName.trim(),
        siteTz.trim() || "UTC",
      );
      setSiteSlug("");
      setSiteName("");
      await onHierarchyChanged();
      onSelectSite(created.id);
      setFeedback({ kind: "ok", text: `Site "${created.name}" created.` });
    } catch (err) {
      reportActionError(err, "ManageOrg");
    }
  }

  async function handleCreateLine(e: FormEvent) {
    e.preventDefault();
    if (!selectedSiteId) return;
    setFeedback(null);
    try {
      const created = await api.createLine(
        selectedSiteId,
        lineSlug.trim(),
        lineName.trim(),
      );
      setLineSlug("");
      setLineName("");
      await onHierarchyChanged();
      setFeedback({ kind: "ok", text: `Line "${created.name}" created.` });
    } catch (err) {
      reportActionError(err, "ManageOrg");
    }
  }

  async function handleCreateUser(e: FormEvent) {
    e.preventDefault();
    setFeedback(null);
    try {
      const created = await api.createUser(
        newUsername.trim(),
        newDisplayName.trim(),
        newEmail.trim() || undefined,
      );
      setNewUsername("");
      setNewDisplayName("");
      setNewEmail("");
      const refreshed = await api.listUsers();
      setUsers(refreshed);
      setAssignUserId(created.id);
      setFeedback({ kind: "ok", text: `User "${created.username}" created.` });
    } catch (err) {
      reportActionError(err, "ManageRbac");
    }
  }

  async function handleGrantRole(e: FormEvent) {
    e.preventDefault();
    if (!assignUserId || !assignScopeId.trim()) return;
    setFeedback(null);
    try {
      await api.createRbacAssignment(
        assignUserId,
        assignRole,
        assignScopeType,
        assignScopeId.trim(),
      );
      setAssignments(await api.listRbacAssignments());
      setFeedback({
        kind: "ok",
        text: `Granted ${assignRole} on ${assignScopeType}:${assignScopeId.trim()}.`,
      });
    } catch (err) {
      reportActionError(err, "ManageRbac");
    }
  }

  async function handleDeleteAssignment(id: string) {
    setFeedback(null);
    try {
      await api.deleteRbacAssignment(id);
      setAssignments(await api.listRbacAssignments());
      setFeedback({ kind: "ok", text: "RBAC assignment revoked." });
    } catch (err) {
      reportActionError(err, "ManageRbac");
    }
  }

  async function handleSetCompliancePin(e: FormEvent) {
    e.preventDefault();
    if (!assignUserId || compliancePin.length < MIN_COMPLIANCE_PIN_CHARS) return;
    setFeedback(null);
    try {
      await api.setCompliancePin(assignUserId, compliancePin);
      const username = users.find((u) => u.id === assignUserId)?.username ?? assignUserId;
      setFeedback({ kind: "ok", text: `Compliance PIN set for ${username}.` });
    } catch (err) {
      reportActionError(err, "ManageRbac");
    } finally {
      setCompliancePin("");
    }
  }

  async function handleIssueSession(userId: string) {
    setFeedback(null);
    try {
      const session = await api.issueUserSession(userId);
      setIssuedSessionToken(session.token);
      setFeedback({
        kind: "ok",
        text: "Issued short-lived session token for user.",
      });
    } catch (err) {
      reportActionError(err, "ManageRbac");
    }
  }

  async function handleCreateTemplate(e: FormEvent) {
    e.preventDefault();
    if (!selectedTenantId) return;
    setFeedback(null);
    try {
      const created = await api.createTemplate(
        selectedTenantId,
        tplSlug.trim(),
        tplName.trim(),
        selectedSiteId || null,
        null,
      );
      setTplSlug("");
      setTplName("");
      const list = await api.listTemplates(selectedTenantId);
      setTemplates(list);
      setSelectedTemplateId(created.id);
      setFeedback({ kind: "ok", text: `Template "${created.name}" created.` });
    } catch (err) {
      reportActionError(err, "ManageTemplates");
    }
  }

  async function handleCreateCommit(e: FormEvent) {
    e.preventDefault();
    if (!selectedTemplateId) return;
    setFeedback(null);
    try {
      await api.createTemplateCommit(
        selectedTemplateId,
        irPayload,
        commitMessage.trim(),
      );
      setCommits(await api.listTemplateCommits(selectedTemplateId));
      setFeedback({ kind: "ok", text: "Immutable SHA-512 template commit recorded." });
    } catch (err) {
      reportActionError(err, "ManageTemplates");
    }
  }

  /**
   * Client-side Four-Eyes pre-checks, so an ineligible reviewer gets an
   * actionable denial before any step-up prompt. The Hub re-checks both.
   */
  function fourEyesPrecheck(
    authorId: string,
    targetState: LifecycleState,
    scope: ScopeTarget,
  ): FourEyesFeedback | null {
    const action = transitionAction(targetState);
    if (!isAuthorized(me.assignments, action, scope)) {
      return {
        kind: "rbac",
        text: formatRbacDenialHint(action, `principal ${me.username} lacks ${action} on this scope`),
      };
    }
    if (authorId === me.user_id) {
      return { kind: "rbac", text: SELF_APPROVAL_HINT };
    }
    return null;
  }

  async function handleTransitionCommit(commit: TemplateCommitRecord, targetState: LifecycleState) {
    setFeedback(null);
    if (targetState !== "QA_REVIEW") {
      const template = templates.find((t) => t.id === commit.template_id);
      const denial = fourEyesPrecheck(commit.author_id, targetState, {
        tenantId: template?.tenant_id ?? selectedTenantId,
        siteId: template?.site_id ?? null,
        lineId: template?.line_id ?? null,
      });
      if (denial) {
        setReview(null);
        setFeedback(denial);
        return;
      }
      const active = template?.active_commit_id;
      setReview({
        kind: "TEMPLATE_COMMIT",
        ownerId: commit.template_id,
        commitId: commit.id,
        commitLabel: commit.commit_message || commit.id,
        baselineCommitId: active && active !== commit.id ? active : commit.parent_commit_id,
        targetState,
      });
      return;
    }
    try {
      await api.transitionTemplateCommit(commit.id, targetState, `Transition to ${targetState} via hub-ui`);
      await refreshTemplates();
      setFeedback({ kind: "ok", text: `Commit ${commit.id} transitioned to ${targetState}.` });
    } catch (err) {
      reportActionError(err, "ManageTemplates");
    }
  }

  function handleReviewFragment(
    fragment: FragmentRecord,
    commit: FragmentCommitRecord,
    targetState: LifecycleState,
  ) {
    setFeedback(null);
    const denial = fourEyesPrecheck(commit.author_id, targetState, {
      tenantId: fragment.tenant_id,
      siteId: null,
      lineId: null,
    });
    if (denial) {
      setReview(null);
      setFeedback(denial);
      return;
    }
    const active = fragment.active_commit_id;
    setReview({
      kind: "FRAGMENT_COMMIT",
      ownerId: fragment.id,
      commitId: commit.id,
      commitLabel: `${fragment.name} · ${commit.id}`,
      baselineCommitId: active && active !== commit.id ? active : commit.parent_commit_id,
      targetState,
    });
  }

  async function refreshTemplates() {
    if (selectedTemplateId) {
      setCommits(await api.listTemplateCommits(selectedTemplateId));
    }
    setTemplates(await api.listTemplates(selectedTenantId));
  }

  async function handleReviewSigned(result: FourEyesFeedback) {
    const signed = review;
    setReview(null);
    setFeedback(result);
    if (signed?.kind === "FRAGMENT_COMMIT") {
      setFragmentsRefreshKey((k) => k + 1);
    } else {
      try {
        await refreshTemplates();
      } catch {
        // The signature is recorded; a stale list refreshes on the next selection.
      }
    }
  }

  function reportActionError(
    err: unknown,
    action: Parameters<typeof formatRbacDenialHint>[0],
  ) {
    if (err instanceof HubApiError && err.status === 403) {
      setFeedback({
        kind: "rbac",
        text: formatRbacDenialHint(action, err.message),
      });
      return;
    }
    setFeedback({
      kind: "error",
      text: err instanceof Error ? err.message : "Operation failed.",
    });
  }

  const activeTemplate = templates.find((t) => t.id === selectedTemplateId);
  const canApproveActiveTemplate = activeTemplate
    ? isAuthorized(me.assignments, "ApproveTemplate", {
        tenantId: activeTemplate.tenant_id,
        siteId: activeTemplate.site_id,
        lineId: activeTemplate.line_id,
      })
    : false;

  return (
    <div className="space-y-6">
      {feedback && (
        <div
          role="alert"
          data-testid={feedback.kind === "rbac" ? "rbac-denial-banner" : "org-feedback-banner"}
          className={
            feedback.kind === "ok"
              ? "flex items-center gap-2 rounded-[var(--radius-inner)] border border-[#10b981]/40 bg-[#10b981]/10 px-4 py-3 text-sm text-[#047857] dark:text-[#34d399]"
              : feedback.kind === "rbac"
                ? "flex items-start gap-2 rounded-[var(--radius-inner)] border border-[#f59e0b]/50 bg-[#f59e0b]/12 px-4 py-3 text-sm text-[#b45309] dark:text-[#fbbf24]"
                : "flex items-center gap-2 rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-4 py-3 text-sm text-[#b91c1c] dark:text-[#f87171]"
          }
        >
          {feedback.kind === "ok" ? (
            <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" />
          ) : (
            <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" />
          )}
          <span>{feedback.text}</span>
        </div>
      )}

      <div className="grid gap-4 lg:grid-cols-3">
        <SurfaceCard elevation={1} className="space-y-3">
          <div className="flex items-center justify-between">
            <h2 className="flex items-center gap-2 text-sm font-semibold text-[var(--text-primary)]">
              <Building2 className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              Tenants ({tenants.length})
            </h2>
          </div>
          <ul className="space-y-1.5 text-sm">
            {tenants.map((t) => (
              <li key={t.id}>
                <button
                  type="button"
                  onClick={() => onSelectTenant(t.id)}
                  className={`flex w-full items-center justify-between rounded-[var(--radius-control)] border px-3 py-2 text-left transition-colors ${
                    t.id === selectedTenantId
                      ? "border-[var(--color-thermal-orange)] bg-[var(--surface-2)] font-medium"
                      : "border-[var(--border-subtle)] bg-[var(--surface-0)] hover:bg-[var(--surface-2)]"
                  }`}
                >
                  <span>{t.name}</span>
                  <span className="font-mono text-xs text-[var(--text-secondary)]">
                    {t.slug}
                  </span>
                </button>
              </li>
            ))}
          </ul>
          <form onSubmit={handleCreateTenant} className="space-y-2 border-t border-[var(--border-subtle)] pt-3">
            <input
              type="text"
              value={tenantSlug}
              onChange={(e) => setTenantSlug(e.target.value)}
              placeholder="Tenant slug (e.g. acme-pharma)"
              aria-label="New Tenant Slug"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <input
              type="text"
              value={tenantName}
              onChange={(e) => setTenantName(e.target.value)}
              placeholder="Tenant name (e.g. Acme Pharma)"
              aria-label="New Tenant Name"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <Button type="submit" size="sm" variant="primary" className="w-full">
              <Plus className="h-3.5 w-3.5" />
              Create Tenant
            </Button>
          </form>
        </SurfaceCard>

        <SurfaceCard elevation={1} className="space-y-3">
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            Factory Sites ({sites.length})
          </h2>
          <ul className="space-y-1.5 text-sm">
            {sites.map((s) => (
              <li key={s.id}>
                <button
                  type="button"
                  onClick={() => onSelectSite(s.id)}
                  className={`flex w-full items-center justify-between rounded-[var(--radius-control)] border px-3 py-2 text-left transition-colors ${
                    s.id === selectedSiteId
                      ? "border-[var(--color-thermal-orange)] bg-[var(--surface-2)] font-medium"
                      : "border-[var(--border-subtle)] bg-[var(--surface-0)] hover:bg-[var(--surface-2)]"
                  }`}
                >
                  <span>{s.name}</span>
                  <span className="font-mono text-xs text-[var(--text-secondary)]">
                    {s.timezone}
                  </span>
                </button>
              </li>
            ))}
          </ul>
          <form onSubmit={handleCreateSite} className="space-y-2 border-t border-[var(--border-subtle)] pt-3">
            <input
              type="text"
              value={siteSlug}
              onChange={(e) => setSiteSlug(e.target.value)}
              placeholder="Site slug (e.g. lyon-plant)"
              aria-label="New Site Slug"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <input
              type="text"
              value={siteName}
              onChange={(e) => setSiteName(e.target.value)}
              placeholder="Site name (e.g. Lyon Plant)"
              aria-label="New Site Name"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <input
              type="text"
              value={siteTz}
              onChange={(e) => setSiteTz(e.target.value)}
              placeholder="IANA Timezone (e.g. Europe/Paris)"
              aria-label="New Site Timezone"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
            />
            <Button
              type="submit"
              size="sm"
              variant="primary"
              className="w-full"
              disabled={!selectedTenantId}
            >
              <Plus className="h-3.5 w-3.5" />
              Add Site
            </Button>
          </form>
        </SurfaceCard>

        <SurfaceCard elevation={1} className="space-y-3">
          <h2 className="text-sm font-semibold text-[var(--text-primary)]">
            Production Lines ({lines.length})
          </h2>
          <ul className="space-y-1.5 text-sm">
            {lines.map((l) => (
              <li
                key={l.id}
                className="flex items-center justify-between rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2"
              >
                <span>{l.name}</span>
                <span className="font-mono text-xs text-[var(--text-secondary)]">
                  {l.slug}
                </span>
              </li>
            ))}
          </ul>
          <form onSubmit={handleCreateLine} className="space-y-2 border-t border-[var(--border-subtle)] pt-3">
            <input
              type="text"
              value={lineSlug}
              onChange={(e) => setLineSlug(e.target.value)}
              placeholder="Line slug (e.g. packaging-01)"
              aria-label="New Line Slug"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <input
              type="text"
              value={lineName}
              onChange={(e) => setLineName(e.target.value)}
              placeholder="Line name (e.g. Packaging Line 01)"
              aria-label="New Line Name"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <Button
              type="submit"
              size="sm"
              variant="primary"
              className="w-full"
              disabled={!selectedSiteId}
            >
              <Plus className="h-3.5 w-3.5" />
              Add Line
            </Button>
          </form>
        </SurfaceCard>
      </div>

      <div className="grid gap-6 lg:grid-cols-2">
        <SurfaceCard elevation={1} className="space-y-4">
          <div className="flex items-center justify-between">
            <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
              <UserPlus className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              Users & 7-Role RBAC Assignments
            </h2>
            <Badge variant="neutral">{assignments.length} GRANTS</Badge>
          </div>

          <form onSubmit={handleCreateUser} className="grid gap-2 sm:grid-cols-3">
            <input
              type="text"
              value={newUsername}
              onChange={(e) => setNewUsername(e.target.value)}
              placeholder="Username"
              aria-label="New User Username"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <input
              type="text"
              value={newDisplayName}
              onChange={(e) => setNewDisplayName(e.target.value)}
              placeholder="Display name"
              aria-label="New User Display Name"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <div className="flex gap-2">
              <input
                type="email"
                value={newEmail}
                onChange={(e) => setNewEmail(e.target.value)}
                placeholder="Email (optional)"
                aria-label="New User Email"
                className="min-w-0 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              />
              <Button type="submit" size="sm" variant="secondary">
                Create User
              </Button>
            </div>
          </form>

          <form onSubmit={handleGrantRole} className="grid gap-2 border-t border-[var(--border-subtle)] pt-3 sm:grid-cols-2">
            <select
              aria-label="RBAC User"
              value={assignUserId}
              onChange={(e) => setAssignUserId(e.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
            >
              {users.map((u) => (
                <option key={u.id} value={u.id}>
                  {u.username} ({u.display_name})
                </option>
              ))}
            </select>
            <select
              aria-label="RBAC Role"
              value={assignRole}
              onChange={(e) => setAssignRole(e.target.value as Role)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            >
              {ALL_ROLES.map((r) => (
                <option key={r} value={r}>
                  {r}
                </option>
              ))}
            </select>
            <select
              aria-label="RBAC Scope Type"
              value={assignScopeType}
              onChange={(e) => setAssignScopeType(e.target.value as ScopeType)}
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
            >
              {ALL_SCOPE_TYPES.map((s) => (
                <option key={s} value={s}>
                  {s}
                </option>
              ))}
            </select>
            <div className="flex gap-2">
              <input
                type="text"
                value={assignScopeId}
                onChange={(e) => setAssignScopeId(e.target.value)}
                placeholder="Scope ID (* or UUID)"
                aria-label="RBAC Scope ID"
                className="min-w-0 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
                required
              />
              <Button type="submit" size="sm" variant="primary" disabled={!assignUserId}>
                Grant Role
              </Button>
            </div>
          </form>

          <form onSubmit={handleSetCompliancePin} className="flex gap-2 border-t border-[var(--border-subtle)] pt-3">
            <input
              type="password"
              autoComplete="new-password"
              value={compliancePin}
              onChange={(e) => setCompliancePin(e.target.value)}
              placeholder={`Compliance PIN (min ${MIN_COMPLIANCE_PIN_CHARS} chars) for selected user`}
              aria-label="Compliance PIN"
              className="min-w-0 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
            />
            <Button
              type="submit"
              size="sm"
              variant="secondary"
              disabled={!assignUserId || compliancePin.length < MIN_COMPLIANCE_PIN_CHARS}
            >
              Set Compliance PIN
            </Button>
          </form>

          {issuedSessionToken && (
            <div className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2.5 text-xs">
              <div className="font-semibold text-[var(--text-primary)]">
                Issued User Session Token:
              </div>
              <code
                data-testid="issued-user-session-token"
                className="mt-1 block break-all font-mono text-[var(--text-secondary)]"
              >
                {issuedSessionToken}
              </code>
            </div>
          )}

          <div className="max-h-56 overflow-y-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)]">
            <table className="w-full text-left text-xs">
              <thead className="bg-[var(--surface-2)] text-[var(--text-secondary)]">
                <tr>
                  <th className="px-3 py-2">User</th>
                  <th className="px-3 py-2">Role</th>
                  <th className="px-3 py-2">Scope</th>
                  <th className="px-3 py-2 text-right">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--border-subtle)]">
                {assignments.map((a) => {
                  const user = users.find((u) => u.id === a.user_id);
                  return (
                    <tr key={a.id}>
                      <td className="px-3 py-2 font-medium">
                        {user ? user.username : a.user_id}
                      </td>
                      <td className="px-3 py-2">
                        <Badge variant={a.role === "QUALITY_APPROVER" ? "optical" : "neutral"}>
                          {a.role}
                        </Badge>
                      </td>
                      <td className="px-3 py-2 font-mono text-[var(--text-secondary)]">
                        {a.scope_type}:{a.scope_id}
                      </td>
                      <td className="px-3 py-2 text-right">
                        <div className="inline-flex items-center gap-1">
                          {user && !user.is_break_glass && (
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              onClick={() => handleIssueSession(user.id)}
                            >
                              Mint Token
                            </Button>
                          )}
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            aria-label={`Revoke assignment ${a.id}`}
                            onClick={() => handleDeleteAssignment(a.id)}
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </Button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </SurfaceCard>

        <SurfaceCard elevation={1} className="space-y-4">
          <div className="flex items-center justify-between">
            <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
              <FileCode2 className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              Template Lifecycle & QA Approval
            </h2>
            <Badge variant={canApproveActiveTemplate ? "optical" : "amber"}>
              {canApproveActiveTemplate ? "QUALITY_APPROVER" : "APPROVAL RESTRICTED"}
            </Badge>
          </div>

          <form onSubmit={handleCreateTemplate} className="grid gap-2 sm:grid-cols-3">
            <input
              type="text"
              value={tplSlug}
              onChange={(e) => setTplSlug(e.target.value)}
              placeholder="Template slug"
              aria-label="New Template Slug"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <input
              type="text"
              value={tplName}
              onChange={(e) => setTplName(e.target.value)}
              placeholder="Template name"
              aria-label="New Template Name"
              className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <Button type="submit" size="sm" variant="primary" disabled={!selectedTenantId}>
              Create Template
            </Button>
          </form>

          {templates.length > 0 && (
            <div className="space-y-3">
              <select
                aria-label="Select Template"
                value={selectedTemplateId}
                onChange={(e) => setSelectedTemplateId(e.target.value)}
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-1.5 text-sm"
              >
                {templates.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name} ({t.slug}) — {t.lifecycle_state}
                  </option>
                ))}
              </select>

              <form onSubmit={handleCreateCommit} className="space-y-2">
                <input
                  type="text"
                  value={commitMessage}
                  onChange={(e) => setCommitMessage(e.target.value)}
                  placeholder="Commit message"
                  aria-label="Template Commit Message"
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
                />
                <div className="flex gap-2">
                  <input
                    type="text"
                    value={irPayload}
                    onChange={(e) => setIrPayload(e.target.value)}
                    aria-label="Template IR Payload"
                    className="min-w-0 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
                    required
                  />
                  <Button type="submit" size="sm" variant="secondary">
                    Record Commit
                  </Button>
                </div>
              </form>

              <div className="space-y-2">
                {commits.map((c) => (
                  <div
                    key={c.id}
                    className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 text-xs"
                  >
                    <div className="space-y-0.5">
                      <div className="flex items-center gap-2">
                        <Badge variant={LIFECYCLE_BADGE[c.lifecycle_state]}>
                          {c.lifecycle_state}
                        </Badge>
                        <span className="font-medium text-[var(--text-primary)]">
                          {c.commit_message || c.id}
                        </span>
                      </div>
                      <div className="font-mono text-[11px] text-[var(--text-secondary)]">
                        SHA-512: {c.content_hash_hex.slice(0, 24)}...
                      </div>
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {c.lifecycle_state === "DRAFT" && (
                        <Button
                          type="button"
                          size="sm"
                          variant="secondary"
                          onClick={() => void handleTransitionCommit(c, "QA_REVIEW")}
                        >
                          Submit QA_REVIEW
                        </Button>
                      )}
                      {c.lifecycle_state === "QA_REVIEW" && (
                        <>
                          <Button
                            type="button"
                            size="sm"
                            variant="primary"
                            onClick={() => void handleTransitionCommit(c, "APPROVED_PROD")}
                          >
                            Approve (APPROVED_PROD)
                          </Button>
                          <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            onClick={() => void handleTransitionCommit(c, "DRAFT")}
                          >
                            Reject to DRAFT
                          </Button>
                        </>
                      )}
                      {c.lifecycle_state === "APPROVED_PROD" && (
                        <Button
                          type="button"
                          size="sm"
                          variant="danger"
                          onClick={() => void handleTransitionCommit(c, "RETIRED")}
                        >
                          Retire
                        </Button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}

          {/* Four-Eyes mount point: the Wasm comparator loads only when a review opens. */}
          <div
            data-testid="four-eyes-comparator-slot"
            className="rounded-[var(--radius-control)] border border-dashed border-[var(--border-strong)] bg-[var(--surface-0)] p-3 text-xs text-[var(--text-secondary)]"
          >
            {review ? (
              <FourEyesReview
                api={api}
                target={review}
                createWasmClient={createWasmClient}
                onCancel={() => setReview(null)}
                onSigned={(result) => void handleReviewSigned(result)}
                onFeedback={setFeedback}
              />
            ) : (
              <>
                <div className="font-semibold text-[var(--text-primary)]">Four-Eyes Visual Review</div>
                <p className="mt-1">
                  Approve, reject, or retire a template or Master Fragment commit to open the side-by-side
                  Wasm comparator and sign the transition (21 CFR Part 11).
                </p>
              </>
            )}
          </div>
        </SurfaceCard>
      </div>

      {selectedTenantId && (
        <MasterFragmentsCard
          api={api}
          tenantId={selectedTenantId}
          draftTemplateCommits={commits.filter((c) => c.lifecycle_state === "DRAFT")}
          refreshKey={fragmentsRefreshKey}
          onReview={handleReviewFragment}
          onFeedback={setFeedback}
          onDependencyAttached={() => setFragmentsRefreshKey((k) => k + 1)}
        />
      )}
    </div>
  );
}
