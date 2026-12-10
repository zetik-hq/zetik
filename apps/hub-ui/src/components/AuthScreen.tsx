import { useState, type FormEvent } from "react";
import { KeyRound, Lock, ShieldCheck, Users } from "lucide-react";
import { Badge, Button, SurfaceCard } from "@zetik/ui";
import { HubApiError, type HubApiClient } from "../api.js";
import type {
  OidcAuthorizeResponse,
  PublicAuthDiscoveryResponse,
  PublicSsoProviderSummary,
  SamlAuthnInitResponse,
} from "../types.js";

export interface AuthScreenProps {
  api: HubApiClient;
  discovery: PublicAuthDiscoveryResponse;
  onAuthenticated: (token: string) => Promise<void>;
  onDiscoveryRefresh: () => Promise<void>;
}

export function AuthScreen({
  api,
  discovery,
  onAuthenticated,
  onDiscoveryRefresh,
}: AuthScreenProps) {
  const [mode, setMode] = useState<"bootstrap" | "break-glass" | "token">(
    discovery.break_glass_bootstrapped ? "break-glass" : "bootstrap",
  );
  const [username, setUsername] = useState("hub-admin");
  const [password, setPassword] = useState("");
  const [bearerToken, setBearerToken] = useState("");
  const [selectedSsoId, setSelectedSsoId] = useState<string>(
    discovery.providers[0]?.id ?? "",
  );
  const [ldapUsername, setLdapUsername] = useState("");
  const [ldapPassword, setLdapPassword] = useState("");
  const [oidcState, setOidcState] = useState<OidcAuthorizeResponse | null>(null);
  const [oidcCode, setOidcCode] = useState("");
  const [samlInit, setSamlInit] = useState<SamlAuthnInitResponse | null>(null);
  const [samlResponseB64, setSamlResponseB64] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const selectedProvider: PublicSsoProviderSummary | undefined =
    discovery.providers.find((p) => p.id === selectedSsoId) ??
    discovery.providers[0];

  async function handleBreakGlassSubmit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      if (mode === "bootstrap") {
        await api.bootstrapBreakGlass(username.trim(), password);
        await onDiscoveryRefresh();
        const session = await api.loginBreakGlass(username.trim(), password);
        await onAuthenticated(session.token);
      } else if (mode === "break-glass") {
        const session = await api.loginBreakGlass(username.trim(), password);
        await onAuthenticated(session.token);
      } else {
        const trimmed = bearerToken.trim();
        if (!trimmed) {
          setError("Enter a valid Bearer session token.");
          return;
        }
        await onAuthenticated(trimmed);
      }
    } catch (err) {
      setError(
        err instanceof HubApiError
          ? err.message
          : err instanceof Error
            ? err.message
            : "Authentication failed.",
      );
    } finally {
      setBusy(false);
    }
  }

  async function handleStartOidc(provider: PublicSsoProviderSummary) {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      const resp = await api.beginOidcAuthorize(provider.id);
      setOidcState(resp);
      setNotice(
        `OIDC PKCE authorization request generated for ${provider.display_name}. Complete IdP callback with the authorization code.`,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to start OIDC flow.");
    } finally {
      setBusy(false);
    }
  }

  async function handleCompleteOidc(provider: PublicSsoProviderSummary) {
    if (!oidcState || !oidcCode.trim()) return;
    setError(null);
    setBusy(true);
    try {
      const res = await api.completeOidcCallback(
        provider.id,
        oidcCode.trim(),
        oidcState.state,
      );
      await onAuthenticated(res.session.token);
    } catch (err) {
      setError(err instanceof Error ? err.message : "OIDC callback failed.");
    } finally {
      setBusy(false);
    }
  }

  async function handleStartSaml(provider: PublicSsoProviderSummary) {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      const resp = await api.beginSamlAuthorize(provider.id);
      setSamlInit(resp);
      setNotice(
        `SAML 2.0 AuthnRequest ${resp.request_id} initialized for ${provider.display_name}. Submit Base64 SAMLResponse to ACS.`,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to start SAML flow.");
    } finally {
      setBusy(false);
    }
  }

  async function handleCompleteSaml(provider: PublicSsoProviderSummary) {
    if (!samlResponseB64.trim()) return;
    setError(null);
    setBusy(true);
    try {
      const res = await api.completeSamlAcs(
        provider.id,
        samlResponseB64.trim(),
        samlInit?.relay_state ?? undefined,
      );
      await onAuthenticated(res.session.token);
    } catch (err) {
      setError(err instanceof Error ? err.message : "SAML ACS verification failed.");
    } finally {
      setBusy(false);
    }
  }

  async function handleLdapSubmit(
    e: FormEvent,
    provider: PublicSsoProviderSummary,
  ) {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      const res = await api.loginLdap(
        provider.id,
        ldapUsername.trim(),
        ldapPassword,
      );
      await onAuthenticated(res.session.token);
    } catch (err) {
      setError(err instanceof Error ? err.message : "LDAP bind failed.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="mx-auto flex min-h-[calc(100vh-4rem)] max-w-4xl flex-col justify-center gap-6 px-4 py-10">
      <div className="space-y-2 text-center">
        <div className="inline-flex items-center gap-2">
          <Badge variant="thermal">ENTERPRISE CONTROL PLANE</Badge>
          <Badge variant="optical">AIR-GAPPED</Badge>
        </div>
        <h1 className="text-2xl font-semibold tracking-tight text-[var(--text-primary)]">
          Zetik Hub — Multi-Site Control Plane
        </h1>
        <p className="text-sm text-[var(--text-secondary)]">
          Sign in with an Enterprise SSO provider (OIDC, SAML 2.0, LDAP/AD) or the
          audited local break-glass administrator account.
        </p>
      </div>

      {error && (
        <div
          role="alert"
          className="rounded-[var(--radius-inner)] border border-[#ef4444]/40 bg-[#ef4444]/10 px-4 py-3 text-sm text-[#b91c1c] dark:text-[#f87171]"
        >
          {error}
        </div>
      )}

      {notice && (
        <div
          role="status"
          className="rounded-[var(--radius-inner)] border border-[#10b981]/40 bg-[#10b981]/10 px-4 py-3 text-sm text-[#047857] dark:text-[#34d399]"
        >
          {notice}
        </div>
      )}

      <div className="grid gap-6 md:grid-cols-2">
        <SurfaceCard elevation={1} className="space-y-4">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Lock className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              <h2 className="text-base font-semibold text-[var(--text-primary)]">
                Local Break-Glass & Session Auth
              </h2>
            </div>
            <Badge variant={discovery.break_glass_bootstrapped ? "optical" : "amber"}>
              {discovery.break_glass_bootstrapped ? "BOOTSTRAPPED" : "SETUP REQUIRED"}
            </Badge>
          </div>

          <div className="flex flex-wrap gap-2">
            {!discovery.break_glass_bootstrapped && (
              <Button
                type="button"
                size="sm"
                variant={mode === "bootstrap" ? "primary" : "secondary"}
                onClick={() => setMode("bootstrap")}
              >
                Bootstrap Admin
              </Button>
            )}
            <Button
              type="button"
              size="sm"
              variant={mode === "break-glass" ? "primary" : "secondary"}
              onClick={() => setMode("break-glass")}
            >
              Break-Glass Login
            </Button>
            <Button
              type="button"
              size="sm"
              variant={mode === "token" ? "primary" : "secondary"}
              onClick={() => setMode("token")}
            >
              Session Token
            </Button>
          </div>

          <form onSubmit={handleBreakGlassSubmit} className="space-y-3">
            {mode === "token" ? (
              <label className="block space-y-1 text-xs font-medium text-[var(--text-secondary)]">
                Bearer Session Token
                <input
                  type="password"
                  value={bearerToken}
                  onChange={(e) => setBearerToken(e.target.value)}
                  placeholder="Paste issued user session token"
                  aria-label="Bearer Session Token"
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 font-mono text-sm text-[var(--text-primary)]"
                  required
                />
              </label>
            ) : (
              <>
                <label className="block space-y-1 text-xs font-medium text-[var(--text-secondary)]">
                  Administrator Username
                  <input
                    type="text"
                    value={username}
                    onChange={(e) => setUsername(e.target.value)}
                    aria-label="Administrator Username"
                    className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 text-sm text-[var(--text-primary)]"
                    required
                  />
                </label>
                <label className="block space-y-1 text-xs font-medium text-[var(--text-secondary)]">
                  Password (minimum 12 characters)
                  <input
                    type="password"
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    aria-label="Administrator Password"
                    className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 text-sm text-[var(--text-primary)]"
                    required
                  />
                </label>
              </>
            )}

            <Button
              type="submit"
              variant="primary"
              className="w-full"
              disabled={busy}
            >
              <KeyRound className="h-4 w-4" />
              {mode === "bootstrap"
                ? "Bootstrap & Sign In"
                : mode === "break-glass"
                  ? "Sign In (Audited Break-Glass)"
                  : "Sign In with Session Token"}
            </Button>
          </form>
        </SurfaceCard>

        <SurfaceCard elevation={1} className="space-y-4">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Users className="h-4 w-4 text-[var(--color-thermal-orange)]" />
              <h2 className="text-base font-semibold text-[var(--text-primary)]">
                Enterprise SSO (OIDC / SAML 2.0 / LDAP)
              </h2>
            </div>
            <Badge variant="neutral">{discovery.providers.length} CONFIGURED</Badge>
          </div>

          {discovery.providers.length === 0 ? (
            <div className="rounded-[var(--radius-inner)] border border-dashed border-[var(--border-subtle)] p-4 text-sm text-[var(--text-secondary)]">
              No Enterprise SSO providers are enabled yet. Sign in with the local
              break-glass account and configure OIDC, SAML 2.0, or LDAP/AD under{" "}
              <strong className="text-[var(--text-primary)]">SSO & Trust Anchors</strong>.
            </div>
          ) : (
            <div className="space-y-3">
              <label className="block space-y-1 text-xs font-medium text-[var(--text-secondary)]">
                Identity Provider
                <select
                  aria-label="SSO Identity Provider"
                  value={selectedProvider?.id ?? ""}
                  onChange={(e) => {
                    setSelectedSsoId(e.target.value);
                    setOidcState(null);
                    setSamlInit(null);
                  }}
                  className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 text-sm text-[var(--text-primary)]"
                >
                  {discovery.providers.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.display_name} ({p.provider_type})
                    </option>
                  ))}
                </select>
              </label>

              {selectedProvider?.provider_type === "OIDC" && (
                <div className="space-y-2">
                  <Button
                    type="button"
                    variant="secondary"
                    className="w-full"
                    disabled={busy}
                    onClick={() => handleStartOidc(selectedProvider)}
                  >
                    <ShieldCheck className="h-4 w-4" />
                    Start OIDC PKCE Flow
                  </Button>
                  {oidcState && (
                    <div className="space-y-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3 text-xs">
                      <div className="font-mono break-all text-[var(--text-secondary)]">
                        Authorization URL: {oidcState.authorization_url}
                      </div>
                      <input
                        type="text"
                        value={oidcCode}
                        onChange={(e) => setOidcCode(e.target.value)}
                        placeholder="Authorization code from IdP callback"
                        aria-label="OIDC Authorization Code"
                        className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] px-2.5 py-1.5 text-sm text-[var(--text-primary)]"
                      />
                      <Button
                        type="button"
                        size="sm"
                        variant="primary"
                        disabled={busy || !oidcCode.trim()}
                        onClick={() => handleCompleteOidc(selectedProvider)}
                      >
                        Complete OIDC Callback
                      </Button>
                    </div>
                  )}
                </div>
              )}

              {selectedProvider?.provider_type === "SAML2" && (
                <div className="space-y-2">
                  <Button
                    type="button"
                    variant="secondary"
                    className="w-full"
                    disabled={busy}
                    onClick={() => handleStartSaml(selectedProvider)}
                  >
                    <ShieldCheck className="h-4 w-4" />
                    Initiate SAML 2.0 AuthnRequest
                  </Button>
                  {samlInit && (
                    <div className="space-y-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-3 text-xs">
                      <div className="font-mono text-[var(--text-secondary)]">
                        IdP SSO URL: {samlInit.idp_sso_url}
                      </div>
                      <textarea
                        rows={3}
                        value={samlResponseB64}
                        onChange={(e) => setSamlResponseB64(e.target.value)}
                        placeholder="Base64-encoded SAMLResponse XML"
                        aria-label="SAML Response Base64"
                        className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2 font-mono text-xs text-[var(--text-primary)]"
                      />
                      <Button
                        type="button"
                        size="sm"
                        variant="primary"
                        disabled={busy || !samlResponseB64.trim()}
                        onClick={() => handleCompleteSaml(selectedProvider)}
                      >
                        Submit SAML ACS Assertion
                      </Button>
                    </div>
                  )}
                </div>
              )}

              {selectedProvider?.provider_type === "LDAP" && (
                <form
                  onSubmit={(e) => handleLdapSubmit(e, selectedProvider)}
                  className="space-y-2"
                >
                  <input
                    type="text"
                    value={ldapUsername}
                    onChange={(e) => setLdapUsername(e.target.value)}
                    placeholder="Directory username (uid / sAMAccountName)"
                    aria-label="LDAP Username"
                    className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 text-sm text-[var(--text-primary)]"
                    required
                  />
                  <input
                    type="password"
                    value={ldapPassword}
                    onChange={(e) => setLdapPassword(e.target.value)}
                    placeholder="Directory password"
                    aria-label="LDAP Password"
                    className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-3 py-2 text-sm text-[var(--text-primary)]"
                    required
                  />
                  <Button
                    type="submit"
                    variant="primary"
                    className="w-full"
                    disabled={busy}
                  >
                    Sign In via LDAPS / StartTLS
                  </Button>
                </form>
              )}
            </div>
          )}
        </SurfaceCard>
      </div>
    </div>
  );
}
