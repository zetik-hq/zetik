import { useMemo, useState } from "react";
import { AlertTriangle, CheckCircle2, KeyRound, ShieldCheck, ShieldX } from "lucide-react";
import { FourEyesComparator, type ComparatorResult } from "@zetik/compliance-ui";
import { Badge, Button, useI18n } from "@zetik/ui";
import type { DemoSignatureMeaning } from "@zetik/wasm-client";
import { PLAYGROUND_DICTIONARY } from "./i18n.js";
import {
  DEFAULT_PHARMA_REGULATORY_REASON,
  DEFAULT_PHARMA_REVIEWER_ID,
  DEMO_SIGNATURE_MEANINGS,
  PHARMA_BASELINE_DOCUMENT,
  PHARMA_REVISED_DOCUMENT,
  PHARMA_SAMPLE_DATA,
  signPharmaApproval,
  verifyPharmaApproval,
  type PharmaTamperCheckResult,
  type SignedPharmaApproval,
  type TamperCheckTarget,
} from "./four-eyes-scenario.js";
import type { PlaygroundScenarioProps } from "./types.js";

/**
 * Scenario 4 — Four-Eyes Quality Review (FDA 21 CFR Part 11 & PQC Composite Seal).
 * Renders baseline vs revised pharmaceutical carton labels inside the shared
 * `@zetik/compliance-ui` `FourEyesComparator`, signs the canonical approval payload
 * via `WasmClient.signDemoApproval` (`Ed25519 + ML-DSA-65`, `Domain::TemplateApproval`,
 * `ephemeral_demo: true`), and proves live verification + 1-bit tamper rejection
 * via `WasmClient.verifyDemoApproval`.
 */
export function Scenario4FourEyes({ client, referenceDate }: PlaygroundScenarioProps) {
  const { t } = useI18n(PLAYGROUND_DICTIONARY);

  const beforeDocJson = useMemo(() => JSON.stringify(PHARMA_BASELINE_DOCUMENT), []);
  const afterDocJson = useMemo(() => JSON.stringify(PHARMA_REVISED_DOCUMENT), []);
  const dataJson = useMemo(() => JSON.stringify(PHARMA_SAMPLE_DATA), []);

  const [diffSummary, setDiffSummary] = useState<ComparatorResult | null>(null);
  const [reviewerId, setReviewerId] = useState(DEFAULT_PHARMA_REVIEWER_ID);
  const [signatureMeaning, setSignatureMeaning] =
    useState<DemoSignatureMeaning>("APPROVED_FOR_PRODUCTION");
  const [regulatoryReason, setRegulatoryReason] = useState(DEFAULT_PHARMA_REGULATORY_REASON);
  const [formError, setFormError] = useState<string | null>(null);
  const [signing, setSigning] = useState(false);
  const [signedApproval, setSignedApproval] = useState<SignedPharmaApproval | null>(null);
  const [verifying, setVerifying] = useState(false);
  const [tamperCheck, setTamperCheck] = useState<PharmaTamperCheckResult | null>(null);

  const handleSignApproval = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!reviewerId.trim() || !regulatoryReason.trim()) {
      setFormError(t("s4ValidationError"));
      return;
    }

    setFormError(null);
    setSigning(true);
    setTamperCheck(null);

    try {
      const result = await signPharmaApproval(client, {
        revisedDocJson: afterDocJson,
        reviewerId,
        signatureMeaning,
        regulatoryReason,
        signedAtIso: `${referenceDate}T12:00:00Z`,
      });
      setSignedApproval(result);
    } catch (error: unknown) {
      setFormError(error instanceof Error ? error.message : String(error));
    } finally {
      setSigning(false);
    }
  };

  const handleVerifyTarget = async (target: TamperCheckTarget) => {
    if (!signedApproval) {
      return;
    }
    setVerifying(true);
    try {
      const outcome = await verifyPharmaApproval(client, signedApproval.seal, target);
      setTamperCheck(outcome);
    } finally {
      setVerifying(false);
    }
  };

  const targetLabel = (target: TamperCheckTarget): string => {
    switch (target) {
      case "intact":
        return t("s4TargetIntact");
      case "ed25519":
        return t("s4TargetEd25519");
      case "ml_dsa_65":
        return t("s4TargetMlDsa");
      case "payload":
        return t("s4TargetPayload");
    }
  };

  const meaningOptionLabel = (meaning: DemoSignatureMeaning): string => {
    switch (meaning) {
      case "APPROVED_FOR_PRODUCTION":
        return t("s4MeaningApproved");
      case "REJECTED_QA":
        return t("s4MeaningRejected");
      case "RETIRED_OBSOLETE":
        return t("s4MeaningRetired");
    }
  };

  return (
    <section
      data-testid="scenario-4-panel"
      className="flex flex-col gap-5 rounded-[var(--radius-outer)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-5"
    >
      {/* Header */}
      <div className="flex flex-wrap items-start justify-between gap-3 border-b border-[var(--border-subtle)] pb-4">
        <div className="flex flex-col gap-1">
          <div className="flex flex-wrap items-center gap-2">
            <Badge variant="optical">{t("s4PharmaBadge")}</Badge>
            {diffSummary && (
              <Badge variant="amber" data-testid="four-eyes-diff-summary">
                {t("s4DiffSummary", {
                  changes: diffSummary.changes.length,
                  dots: diffSummary.changedDots,
                })}
              </Badge>
            )}
          </div>
          <h2 className="text-lg font-semibold tracking-tight text-[var(--text-primary)]">
            {t("s4Title")}
          </h2>
          <p className="max-w-3xl text-xs leading-relaxed text-[var(--text-secondary)]">
            {t("s4Subtitle")}
          </p>
        </div>
      </div>

      {/* Shared @zetik/compliance-ui FourEyesComparator */}
      <div className="flex flex-col gap-2">
        <h3 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">
          {t("s4ComparatorTitle")}
        </h3>
        <div
          data-testid="four-eyes-comparator-wrapper"
          className="overflow-hidden rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)]"
        >
          <FourEyesComparator
            client={client}
            beforeDocJson={beforeDocJson}
            afterDocJson={afterDocJson}
            dataJson={dataJson}
            dpi={300}
            referenceDate={referenceDate}
            initialMode="side_by_side"
            onResolved={setDiffSummary}
          />
        </div>
      </div>

      {/* 21 CFR Part 11 Ephemeral PQC Approval Form + Verification Panel */}
      <div className="grid gap-5 lg:grid-cols-12">
        {/* Approval Form */}
        <form
          onSubmit={(event) => void handleSignApproval(event)}
          className="flex flex-col gap-3 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-4 lg:col-span-6"
        >
          <div className="flex items-center gap-2">
            <KeyRound className="h-4 w-4 text-[var(--color-thermal-orange-text)]" aria-hidden="true" />
            <h3 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-primary)]">
              {t("s4ApprovalFormTitle")}
            </h3>
          </div>

          <div
            data-testid="pqc-ephemeral-notice"
            className="flex items-start gap-2 rounded-[var(--radius-control)] border border-[var(--color-industrial-amber)]/50 bg-[var(--color-industrial-amber)]/10 p-2.5 text-[11px] leading-relaxed text-[var(--text-secondary)]"
          >
            <AlertTriangle
              className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-amber-text)]"
              aria-hidden="true"
            />
            <span>{t("s4EphemeralNotice")}</span>
          </div>

          <div className="flex flex-col gap-1">
            <label
              htmlFor="pqc-reviewer-input"
              className="text-xs font-medium text-[var(--text-secondary)]"
            >
              {t("s4ReviewerLabel")}
            </label>
            <input
              id="pqc-reviewer-input"
              data-testid="pqc-reviewer-input"
              type="text"
              value={reviewerId}
              onChange={(event) => setReviewerId(event.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-3 py-1.5 font-mono text-xs text-[var(--text-primary)]"
            />
          </div>

          <div className="flex flex-col gap-1">
            <label
              htmlFor="pqc-meaning-select"
              className="text-xs font-medium text-[var(--text-secondary)]"
            >
              {t("s4MeaningLabel")}
            </label>
            <select
              id="pqc-meaning-select"
              data-testid="pqc-meaning-select"
              value={signatureMeaning}
              onChange={(event) =>
                setSignatureMeaning(event.target.value as DemoSignatureMeaning)
              }
              className="rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-3 py-1.5 text-xs text-[var(--text-primary)]"
            >
              {DEMO_SIGNATURE_MEANINGS.map((meaning) => (
                <option key={meaning} value={meaning}>
                  {meaningOptionLabel(meaning)}
                </option>
              ))}
            </select>
          </div>

          <div className="flex flex-col gap-1">
            <label
              htmlFor="pqc-reason-input"
              className="text-xs font-medium text-[var(--text-secondary)]"
            >
              {t("s4ReasonLabel")}
            </label>
            <textarea
              id="pqc-reason-input"
              data-testid="pqc-reason-input"
              rows={3}
              value={regulatoryReason}
              onChange={(event) => setRegulatoryReason(event.target.value)}
              className="rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-1)] px-3 py-1.5 text-xs text-[var(--text-primary)]"
            />
          </div>

          {formError && (
            <p
              role="alert"
              data-testid="pqc-form-error"
              className="rounded-[var(--radius-control)] border border-[var(--color-safety-red)] bg-[var(--color-safety-red)]/10 px-2.5 py-1.5 text-xs text-[var(--color-safety-red-text)]"
            >
              {formError}
            </p>
          )}

          <div className="pt-1">
            <Button
              type="submit"
              variant="primary"
              disabled={signing}
              data-testid="pqc-sign-button"
              className="min-h-[44px] max-w-full whitespace-normal py-2 text-center leading-tight sm:min-h-[36px] sm:whitespace-nowrap"
            >
              <ShieldCheck className="mr-1.5 h-4 w-4" aria-hidden="true" />
              {signing ? t("s4SigningButton") : t("s4SignButton")}
            </Button>
          </div>
        </form>

        {/* PQC Seal Details & Interactive Tamper-Check */}
        <div className="flex flex-col gap-3 rounded-[var(--radius-inner)] border border-[var(--border-subtle)] bg-[var(--surface-0)] p-4 lg:col-span-6">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h3 className="text-xs font-semibold uppercase tracking-wide text-[var(--text-primary)]">
              {t("s4SealTitle")}
            </h3>
            {signedApproval && (
              <Badge variant="amber" data-testid="pqc-ephemeral-badge">
                {t("s4EphemeralBadge")}
              </Badge>
            )}
          </div>

          {!signedApproval ? (
            <div className="flex flex-1 items-center justify-center rounded-[var(--radius-control)] border border-dashed border-[var(--border-strong)] p-6 text-center text-xs text-[var(--text-muted)]">
              {t("s4TamperHint")}
            </div>
          ) : (
            <div data-testid="pqc-seal-card" className="flex flex-col gap-3">
              <dl className="grid gap-2 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-3 text-xs">
                <div className="flex flex-wrap justify-between gap-1">
                  <dt className="text-[var(--text-muted)]">{t("s4SuiteLabel")}</dt>
                  <dd
                    data-testid="pqc-suite-id"
                    className="font-mono font-semibold text-[var(--color-optical-text)]"
                  >
                    {signedApproval.seal.suite}
                  </dd>
                </div>
                <div className="flex flex-wrap justify-between gap-1">
                  <dt className="text-[var(--text-muted)]">{t("s4DomainLabel")}</dt>
                  <dd data-testid="pqc-domain" className="font-mono text-[var(--text-primary)]">
                    {signedApproval.seal.domain}
                  </dd>
                </div>
                <div className="flex flex-wrap justify-between gap-1">
                  <dt className="text-[var(--text-muted)]">{t("s4FingerprintLabel")}</dt>
                  <dd
                    data-testid="pqc-pk-fingerprint"
                    className="font-mono text-[11px] text-[var(--text-primary)]"
                  >
                    {signedApproval.publicKeyFingerprint}
                  </dd>
                </div>
                <div className="flex flex-wrap justify-between gap-1">
                  <dt className="text-[var(--text-muted)]">{t("s4SigLengthLabel")}</dt>
                  <dd
                    data-testid="pqc-sig-bytes"
                    className="font-mono text-[11px] text-[var(--text-primary)]"
                  >
                    {t("s4SigLengthValue", {
                      total: signedApproval.seal.composite_sig_bytes,
                      ed: signedApproval.seal.ed25519_sig_bytes,
                      pq: signedApproval.seal.ml_dsa_65_sig_bytes,
                    })}
                  </dd>
                </div>
                <div className="flex flex-col gap-0.5 border-t border-[var(--border-subtle)] pt-1.5">
                  <dt className="text-[var(--text-muted)]">{t("s4RevisionHashLabel")}</dt>
                  <dd
                    data-testid="pqc-revision-sha512"
                    className="break-all font-mono text-[10px] text-[var(--text-secondary)]"
                  >
                    {signedApproval.revisionSha512}
                  </dd>
                </div>
              </dl>

              {/* Interactive Verify / Tamper-Check Controls */}
              <div className="flex flex-col gap-2 border-t border-[var(--border-subtle)] pt-3">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t("s4TamperTitle")}
                </span>
                <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                  {t("s4TamperHint")}
                </p>
                <div className="flex flex-wrap gap-2">
                  <Button
                    type="button"
                    size="sm"
                    variant="primary"
                    disabled={verifying}
                    data-testid="pqc-verify-intact-button"
                    onClick={() => void handleVerifyTarget("intact")}
                  >
                    {t("s4VerifyIntactButton")}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={verifying}
                    data-testid="pqc-tamper-ed25519-button"
                    onClick={() => void handleVerifyTarget("ed25519")}
                  >
                    {t("s4TamperEd25519Button")}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={verifying}
                    data-testid="pqc-tamper-mldsa-button"
                    onClick={() => void handleVerifyTarget("ml_dsa_65")}
                  >
                    {t("s4TamperMlDsaButton")}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={verifying}
                    data-testid="pqc-tamper-payload-button"
                    onClick={() => void handleVerifyTarget("payload")}
                  >
                    {t("s4TamperPayloadButton")}
                  </Button>
                </div>
              </div>

              {tamperCheck && (
                <div
                  role="status"
                  data-testid="pqc-verify-result"
                  data-valid={String(tamperCheck.verification.valid)}
                  data-target={tamperCheck.target}
                  className={`flex items-start gap-2 rounded-[var(--radius-control)] border px-3 py-2.5 text-xs ${
                    tamperCheck.verification.valid
                      ? "border-[var(--color-optical-green)] bg-[var(--color-optical-green)]/10 text-[var(--color-optical-text)]"
                      : "border-[var(--color-safety-red)] bg-[var(--color-safety-red)]/10 text-[var(--color-safety-red-text)]"
                  }`}
                >
                  {tamperCheck.verification.valid ? (
                    <>
                      <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
                      <span>{t("s4VerifyPass")}</span>
                    </>
                  ) : (
                    <>
                      <ShieldX className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
                      <span>
                        {t("s4VerifyFail", {
                          target: targetLabel(tamperCheck.target),
                          reason: tamperCheck.verification.reason ?? "invalid signature",
                        })}
                      </span>
                    </>
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
