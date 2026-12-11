import type { AuthMeAssignment, Role, ScopeType } from "./types.js";

export type RbacAction =
  | "ManageTenants"
  | "ManageOrg"
  | "ReadOrg"
  | "ManageRbac"
  | "ManageTemplates"
  | "ApproveTemplate"
  | "RetireTemplate"
  | "ReadTemplates"
  | "ReadAuditLedger"
  | "ManageSerialPools"
  | "ReadSerialPools"
  | "RunQualification";

export interface ScopeTarget {
  tenantId?: string | null;
  siteId?: string | null;
  lineId?: string | null;
}

export function rolePermits(role: Role, action: RbacAction): boolean {
  switch (action) {
    case "ManageTenants":
      return role === "SUPER_ADMIN";
    case "ManageOrg":
    case "ManageRbac":
    case "ManageSerialPools":
      return role === "SUPER_ADMIN" || role === "SITE_ADMIN";
    case "ReadOrg":
    case "ReadTemplates":
      return true;
    case "ManageTemplates":
      return role === "SUPER_ADMIN" || role === "SITE_ADMIN" || role === "DESIGNER";
    case "ApproveTemplate":
      return role === "QUALITY_APPROVER";
    case "RetireTemplate":
      return (
        role === "QUALITY_APPROVER" ||
        role === "SITE_ADMIN" ||
        role === "SUPER_ADMIN"
      );
    case "ReadAuditLedger":
      return (
        role === "SUPER_ADMIN" ||
        role === "SITE_ADMIN" ||
        role === "QUALITY_APPROVER" ||
        role === "AUDITOR"
      );
    case "RunQualification":
      return (
        role === "SUPER_ADMIN" ||
        role === "SITE_ADMIN" ||
        role === "QUALITY_APPROVER"
      );
    case "ReadSerialPools":
      return (
        role === "SUPER_ADMIN" ||
        role === "SITE_ADMIN" ||
        role === "QUALITY_APPROVER" ||
        role === "SUPERVISOR" ||
        role === "AUDITOR"
      );
  }
}

export function scopeCovers(
  scopeType: ScopeType,
  scopeId: string,
  target: ScopeTarget,
): boolean {
  switch (scopeType) {
    case "GLOBAL":
      return scopeId === "*";
    case "TENANT":
      return Boolean(target.tenantId && target.tenantId === scopeId);
    case "SITE":
      return Boolean(target.siteId && target.siteId === scopeId);
    case "LINE":
      return Boolean(target.lineId && target.lineId === scopeId);
  }
}

export function isAuthorized(
  assignments: readonly AuthMeAssignment[],
  action: RbacAction,
  target: ScopeTarget,
): boolean {
  return assignments.some(
    (a) => rolePermits(a.role, action) && scopeCovers(a.scope_type, a.scope_id, target),
  );
}

export function hasAnyRoleForAction(
  assignments: readonly AuthMeAssignment[],
  action: RbacAction,
): boolean {
  return assignments.some((a) => rolePermits(a.role, action));
}

export function formatRbacDenialHint(
  action: RbacAction,
  serverMessage?: string,
): string {
  const base =
    action === "ApproveTemplate"
      ? "Action denied: only a QUALITY_APPROVER within the template's tenant/site/line scope can approve or reject QA_REVIEW commits (even SUPER_ADMIN and DESIGNER are blocked by duty separation)."
      : `Action denied: your current RBAC assignments do not grant ${action} on this scope.`;
  return serverMessage ? `${base} Server response: ${serverMessage}` : base;
}
