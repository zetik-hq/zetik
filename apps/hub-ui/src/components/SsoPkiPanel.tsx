import { useCallback, useEffect, useState, type FormEvent } from "react";
import { KeyRound, Plus, Shield, Trash2, Users } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import { HubApiError, type HubApiClient } from "../api.js";
import { formatRbacDenialHint } from "../rbac.js";
import {
  ALL_ROLES,
  ALL_SCOPE_TYPES,
  type ByoCaAnchorRecord,
  type HubCaInfo,
  type IdpGroupMappingRecord,
  type LdapTlsMode,
  type Role,
  type ScopeType,
  type SsoProviderRecord,
  type SsoProviderType,
} from "../types.js";

export interface SsoPkiPanelProps {
  api: HubApiClient;
  selectedTenantId: string;
}

export function SsoPkiPanel({ api, selectedTenantId }: SsoPkiPanelProps) {
  const [providers, setProviders] = useState<SsoProviderRecord[]>([]);
  const [selectedProviderId, setSelectedProviderId] = useState("");
  const [mappings, setMappings] = useState<IdpGroupMappingRecord[]>([]);
  const [hubCa, setHubCa] = useState<HubCaInfo | null>(null);
  const [byoCas, setByoCas] = useState<ByoCaAnchorRecord[]>([]);

  const [providerType, setProviderType] = useState<SsoProviderType>("OIDC");
  const [slug, setSlug] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [clientSecret, setClientSecret] = useState("");

  // OIDC fields
  const [oidcIssuer, setOidcIssuer] = useState("https://idp.factory.internal");
  const [oidcClientId, setOidcClientId] = useState("zetik-hub");
  const [oidcDiscoveryUrl, setOidcDiscoveryUrl] = useState(
    "https://idp.factory.internal/.well-known/openid-configuration",
  );
  const [oidcRedirectUri, setOidcRedirectUri] = useState(
    "https://hub.factory.internal/auth/oidc/callback",
  );
  const [oidcGroupsClaim, setOidcGroupsClaim] = useState("groups");

  // SAML 2.0 fields
  const [samlSpEntityId, setSamlSpEntityId] = useState("urn:zetik:hub:sp");
  const [samlAcsUrl, setSamlAcsUrl] = useState(
    "https://hub.factory.internal/api/v1/auth/sso/saml/acs",
  );
  const [samlIdpEntityId, setSamlIdpEntityId] = useState("urn:corp:idp:saml2");
  const [samlIdpSsoUrl, setSamlIdpSsoUrl] = useState(
    "https://idp.factory.internal/saml/sso",
  );
  const [samlCertPem, setSamlCertPem] = useState("");
  const [samlGroupsAttr, setSamlGroupsAttr] = useState("groups");

  // LDAP / AD fields
  const [ldapHost, setLdapHost] = useState("ad.factory.internal");
  const [ldapPort, setLdapPort] = useState("636");
  const [ldapTlsMode, setLdapTlsMode] = useState<LdapTlsMode>("LDAPS");
  const [ldapBaseDn, setLdapBaseDn] = useState("dc=factory,dc=internal");
  const [ldapUserDnTemplate, setLdapUserDnTemplate] = useState(
    "uid={username},ou=users,dc=factory,dc=internal",
  );
  const [ldapCaPem, setLdapCaPem] = useState("");

  // Group mapping fields
  const [idpGroup, setIdpGroup] = useState("");
  const [mapRole, setMapRole] = useState<Role>("QUALITY_APPROVER");
  const [mapScopeType, setMapScopeType] = useState<ScopeType>("TENANT");
  const [mapScopeId, setMapScopeId] = useState("");

  // BYO-CA fields
  const [byoName, setByoName] = useState("");
  const [byoPem, setByoPem] = useState("");

  const [feedback, setFeedback] = useState<{ kind: "ok" | "error"; text: string } | null>(
    null,
  );

  const loadAll = useCallback(async () => {
    try {
      setHubCa(await api.getHubCa());
    } catch {
      setHubCa(null);
    }
    try {
      setByoCas(await api.listByoCaAnchors());
    } catch {
      setByoCas([]);
    }
    if (!selectedTenantId) {
      setProviders([]);
      setSelectedProviderId("");
      setMappings([]);
      return;
    }
    try {
      const list = await api.listSsoProviders(selectedTenantId);
      setProviders(list);
      if (list.length > 0 && !list.some((p) => p.id === selectedProviderId)) {
        setSelectedProviderId(list[0]?.id ?? "");
      } else if (list.length === 0) {
        setSelectedProviderId("");
        setMappings([]);
      }
    } catch {
      setProviders([]);
    }
  }, [api, selectedTenantId, selectedProviderId]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  useEffect(() => {
    if (mapScopeType === "GLOBAL") {
      setMapScopeId("*");
    } else if (mapScopeType === "TENANT" && selectedTenantId) {
      setMapScopeId(selectedTenantId);
    }
  }, [mapScopeType, selectedTenantId]);

  useEffect(() => {
    if (!selectedProviderId) {
      setMappings([]);
      return;
    }
    void (async () => {
      try {
        setMappings(await api.listIdpGroupMappings(selectedProviderId));
      } catch {
        setMappings([]);
      }
    })();
  }, [api, selectedProviderId]);

  async function handleCreateProvider(e: FormEvent) {
    e.preventDefault();
    if (!selectedTenantId) return;
    setFeedback(null);
    try {
      const created = await api.createSsoProvider(selectedTenantId, {
        slug: slug.trim(),
        display_name: displayName.trim(),
        provider_type: providerType,
        enabled: true,
        client_secret: clientSecret.trim() || undefined,
        oidc:
          providerType === "OIDC"
            ? {
                issuer: oidcIssuer.trim(),
                client_id: oidcClientId.trim(),
                discovery_url: oidcDiscoveryUrl.trim() || null,
                redirect_uri: oidcRedirectUri.trim(),
                scopes: ["openid", "profile", "email", "groups"],
                groups_claim: oidcGroupsClaim.trim() || "groups",
              }
            : undefined,
        saml2:
          providerType === "SAML2"
            ? {
                sp_entity_id: samlSpEntityId.trim(),
                acs_url: samlAcsUrl.trim(),
                idp_entity_id: samlIdpEntityId.trim(),
                idp_sso_url: samlIdpSsoUrl.trim(),
                idp_certificates_pem: [samlCertPem.trim()],
                groups_attribute: samlGroupsAttr.trim() || "groups",
                allow_idp_initiated: false,
              }
            : undefined,
        ldap:
          providerType === "LDAP"
            ? {
                host: ldapHost.trim(),
                port: Number.parseInt(ldapPort, 10) || 636,
                tls_mode: ldapTlsMode,
                ca_pem: ldapCaPem.trim(),
                base_dn: ldapBaseDn.trim(),
                user_dn_template: ldapUserDnTemplate.trim() || null,
                user_search_filter: "(uid={username})",
                group_search_filter:
                  "(|(member={user_dn})(uniqueMember={user_dn})(memberUid={username}))",
                group_name_attribute: "cn",
                email_attribute: "mail",
                display_name_attribute: "displayName",
              }
            : undefined,
      });
      setSlug("");
      setDisplayName("");
      setClientSecret("");
      await loadAll();
      setSelectedProviderId(created.id);
      setFeedback({
        kind: "ok",
        text: `SSO provider "${created.display_name}" (${created.provider_type}) configured.`,
      });
    } catch (err) {
      setFeedback({
        kind: "error",
        text:
          err instanceof HubApiError && err.status === 403
            ? formatRbacDenialHint("ManageRbac", err.message)
            : err instanceof Error
              ? err.message
              : "Failed to configure SSO provider.",
      });
    }
  }

  async function handleDeleteProvider(id: string) {
    setFeedback(null);
    try {
      await api.deleteSsoProvider(id);
      await loadAll();
      setFeedback({ kind: "ok", text: "SSO provider deleted." });
    } catch (err) {
      setFeedback({
        kind: "error",
        text: err instanceof Error ? err.message : "Failed to delete SSO provider.",
      });
    }
  }

  async function handleAddMapping(e: FormEvent) {
    e.preventDefault();
    if (!selectedProviderId || !idpGroup.trim() || !mapScopeId.trim()) return;
    setFeedback(null);
    try {
      await api.createIdpGroupMapping(
        selectedProviderId,
        idpGroup.trim(),
        mapRole,
        mapScopeType,
        mapScopeId.trim(),
      );
      setIdpGroup("");
      setMappings(await api.listIdpGroupMappings(selectedProviderId));
      setFeedback({ kind: "ok", text: "IdP group-to-RBAC mapping saved." });
    } catch (err) {
      setFeedback({
        kind: "error",
        text: err instanceof Error ? err.message : "Failed to create group mapping.",
      });
    }
  }

  async function handleDeleteMapping(id: string) {
    setFeedback(null);
    try {
      await api.deleteIdpGroupMapping(id);
      setMappings(await api.listIdpGroupMappings(selectedProviderId));
      setFeedback({ kind: "ok", text: "IdP group mapping deleted." });
    } catch (err) {
      setFeedback({
        kind: "error",
        text: err instanceof Error ? err.message : "Failed to delete mapping.",
      });
    }
  }

  async function handleAddByoCa(e: FormEvent) {
    e.preventDefault();
    setFeedback(null);
    try {
      const added = await api.addByoCaAnchor(byoName.trim(), byoPem.trim());
      setByoName("");
      setByoPem("");
      setByoCas(await api.listByoCaAnchors());
      setFeedback({
        kind: "ok",
        text: `BYO-CA trust anchor "${added.name}" added (${added.fingerprint_sha256.slice(0, 16)}...).`,
      });
    } catch (err) {
      setFeedback({
        kind: "error",
        text:
          err instanceof HubApiError && err.status === 403
            ? formatRbacDenialHint("ManageTenants", err.message)
            : err instanceof Error
              ? err.message
              : "Failed to add BYO-CA trust anchor.",
      });
    }
  }

  async function handleDeleteByoCa(id: string) {
    setFeedback(null);
    try {
      await api.deleteByoCaAnchor(id);
      setByoCas(await api.listByoCaAnchors());
      setFeedback({ kind: "ok", text: "BYO-CA trust anchor removed." });
    } catch (err) {
      setFeedback({
        kind: "error",
        text: err instanceof Error ? err.message : "Failed to remove BYO-CA anchor.",
      });
    }
  }

  return (
    <div className="space-y-6">
      {feedback && (
        <div
          role="alert"
          className={
            feedback.kind === "ok"
              ? "rounded-[var(--radius-inner)] border border-[#10b981]/40 bg-[#10b981]/10 px-4 py-3 text-sm text-[#047857] dark:text-[#34d399]"
              : "rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-4 py-3 text-sm text-[#b91c1c] dark:text-[#f87171]"
          }
        >
          {feedback.text}
        </div>
      )}

      <div className="grid gap-6 lg:grid-cols-2">
        <SurfaceCard elevation={1} className="space-y-4">
          <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
            <KeyRound className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            Configure Enterprise SSO Provider
          </h2>

          <form onSubmit={handleCreateProvider} className="space-y-3">
            <div className="grid gap-2 sm:grid-cols-3">
              <select
                aria-label="SSO Provider Type"
                value={providerType}
                onChange={(e) => setProviderType(e.target.value as SsoProviderType)}
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
              >
                <option value="OIDC">OIDC (PKCE + JWKS)</option>
                <option value="SAML2">SAML 2.0 (XML-DSig)</option>
                <option value="LDAP">LDAP / AD (LDAPS)</option>
              </select>
              <input
                type="text"
                value={slug}
                onChange={(e) => setSlug(e.target.value)}
                placeholder="Provider slug"
                aria-label="SSO Provider Slug"
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
                required
              />
              <input
                type="text"
                value={displayName}
                onChange={(e) => setDisplayName(e.target.value)}
                placeholder="Display name"
                aria-label="SSO Provider Display Name"
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
                required
              />
            </div>

            {providerType === "OIDC" && (
              <div className="grid gap-2 sm:grid-cols-2">
                <input
                  type="text"
                  value={oidcIssuer}
                  onChange={(e) => setOidcIssuer(e.target.value)}
                  placeholder="OIDC Issuer URL"
                  aria-label="OIDC Issuer"
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                  required
                />
                <input
                  type="text"
                  value={oidcClientId}
                  onChange={(e) => setOidcClientId(e.target.value)}
                  placeholder="OIDC Client ID"
                  aria-label="OIDC Client ID"
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                  required
                />
                <input
                  type="text"
                  value={oidcDiscoveryUrl}
                  onChange={(e) => setOidcDiscoveryUrl(e.target.value)}
                  placeholder="Discovery URL"
                  aria-label="OIDC Discovery URL"
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                />
                <input
                  type="text"
                  value={oidcRedirectUri}
                  onChange={(e) => setOidcRedirectUri(e.target.value)}
                  placeholder="Redirect URI"
                  aria-label="OIDC Redirect URI"
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                  required
                />
                <input
                  type="text"
                  value={oidcGroupsClaim}
                  onChange={(e) => setOidcGroupsClaim(e.target.value)}
                  placeholder="Groups Claim"
                  aria-label="OIDC Groups Claim"
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                />
                <input
                  type="password"
                  value={clientSecret}
                  onChange={(e) => setClientSecret(e.target.value)}
                  placeholder="Client Secret (optional)"
                  aria-label="SSO Client Secret"
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                />
              </div>
            )}

            {providerType === "SAML2" && (
              <div className="space-y-2">
                <div className="grid gap-2 sm:grid-cols-2">
                  <input
                    type="text"
                    value={samlSpEntityId}
                    onChange={(e) => setSamlSpEntityId(e.target.value)}
                    placeholder="SP EntityID"
                    aria-label="SAML SP EntityID"
                    className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                    required
                  />
                  <input
                    type="text"
                    value={samlAcsUrl}
                    onChange={(e) => setSamlAcsUrl(e.target.value)}
                    placeholder="ACS URL"
                    aria-label="SAML ACS URL"
                    className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                    required
                  />
                  <input
                    type="text"
                    value={samlIdpEntityId}
                    onChange={(e) => setSamlIdpEntityId(e.target.value)}
                    placeholder="IdP EntityID"
                    aria-label="SAML IdP EntityID"
                    className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                    required
                  />
                  <input
                    type="text"
                    value={samlIdpSsoUrl}
                    onChange={(e) => setSamlIdpSsoUrl(e.target.value)}
                    placeholder="IdP SSO URL"
                    aria-label="SAML IdP SSO URL"
                    className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                    required
                  />
                </div>
                <input
                  type="text"
                  value={samlGroupsAttr}
                  onChange={(e) => setSamlGroupsAttr(e.target.value)}
                  placeholder="Groups Attribute"
                  aria-label="SAML Groups Attribute"
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                />
                <textarea
                  rows={3}
                  value={samlCertPem}
                  onChange={(e) => setSamlCertPem(e.target.value)}
                  placeholder="-----BEGIN CERTIFICATE----- (IdP X.509 signing certificate)"
                  aria-label="SAML IdP Certificate PEM"
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2 font-mono text-xs"
                  required
                />
              </div>
            )}

            {providerType === "LDAP" && (
              <div className="space-y-2">
                <div className="grid gap-2 sm:grid-cols-3">
                  <input
                    type="text"
                    value={ldapHost}
                    onChange={(e) => setLdapHost(e.target.value)}
                    placeholder="LDAP Host"
                    aria-label="LDAP Host"
                    className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                    required
                  />
                  <input
                    type="number"
                    value={ldapPort}
                    onChange={(e) => setLdapPort(e.target.value)}
                    placeholder="Port"
                    aria-label="LDAP Port"
                    className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                    required
                  />
                  <select
                    aria-label="LDAP TLS Mode"
                    value={ldapTlsMode}
                    onChange={(e) => setLdapTlsMode(e.target.value as LdapTlsMode)}
                    className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
                  >
                    <option value="LDAPS">LDAPS (Implicit TLS)</option>
                    <option value="START_TLS">START_TLS</option>
                  </select>
                </div>
                <div className="grid gap-2 sm:grid-cols-2">
                  <input
                    type="text"
                    value={ldapBaseDn}
                    onChange={(e) => setLdapBaseDn(e.target.value)}
                    placeholder="Base DN"
                    aria-label="LDAP Base DN"
                    className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                    required
                  />
                  <input
                    type="text"
                    value={ldapUserDnTemplate}
                    onChange={(e) => setLdapUserDnTemplate(e.target.value)}
                    placeholder="User DN Template ({username})"
                    aria-label="LDAP User DN Template"
                    className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                    required
                  />
                </div>
                <textarea
                  rows={3}
                  value={ldapCaPem}
                  onChange={(e) => setLdapCaPem(e.target.value)}
                  placeholder="-----BEGIN CERTIFICATE----- (Directory CA PEM for rustls-pure)"
                  aria-label="LDAP CA PEM"
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2 font-mono text-xs"
                  required
                />
              </div>
            )}

            <Button
              type="submit"
              size="sm"
              variant="primary"
              className="w-full"
              disabled={!selectedTenantId}
            >
              <Plus className="h-3.5 w-3.5" />
              Save SSO Provider
            </Button>
          </form>
        </SurfaceCard>

        <SurfaceCard elevation={1} className="space-y-4">
          <div className="flex items-center justify-between">
            <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
              <Users className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              Configured Providers & IdP Group Mappings
            </h2>
            <Badge variant="neutral">{providers.length} PROVIDERS</Badge>
          </div>

          <div className="space-y-1.5">
            {providers.map((p) => (
              <div
                key={p.id}
                className={`flex items-center justify-between rounded-[var(--radius-control)] border px-3 py-2 text-xs ${
                  p.id === selectedProviderId
                    ? "border-[var(--color-thermal-orange)] bg-[var(--surface-2)]"
                    : "border-[var(--border-subtle)] bg-[var(--surface-0)]"
                }`}
              >
                <button
                  type="button"
                  onClick={() => setSelectedProviderId(p.id)}
                  className="flex items-center gap-2 text-left"
                >
                  <Badge variant="thermal">{p.provider_type}</Badge>
                  <span className="font-medium text-[var(--text-primary)]">
                    {p.display_name}
                  </span>
                  <span className="font-mono text-[var(--text-secondary)]">
                    ({p.slug})
                  </span>
                </button>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  aria-label={`Delete SSO provider ${p.slug}`}
                  onClick={() => handleDeleteProvider(p.id)}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </div>
            ))}
            {providers.length === 0 && (
              <div className="rounded-[var(--radius-control)] border border-dashed border-[var(--border-subtle)] p-4 text-xs text-[var(--text-secondary)]">
                No SSO providers configured for this tenant yet.
              </div>
            )}
          </div>

          {selectedProviderId && (
            <div className="space-y-3 border-t border-[var(--border-subtle)] pt-3">
              <h3 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
                IdP Group -&gt; (Role, Scope) Mappings
              </h3>
              <form onSubmit={handleAddMapping} className="grid gap-2 sm:grid-cols-2">
                <input
                  type="text"
                  value={idpGroup}
                  onChange={(e) => setIdpGroup(e.target.value)}
                  placeholder="IdP group (e.g. cn=qa-approvers)"
                  aria-label="IdP Group Name"
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-xs"
                  required
                />
                <select
                  aria-label="Mapped RBAC Role"
                  value={mapRole}
                  onChange={(e) => setMapRole(e.target.value as Role)}
                  className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
                >
                  {ALL_ROLES.map((r) => (
                    <option key={r} value={r}>
                      {r}
                    </option>
                  ))}
                </select>
                <select
                  aria-label="Mapped Scope Type"
                  value={mapScopeType}
                  onChange={(e) => setMapScopeType(e.target.value as ScopeType)}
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
                    value={mapScopeId}
                    onChange={(e) => setMapScopeId(e.target.value)}
                    placeholder="Scope ID"
                    aria-label="Mapped Scope ID"
                    className="min-w-0 flex-1 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 font-mono text-xs"
                    required
                  />
                  <Button type="submit" size="sm" variant="secondary">
                    Add Mapping
                  </Button>
                </div>
              </form>

              <ul className="space-y-1.5 text-xs">
                {mappings.map((m) => (
                  <li
                    key={m.id}
                    className="flex items-center justify-between rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-1.5"
                  >
                    <span className="font-mono">
                      {m.idp_group} -&gt; <strong>{m.role}</strong> ({m.scope_type}:
                      {m.scope_id})
                    </span>
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      aria-label={`Delete mapping ${m.idp_group}`}
                      onClick={() => handleDeleteMapping(m.id)}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </Button>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </SurfaceCard>
      </div>

      <SurfaceCard elevation={1} className="space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="flex items-center gap-2 text-base font-semibold text-[var(--text-primary)]">
            <Shield className="h-4 w-4 text-[var(--color-thermal-orange)]" />
            Hub Internal CA & BYO-CA Trust Anchors
          </h2>
          {hubCa && (
            <Badge variant="optical">
              INTERNAL CA: {hubCa.algorithm} ({hubCa.ca_fingerprint_sha256.slice(0, 12)}...)
            </Badge>
          )}
        </div>

        <div className="grid gap-4 lg:grid-cols-2">
          <form onSubmit={handleAddByoCa} className="space-y-2">
            <input
              type="text"
              value={byoName}
              onChange={(e) => setByoName(e.target.value)}
              placeholder="Corporate CA label (e.g. Corp Root CA 2026)"
              aria-label="BYO-CA Anchor Name"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
              required
            />
            <textarea
              rows={4}
              value={byoPem}
              onChange={(e) => setByoPem(e.target.value)}
              placeholder="-----BEGIN CERTIFICATE-----"
              aria-label="BYO-CA Certificate PEM"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-2 font-mono text-xs"
              required
            />
            <Button type="submit" size="sm" variant="primary">
              Add BYO-CA Trust Anchor
            </Button>
          </form>

          <div className="space-y-2">
            <h3 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
              Trusted Corporate BYO-CA Anchors ({byoCas.length})
            </h3>
            {byoCas.map((ca) => (
              <div
                key={ca.id}
                className="flex items-center justify-between rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 text-xs"
              >
                <div>
                  <div className="font-medium text-[var(--text-primary)]">
                    {ca.name}
                  </div>
                  <div className="font-mono text-[11px] text-[var(--text-secondary)]">
                    SHA-256: {ca.fingerprint_sha256.slice(0, 24)}...
                  </div>
                </div>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  aria-label={`Delete BYO-CA ${ca.name}`}
                  onClick={() => handleDeleteByoCa(ca.id)}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </div>
            ))}
            {byoCas.length === 0 && (
              <div className="rounded-[var(--radius-control)] border border-dashed border-[var(--border-subtle)] p-4 text-xs text-[var(--text-secondary)]">
                Only the Hub internal Ed25519 CA is active. Add a corporate BYO-CA
                anchor to trust externally issued Edge mTLS certificates.
              </div>
            )}
          </div>
        </div>
      </SurfaceCard>
    </div>
  );
}
