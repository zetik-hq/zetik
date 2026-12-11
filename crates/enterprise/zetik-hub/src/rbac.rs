//! Seven-role RBAC matrix with downward `tenant -> site -> line` scope inheritance.

// Rust guideline compliant 2026-12-11

use std::fmt::{Display, Formatter};

use serde::{Deserialize, Serialize};

use crate::error::HubError;

/// Seven canonical RBAC roles enforced across `zetik-hub`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Role {
    /// Full control-plane administration across tenants (cannot approve templates).
    SuperAdmin,
    /// Site-scoped administration of lines, edge nodes, pools, and RBAC.
    SiteAdmin,
    /// Sole role authorized to approve or reject templates in `QA_REVIEW`.
    QualityApprover,
    /// Creates and edits templates and submits drafts to `QA_REVIEW`.
    Designer,
    /// Supervises production lines and operational workflows within scope.
    Supervisor,
    /// Operates shop-floor print workflows within assigned scope.
    Operator,
    /// Read-only access to organization metadata, templates, and audit ledger.
    Auditor,
}

impl Role {
    /// Canonical database and API string representation of this role.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SuperAdmin => "SUPER_ADMIN",
            Self::SiteAdmin => "SITE_ADMIN",
            Self::QualityApprover => "QUALITY_APPROVER",
            Self::Designer => "DESIGNER",
            Self::Supervisor => "SUPERVISOR",
            Self::Operator => "OPERATOR",
            Self::Auditor => "AUDITOR",
        }
    }

    /// Parses a canonical role name.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `value` is not one of the seven canonical roles.
    pub fn parse(value: &str) -> Result<Self, HubError> {
        match value {
            "SUPER_ADMIN" => Ok(Self::SuperAdmin),
            "SITE_ADMIN" => Ok(Self::SiteAdmin),
            "QUALITY_APPROVER" => Ok(Self::QualityApprover),
            "DESIGNER" => Ok(Self::Designer),
            "SUPERVISOR" => Ok(Self::Supervisor),
            "OPERATOR" => Ok(Self::Operator),
            "AUDITOR" => Ok(Self::Auditor),
            other => Err(HubError::InvalidInput(format!(
                "unknown RBAC role: {other}"
            ))),
        }
    }

    /// Returns whether this role permits `action`.
    #[must_use]
    pub const fn permits(self, action: RbacAction) -> bool {
        match action {
            RbacAction::ManageTenants => matches!(self, Self::SuperAdmin),
            RbacAction::ManageOrg | RbacAction::ManageRbac => {
                matches!(self, Self::SuperAdmin | Self::SiteAdmin)
            }
            RbacAction::ReadOrg | RbacAction::ReadTemplates => true,
            RbacAction::ManageTemplates => {
                matches!(self, Self::SuperAdmin | Self::SiteAdmin | Self::Designer)
            }
            RbacAction::ApproveTemplate => matches!(self, Self::QualityApprover),
            RbacAction::RetireTemplate => {
                matches!(
                    self,
                    Self::QualityApprover | Self::SiteAdmin | Self::SuperAdmin
                )
            }
            RbacAction::ReadAuditLedger => matches!(
                self,
                Self::SuperAdmin | Self::SiteAdmin | Self::QualityApprover | Self::Auditor
            ),
            RbacAction::ManageSerialPools => matches!(self, Self::SuperAdmin | Self::SiteAdmin),
            RbacAction::ReadSerialPools => matches!(
                self,
                Self::SuperAdmin
                    | Self::SiteAdmin
                    | Self::QualityApprover
                    | Self::Supervisor
                    | Self::Auditor
            ),
            RbacAction::RunQualification => matches!(
                self,
                Self::SuperAdmin | Self::SiteAdmin | Self::QualityApprover
            ),
        }
    }
}

impl Display for Role {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Hierarchy level at which an RBAC assignment is granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScopeType {
    /// Control-plane-wide scope (inherits to all tenants, sites, and lines).
    Global,
    /// Tenant scope (inherits downward to all sites and lines in the tenant).
    Tenant,
    /// Site scope (inherits downward to all lines, nodes, and pools in the site).
    Site,
    /// Line scope (restricted strictly to one production line).
    Line,
}

impl ScopeType {
    /// Canonical database and API string representation of this scope level.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Global => "GLOBAL",
            Self::Tenant => "TENANT",
            Self::Site => "SITE",
            Self::Line => "LINE",
        }
    }

    /// Parses a canonical scope type name.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `value` is not a valid scope type.
    pub fn parse(value: &str) -> Result<Self, HubError> {
        match value {
            "GLOBAL" => Ok(Self::Global),
            "TENANT" => Ok(Self::Tenant),
            "SITE" => Ok(Self::Site),
            "LINE" => Ok(Self::Line),
            other => Err(HubError::InvalidInput(format!(
                "unknown RBAC scope_type: {other}"
            ))),
        }
    }
}

impl Display for ScopeType {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Privileged or scoped action evaluated by the RBAC policy engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RbacAction {
    /// Create, list, or update top-level tenants.
    ManageTenants,
    /// Create or update sites, lines, edge nodes, and printer pools.
    ManageOrg,
    /// Read organizational hierarchy resources.
    ReadOrg,
    /// Create users, issue sessions, or grant/revoke RBAC assignments.
    ManageRbac,
    /// Create templates, push commits, and submit `DRAFT -> QA_REVIEW`.
    ManageTemplates,
    /// Approve (`QA_REVIEW -> APPROVED_PROD`) or reject (`QA_REVIEW -> DRAFT`) templates.
    ApproveTemplate,
    /// Retire a template commit (`APPROVED_PROD`/`DRAFT` -> `RETIRED`).
    RetireTemplate,
    /// Read templates and template commits.
    ReadTemplates,
    /// Read central append-only audit ledger entries.
    ReadAuditLedger,
    /// Create serial pools, allocate or close Range Leases, and run pool migrations.
    ManageSerialPools,
    /// Inspect serial pools, active or historical Range Leases, and pool migrations.
    ReadSerialPools,
    /// Run IQ/OQ installation qualification and seal its reports.
    RunQualification,
}

/// Resolved ancestry of a target resource in `tenant -> site -> line` order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScopeTarget {
    /// Owning tenant identifier, if the target belongs to a tenant.
    pub tenant_id: Option<String>,
    /// Owning site identifier, if the target belongs to a site.
    pub site_id: Option<String>,
    /// Owning line identifier, if the target belongs to a line.
    pub line_id: Option<String>,
}

impl ScopeTarget {
    /// Global control-plane target outside any specific tenant.
    #[must_use]
    pub const fn global() -> Self {
        Self {
            tenant_id: None,
            site_id: None,
            line_id: None,
        }
    }

    /// Target scoped to a tenant.
    #[must_use]
    pub fn tenant(tenant_id: impl Into<String>) -> Self {
        Self {
            tenant_id: Some(tenant_id.into()),
            site_id: None,
            line_id: None,
        }
    }

    /// Target scoped to a site within a tenant.
    #[must_use]
    pub fn site(tenant_id: impl Into<String>, site_id: impl Into<String>) -> Self {
        Self {
            tenant_id: Some(tenant_id.into()),
            site_id: Some(site_id.into()),
            line_id: None,
        }
    }

    /// Target scoped to a production line within a site and tenant.
    #[must_use]
    pub fn line(
        tenant_id: impl Into<String>,
        site_id: impl Into<String>,
        line_id: impl Into<String>,
    ) -> Self {
        Self {
            tenant_id: Some(tenant_id.into()),
            site_id: Some(site_id.into()),
            line_id: Some(line_id.into()),
        }
    }
}

/// Evaluates whether `assignments` authorize `action` on `target` via downward inheritance.
#[must_use]
pub fn is_authorized(
    assignments: &[(Role, ScopeType, String)],
    action: RbacAction,
    target: &ScopeTarget,
) -> bool {
    assignments.iter().any(|(role, scope_type, scope_id)| {
        role.permits(action) && scope_covers(*scope_type, scope_id, target)
    })
}

/// Checks whether a granted `(scope_type, scope_id)` covers `target` via downward inheritance.
#[must_use]
pub fn scope_covers(scope_type: ScopeType, scope_id: &str, target: &ScopeTarget) -> bool {
    match scope_type {
        ScopeType::Global => scope_id == "*",
        ScopeType::Tenant => target.tenant_id.as_deref() == Some(scope_id),
        ScopeType::Site => target.site_id.as_deref() == Some(scope_id),
        ScopeType::Line => target.line_id.as_deref() == Some(scope_id),
    }
}
