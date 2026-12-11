import { HubApiError } from "./api.js";
import { formatRbacDenialHint, type RbacAction } from "./rbac.js";
import type { LifecycleState, SignatureMeaning } from "./types.js";

/** Minimum regulatory reason length, counted after trimming (server `MIN_REGULATORY_REASON_CHARS`). */
export const MIN_REGULATORY_REASON_CHARS = 10;

/** Minimum compliance PIN length in characters (server `MIN_COMPLIANCE_PIN_LEN`). */
export const MIN_COMPLIANCE_PIN_CHARS = 8;

/** Feedback shown after a Four-Eyes action. `rbac` renders the duty-separation banner. */
export interface FourEyesFeedback {
  kind: "ok" | "error" | "rbac";
  text: string;
}

/** Signature meaning the Hub requires for a governed `targetState`, or null when ungoverned. */
export function expectedSignatureMeaning(targetState: LifecycleState): SignatureMeaning | null {
  switch (targetState) {
    case "APPROVED_PROD":
      return "APPROVED_FOR_PRODUCTION";
    case "DRAFT":
      return "REJECTED_QA";
    case "RETIRED":
      return "RETIRED_OBSOLETE";
    case "QA_REVIEW":
      return null;
  }
}

/** RBAC action the Hub checks for a transition to `targetState`. */
export function transitionAction(targetState: LifecycleState): RbacAction {
  switch (targetState) {
    case "APPROVED_PROD":
    case "DRAFT":
      return "ApproveTemplate";
    case "RETIRED":
      return "RetireTemplate";
    case "QA_REVIEW":
      return "ManageTemplates";
  }
}

/** Whether `reason` holds at least the regulatory minimum once trimmed. */
export function isRegulatoryReasonValid(reason: string): boolean {
  return [...reason.trim()].length >= MIN_REGULATORY_REASON_CHARS;
}

export const SELF_APPROVAL_HINT =
  "Four-Eyes denial: you authored this commit, so you cannot sign its transition. A second QUALITY_APPROVER must review and sign it.";

/**
 * Turns a failed Four-Eyes call into an actionable message: who may sign,
 * which fragment blocks publication, or how to redo the step-up re-authentication.
 */
export function describeFourEyesError(err: unknown, action: RbacAction): FourEyesFeedback {
  if (!(err instanceof HubApiError)) {
    return { kind: "error", text: err instanceof Error ? err.message : "Operation failed." };
  }
  const server = `Server response: ${err.message}`;
  switch (err.status) {
    case 403:
      if (/Four-Eyes violation/i.test(err.message)) {
        return { kind: "rbac", text: `${SELF_APPROVAL_HINT} ${server}` };
      }
      return { kind: "rbac", text: formatRbacDenialHint(action, err.message) };
    case 409:
      if (/fragment commit/i.test(err.message)) {
        return {
          kind: "error",
          text: `Publication blocked: a referenced Master Fragment is not APPROVED_PROD. Approve that fragment commit through Four-Eyes first, then sign this template again. ${server}`,
        };
      }
      return {
        kind: "error",
        text: `Transition refused: the commit is no longer in the expected lifecycle state. Reload the commit list. ${server}`,
      };
    case 401:
      return {
        kind: "error",
        text: `Step-up re-authentication failed: enter your compliance PIN (or break-glass password) again and sign once more. ${server}`,
      };
    default:
      return { kind: "error", text: err.message };
  }
}
