import { useState } from "react";
import { Lock, ShieldPlus } from "lucide-react";
import { Button, SurfaceCard, ThemeToggle } from "@zetik/ui";

export interface AuthGateProps {
  bootstrapped: boolean;
  busy: boolean;
  error: string | null;
  onBootstrap: (username: string, password: string) => Promise<void>;
  onLogin: (username: string, password: string) => Promise<void>;
}

/** Local administrator bootstrap and HttpOnly cookie login gate for zetik-edge. */
export function AuthGate({
  bootstrapped,
  busy,
  error,
  onBootstrap,
  onLogin,
}: AuthGateProps) {
  const [username, setUsername] = useState("admin");
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setLocalError(null);

    if (!bootstrapped) {
      if (password.length < 8) {
        setLocalError("Administrator password must be at least 8 characters.");
        return;
      }
      if (password !== confirmPassword) {
        setLocalError("Passwords do not match.");
        return;
      }
      await onBootstrap(username.trim(), password);
      return;
    }

    await onLogin(username.trim(), password);
  };

  const displayError = localError ?? error;

  return (
    <main className="flex min-h-screen flex-col items-center justify-center bg-[var(--surface-0)] p-6">
      <div className="mb-4 flex w-full max-w-md items-center justify-between">
        <div className="flex items-center gap-2">
          <span className="inline-flex h-8 w-8 items-center justify-center rounded-[var(--radius-inner)] bg-[var(--color-thermal-orange)] font-mono text-sm font-bold text-[var(--color-thermal-orange-ink)]">
            ZE
          </span>
          <div>
            <div className="text-sm font-bold tracking-tight text-[var(--text-primary)]">
              Zetik Edge
            </div>
            <div className="text-xs text-[var(--text-muted)]">
              Fleet Supervision Cockpit · Screen 4
            </div>
          </div>
        </div>
        <ThemeToggle />
      </div>

      <SurfaceCard elevation={1} className="w-full max-w-md space-y-4 p-6">
        <div className="space-y-1">
          <h1 className="flex items-center gap-2 text-lg font-semibold text-[var(--text-primary)]">
            {bootstrapped ? (
              <>
                <Lock className="h-5 w-5 text-[var(--color-thermal-orange-text)]" />
                Local Administrator Sign In
              </>
            ) : (
              <>
                <ShieldPlus className="h-5 w-5 text-[var(--color-thermal-orange-text)]" />
                Initialize Edge Administrator
              </>
            )}
          </h1>
          <p className="text-xs text-[var(--text-muted)]">
            {bootstrapped
              ? "Authenticate with your local edge credentials to supervise pools, watched folders, and API keys."
              : "No local administrator is configured yet. Create the initial air-gapped admin account to lock down this node."}
          </p>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3">
          <div className="space-y-1">
            <label
              htmlFor="auth-username"
              className="block text-xs font-medium text-[var(--text-secondary)]"
            >
              Username
            </label>
            <input
              id="auth-username"
              type="text"
              autoComplete="username"
              required
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-3 py-2 font-mono text-sm text-[var(--text-primary)]"
            />
          </div>

          <div className="space-y-1">
            <label
              htmlFor="auth-password"
              className="block text-xs font-medium text-[var(--text-secondary)]"
            >
              Password
            </label>
            <input
              id="auth-password"
              type="password"
              autoComplete={bootstrapped ? "current-password" : "new-password"}
              required
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-3 py-2 font-mono text-sm text-[var(--text-primary)]"
            />
          </div>

          {!bootstrapped && (
            <div className="space-y-1">
              <label
                htmlFor="auth-confirm-password"
                className="block text-xs font-medium text-[var(--text-secondary)]"
              >
                Confirm Password
              </label>
              <input
                id="auth-confirm-password"
                type="password"
                autoComplete="new-password"
                required
                value={confirmPassword}
                onChange={(e) => setConfirmPassword(e.target.value)}
                className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-3 py-2 font-mono text-sm text-[var(--text-primary)]"
              />
            </div>
          )}

          {displayError && (
            <div
              role="alert"
              className="rounded-[var(--radius-control)] border border-[#EF4444]/40 bg-[#EF4444]/10 px-3 py-2 text-xs text-[var(--color-safety-red-text)]"
            >
              {displayError}
            </div>
          )}

          <Button
            type="submit"
            variant="primary"
            className="w-full"
            disabled={busy}
          >
            {busy
              ? bootstrapped
                ? "Signing in..."
                : "Initializing..."
              : bootstrapped
                ? "Sign In"
                : "Create Admin & Sign In"}
          </Button>
        </form>
      </SurfaceCard>
    </main>
  );
}
