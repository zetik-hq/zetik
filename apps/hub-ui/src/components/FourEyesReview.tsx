import { lazy, Suspense, useEffect, useMemo, useState, type FormEvent } from "react";
import { FileSignature, X } from "lucide-react";
import { Badge, Button } from "@zetik/ui";
import type { ComplianceChange } from "@zetik/compliance-ui";
import type { WasmClient } from "@zetik/wasm-client";
import type { HubApiClient } from "../api.js";
import {
  describeFourEyesError,
  expectedSignatureMeaning,
  isRegulatoryReasonValid,
  MIN_REGULATORY_REASON_CHARS,
  transitionAction,
  type FourEyesFeedback,
} from "../four-eyes.js";
import {
  ALL_SIGNATURE_MEANINGS,
  type ApprovalTargetKind,
  type ComplianceChangeRecord,
  type LifecycleState,
  type SignatureMeaning,
} from "../types.js";

const LazyComparator = lazy(() => import("./FourEyesComparatorMount.js"));

/** Commit under review and the governed transition the reviewer signs. */
export interface FourEyesReviewTarget {
  kind: ApprovalTargetKind;
  /** Template or Master Fragment identifier owning the commit. */
  ownerId: string;
  commitId: string;
  commitLabel: string;
  /** Approved reference commit, or null to compare against an empty canvas. */
  baselineCommitId: string | null;
  targetState: LifecycleState;
}

export interface FourEyesReviewProps {
  api: HubApiClient;
  target: FourEyesReviewTarget;
  /** Factory for the review's own Wasm client. Must be referentially stable. */
  createWasmClient?: (() => WasmClient) | undefined;
  onCancel: () => void;
  onSigned: (feedback: FourEyesFeedback) => void;
  onFeedback: (feedback: FourEyesFeedback) => void;
}

interface LoadedDocs {
  before: string;
  after: string;
  changes?: ComplianceChange[];
}

const TARGET_LABEL: Record<LifecycleState, string> = {
  APPROVED_PROD: "Approve for production",
  DRAFT: "Reject to DRAFT",
  RETIRED: "Retire",
  QA_REVIEW: "Submit for QA review",
};

/**
 * Wraps a Master Fragment IR (no canvas) as a label sized to the fragment, so
 * the comparator can render and diff it like a template revision.
 */
export function fragmentAsLabelJson(fragmentJson: string): string {
  try {
    const doc = JSON.parse(fragmentJson) as Record<string, unknown>;
    if (doc.canvas) {
      return fragmentJson;
    }
    return JSON.stringify({
      ir_version: doc.ir_version ?? "1.0",
      id: doc.id ?? "master-fragment",
      canvas: {
        width_um: doc.width_um ?? 100_000,
        height_um: doc.height_um ?? 60_000,
        media_type: "direct_thermal",
      },
      layers: Array.isArray(doc.layers) ? doc.layers : [],
    });
  } catch {
    return fragmentJson;
  }
}

/** A GTIN-14 with a valid check digit, used as the placeholder GS1 value. */
const PLACEHOLDER_GTIN14 = "03456789012340";

type VariableSpecJson = { type?: string; max_length?: number; min?: number };

function placeholderValue(name: string, spec: VariableSpecJson, referenceDate: string): string | number {
  switch (spec.type) {
    case "int":
      return typeof spec.min === "number" ? spec.min : 1;
    case "counter_ref":
      return 1;
    case "date":
      return referenceDate;
    case "gs1_gtin14":
      return PLACEHOLDER_GTIN14;
    default: {
      const text = name.toUpperCase();
      return typeof spec.max_length === "number" ? text.slice(0, Math.max(1, spec.max_length)) : text;
    }
  }
}

/**
 * Builds one placeholder ERP record covering the variables declared by both
 * revisions, so expressions bound to ERP data evaluate during the comparison.
 * The same record is rendered into both revisions, so only layout changes show.
 */
export function placeholderRecordJson(docJsons: readonly string[], referenceDate: string): string {
  const record: Record<string, string | number> = {};
  for (const docJson of docJsons) {
    try {
      const doc = JSON.parse(docJson) as { variables?: Record<string, VariableSpecJson> };
      for (const [name, spec] of Object.entries(doc.variables ?? {})) {
        if (!(name in record)) record[name] = placeholderValue(name, spec ?? {}, referenceDate);
      }
    } catch {
      // An unparsable revision surfaces as a comparator render error instead.
    }
  }
  return JSON.stringify(record);
}

/** Same document with every layer removed: the reference of a first revision. */
function emptyBaseline(afterJson: string): string {
  try {
    const doc = JSON.parse(afterJson) as Record<string, unknown>;
    return JSON.stringify({ ...doc, layers: [] });
  } catch {
    return afterJson;
  }
}

function toComparatorChange(change: ComplianceChangeRecord): ComplianceChange {
  return {
    category: change.category,
    section: change.section,
    kind: change.kind,
    path: change.path,
    ...(change.layer_id !== null ? { layer_id: change.layer_id } : {}),
    ...(change.before !== null ? { before: change.before } : {}),
    ...(change.after !== null ? { after: change.after } : {}),
    ...(change.bounding_box !== null ? { bounding_box: change.bounding_box } : {}),
  } as ComplianceChange;
}

async function loadReviewDocs(api: HubApiClient, target: FourEyesReviewTarget): Promise<LoadedDocs> {
  if (target.kind === "FRAGMENT_COMMIT") {
    const after = fragmentAsLabelJson((await api.getFragmentCommitPayload(target.commitId)).ir_payload);
    const before = target.baselineCommitId
      ? fragmentAsLabelJson((await api.getFragmentCommitPayload(target.baselineCommitId)).ir_payload)
      : emptyBaseline(after);
    return { before, after };
  }
  const after = (await api.getTemplateCommitPayload(target.commitId)).ir_payload;
  if (!target.baselineCommitId) {
    return { before: emptyBaseline(after), after };
  }
  const before = (await api.getTemplateCommitPayload(target.baselineCommitId)).ir_payload;
  try {
    // Hub diff resolves pinned Master Fragments, which a local diff cannot see.
    const diff = await api.getTemplateDiff(target.ownerId, target.baselineCommitId, target.commitId);
    return { before, after, changes: diff.changes.map(toComparatorChange) };
  } catch {
    return { before, after };
  }
}

/**
 * Four-Eyes review of one template or Master Fragment commit: the lazily
 * loaded Wasm visual comparator plus the 21 CFR Part 11 signature card
 * (enumerated meaning, regulatory reason, step-up re-authentication).
 */
export function FourEyesReview({
  api,
  target,
  createWasmClient,
  onCancel,
  onSigned,
  onFeedback,
}: FourEyesReviewProps) {
  const expected = expectedSignatureMeaning(target.targetState);
  const [docs, setDocs] = useState<LoadedDocs | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [meaning, setMeaning] = useState<SignatureMeaning | "">(expected ?? "");
  const [reason, setReason] = useState("");
  const [credential, setCredential] = useState("");
  const [busy, setBusy] = useState(false);
  const [referenceDate] = useState(() => new Date().toISOString().slice(0, 10));

  useEffect(() => {
    let cancelled = false;
    setDocs(null);
    setLoadError(null);
    loadReviewDocs(api, target)
      .then((loaded) => {
        if (!cancelled) setDocs(loaded);
      })
      .catch((err: unknown) => {
        if (!cancelled) setLoadError(err instanceof Error ? err.message : "Unable to load the commit payload.");
      });
    return () => {
      cancelled = true;
    };
  }, [api, target]);

  const reasonValid = isRegulatoryReasonValid(reason);
  const meaningValid = expected !== null && meaning === expected;
  const canSign = meaningValid && reasonValid && credential.length > 0 && !busy;
  const trimmedLength = useMemo(() => [...reason.trim()].length, [reason]);
  const dataJson = useMemo(
    () => (docs ? placeholderRecordJson([docs.before, docs.after], referenceDate) : "{}"),
    [docs, referenceDate],
  );

  async function handleSign(e: FormEvent) {
    e.preventDefault();
    if (!canSign || !expected) return;
    // canSign implies the selected meaning equals the expected one.
    const signedMeaning: SignatureMeaning = expected;
    setBusy(true);
    try {
      const reauth = await api.reauthLocal({
        commitId: target.commitId,
        targetKind: target.kind,
        targetState: target.targetState,
        password: credential,
      });
      const signature = { signatureMeaning: signedMeaning, reauthToken: reauth.reauth_token };
      const trimmedReason = reason.trim();
      if (target.kind === "FRAGMENT_COMMIT") {
        await api.transitionFragmentCommit(target.commitId, target.targetState, trimmedReason, signature);
      } else {
        await api.transitionTemplateCommit(target.commitId, target.targetState, trimmedReason, signature);
      }
      onSigned({
        kind: "ok",
        text: `Commit ${target.commitId} signed (${signedMeaning}) and moved to ${target.targetState}. PQC approval manifest recorded.`,
      });
    } catch (err) {
      onFeedback(describeFourEyesError(err, transitionAction(target.targetState)));
    } finally {
      setCredential("");
      setBusy(false);
    }
  }

  return (
    <div data-testid="four-eyes-review" className="space-y-3 text-xs">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <FileSignature className="h-4 w-4 text-[var(--color-thermal-orange)]" />
          <span className="font-semibold text-[var(--text-primary)]">Four-Eyes Review</span>
          <Badge variant="neutral">{target.kind === "FRAGMENT_COMMIT" ? "Master Fragment" : "Template"}</Badge>
          <span className="font-mono text-[var(--text-secondary)]">{target.commitLabel}</span>
          <Badge variant="amber">{TARGET_LABEL[target.targetState]}</Badge>
        </div>
        <Button type="button" size="sm" variant="outline" onClick={onCancel}>
          <X className="h-3.5 w-3.5" />
          Close Review
        </Button>
      </div>

      <div className="min-h-24 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-1)] p-2">
        {loadError ? (
          <p role="alert" className="text-[#b91c1c] dark:text-[#f87171]">
            {loadError}
          </p>
        ) : docs ? (
          <>
            <p data-testid="four-eyes-sample-data-note" className="mb-2 text-[var(--text-secondary)]">
              Both revisions render with generated sample values for their declared variables, not a production ERP
              record.
            </p>
            <Suspense fallback={<p data-testid="four-eyes-comparator-loading">Loading Wasm visual comparator...</p>}>
              <LazyComparator
                {...(createWasmClient ? { createClient: createWasmClient } : {})}
                beforeDocJson={docs.before}
                afterDocJson={docs.after}
                dataJson={dataJson}
                referenceDate={referenceDate}
                {...(docs.changes ? { changes: docs.changes } : {})}
              />
            </Suspense>
          </>
        ) : (
          <p data-testid="four-eyes-comparator-loading">Loading commit payloads...</p>
        )}
      </div>

      <form
        onSubmit={(e) => void handleSign(e)}
        data-testid="four-eyes-signature-card"
        className="space-y-2 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-0)] p-3"
      >
        <div className="font-semibold text-[var(--text-primary)]">21 CFR Part 11 Electronic Signature</div>
        <label className="block space-y-1">
          <span className="text-[var(--text-secondary)]">Signature meaning</span>
          <select
            aria-label="Signature Meaning"
            value={meaning}
            onChange={(e) => setMeaning(e.target.value as SignatureMeaning)}
            className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
          >
            {ALL_SIGNATURE_MEANINGS.map((m) => (
              <option key={m} value={m}>
                {m}
              </option>
            ))}
          </select>
        </label>
        {!meaningValid && expected && (
          <p data-testid="four-eyes-meaning-error" className="text-[#b91c1c] dark:text-[#f87171]">
            Meaning {meaning || "(none)"} does not match the {target.targetState} transition; select {expected}.
          </p>
        )}
        <label className="block space-y-1">
          <span className="text-[var(--text-secondary)]">Regulatory reason</span>
          <textarea
            aria-label="Regulatory Reason"
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            rows={2}
            className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
          />
        </label>
        <p
          data-testid="four-eyes-reason-hint"
          className={reasonValid ? "text-[var(--text-secondary)]" : "text-[#b45309] dark:text-[#fbbf24]"}
        >
          {trimmedLength}/{MIN_REGULATORY_REASON_CHARS} characters minimum (blank padding does not count).
        </p>
        <label className="block space-y-1">
          <span className="text-[var(--text-secondary)]">
            Step-up re-authentication (compliance PIN or break-glass password)
          </span>
          <input
            type="password"
            aria-label="Step-up Credential"
            autoComplete="off"
            value={credential}
            onChange={(e) => setCredential(e.target.value)}
            className="w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-0)] px-2.5 py-1.5 text-sm"
          />
        </label>
        <Button type="submit" size="sm" variant="primary" disabled={!canSign}>
          <FileSignature className="h-3.5 w-3.5" />
          Signer & Publier PQC
        </Button>
      </form>
    </div>
  );
}
