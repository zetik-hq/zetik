//! Organizational hierarchy CRUD and template lifecycle persistence for `HubStore`.

// Rust guideline compliant 2026-10-09

use zetik_compliance::ApprovalTargetKind;
use zetik_crypto::compute_content_hash;

use crate::error::HubError;
use crate::four_eyes::{
    GovernedCommit, authorize_transition, first_unapproved_dependency_in_tx,
    transition_audit_payload,
};
use crate::migrations::now_rfc3339;
use crate::models::{
    CreateEdgeNodeRequest, CreateFragmentCommitRequest, CreateFragmentRequest, CreateLineRequest,
    CreatePrinterPoolRequest, CreateSiteRequest, CreateTemplateCommitRequest,
    CreateTemplateRequest, CreateTenantRequest, EdgeNodeRecord, FragmentCommitRecord,
    FragmentRecord, LifecycleState, LineRecord, PrinterPoolRecord, SiteRecord,
    TemplateCommitRecord, TemplateRecord, TenantRecord, TransitionTemplateCommitRequest,
    UpdateEdgeNodeRequest, UpdateLineRequest, UpdatePrinterPoolRequest, UpdateSiteRequest,
    UpdateTenantRequest,
};
use crate::outbox::{OutboxArtifactKind, OutboxInsertParams, enqueue_outbox_in_tx};
use crate::rbac::ScopeTarget;
use crate::store::{
    AuthenticatedPrincipal, HubStore, HubSyncEvent, append_audit_in_tx, encode_hex, generate_id,
    map_pg_err,
};

impl HubStore {
    /// Creates a top-level tenant organization.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty slug or name, [`HubError::Conflict`]
    /// for duplicate slugs, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_tenant(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &CreateTenantRequest,
    ) -> Result<TenantRecord, HubError> {
        let slug = req.slug.trim();
        let name = req.name.trim();
        if slug.is_empty() || name.is_empty() {
            return Err(HubError::InvalidInput(
                "tenant slug and name must not be empty".to_owned(),
            ));
        }

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin create_tenant tx: {err}")))?;

        let id = generate_id("ten")?;
        let now = now_rfc3339();
        tx.execute(
            "INSERT INTO tenants (id, slug, name, status, created_at, updated_at)
             VALUES ($1, $2, $3, 'ACTIVE', $4, $4)",
            &[&id, &slug, &name, &now],
        )
        .await
        .map_err(map_pg_err)?;

        if actor.is_break_glass {
            let payload = serde_json::json!({
                "action": "create_tenant",
                "tenant_id": id,
                "slug": slug,
            })
            .to_string();
            append_audit_in_tx(
                &tx,
                "BREAK_GLASS_ACTION",
                &actor.user_id,
                "BREAK_GLASS",
                &payload,
                Some(&id),
                None,
                None,
            )
            .await?;
        }

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit create_tenant tx: {err}")))?;

        Ok(TenantRecord {
            id,
            slug: slug.to_owned(),
            name: name.to_owned(),
            status: "ACTIVE".to_owned(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists all tenants ordered by creation time.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_tenants(&self) -> Result<Vec<TenantRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, slug, name, status, created_at, updated_at
                 FROM tenants ORDER BY created_at, id",
                &[],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| TenantRecord {
                id: r.get(0),
                slug: r.get(1),
                name: r.get(2),
                status: r.get(3),
                created_at: r.get(4),
                updated_at: r.get(5),
            })
            .collect())
    }

    /// Fetches a single tenant by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the tenant does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn get_tenant(&self, tenant_id: &str) -> Result<TenantRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, slug, name, status, created_at, updated_at FROM tenants WHERE id = $1",
                &[&tenant_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("tenant not found: {tenant_id}")))?;

        Ok(TenantRecord {
            id: row.get(0),
            slug: row.get(1),
            name: row.get(2),
            status: row.get(3),
            created_at: row.get(4),
            updated_at: row.get(5),
        })
    }

    /// Updates a tenant's mutable attributes.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the tenant does not exist, [`HubError::InvalidInput`]
    /// for invalid status values, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn update_tenant(
        &self,
        tenant_id: &str,
        req: &UpdateTenantRequest,
    ) -> Result<TenantRecord, HubError> {
        let current = self.get_tenant(tenant_id).await?;
        let name = req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&current.name);
        let status = req.status.as_deref().unwrap_or(&current.status);
        let now = now_rfc3339();

        let client = self.get_client().await?;
        client
            .execute(
                "UPDATE tenants SET name = $2, status = $3, updated_at = $4 WHERE id = $1",
                &[&tenant_id, &name, &status, &now],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(TenantRecord {
            id: current.id,
            slug: current.slug,
            name: name.to_owned(),
            status: status.to_owned(),
            created_at: current.created_at,
            updated_at: now,
        })
    }

    /// Creates a factory site under `tenant_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty fields, [`HubError::NotFound`] if the tenant
    /// does not exist, [`HubError::Conflict`] for duplicate slugs, or [`HubError::Database`] on
    /// PostgreSQL failure.
    pub async fn create_site(
        &self,
        actor: &AuthenticatedPrincipal,
        tenant_id: &str,
        req: &CreateSiteRequest,
    ) -> Result<SiteRecord, HubError> {
        let slug = req.slug.trim();
        let name = req.name.trim();
        if slug.is_empty() || name.is_empty() {
            return Err(HubError::InvalidInput(
                "site slug and name must not be empty".to_owned(),
            ));
        }
        let timezone = req
            .timezone
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("UTC");

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin create_site tx: {err}")))?;

        let id = generate_id("sit")?;
        let now = now_rfc3339();
        tx.execute(
            "INSERT INTO sites (id, tenant_id, slug, name, timezone, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $6)",
            &[&id, &tenant_id, &slug, &name, &timezone, &now],
        )
        .await
        .map_err(map_pg_err)?;

        if actor.is_break_glass {
            let payload = serde_json::json!({
                "action": "create_site",
                "tenant_id": tenant_id,
                "site_id": id,
                "slug": slug,
            })
            .to_string();
            append_audit_in_tx(
                &tx,
                "BREAK_GLASS_ACTION",
                &actor.user_id,
                "BREAK_GLASS",
                &payload,
                Some(tenant_id),
                Some(&id),
                None,
            )
            .await?;
        }

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit create_site tx: {err}")))?;

        Ok(SiteRecord {
            id,
            tenant_id: tenant_id.to_owned(),
            slug: slug.to_owned(),
            name: name.to_owned(),
            timezone: timezone.to_owned(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists all sites belonging to `tenant_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_sites(&self, tenant_id: &str) -> Result<Vec<SiteRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, tenant_id, slug, name, timezone, created_at, updated_at
                 FROM sites WHERE tenant_id = $1 ORDER BY created_at, id",
                &[&tenant_id],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| SiteRecord {
                id: r.get(0),
                tenant_id: r.get(1),
                slug: r.get(2),
                name: r.get(3),
                timezone: r.get(4),
                created_at: r.get(5),
                updated_at: r.get(6),
            })
            .collect())
    }

    /// Fetches a site by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the site does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn get_site(&self, site_id: &str) -> Result<SiteRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, tenant_id, slug, name, timezone, created_at, updated_at
                 FROM sites WHERE id = $1",
                &[&site_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("site not found: {site_id}")))?;

        Ok(SiteRecord {
            id: row.get(0),
            tenant_id: row.get(1),
            slug: row.get(2),
            name: row.get(3),
            timezone: row.get(4),
            created_at: row.get(5),
            updated_at: row.get(6),
        })
    }

    /// Updates mutable site attributes.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the site does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn update_site(
        &self,
        site_id: &str,
        req: &UpdateSiteRequest,
    ) -> Result<SiteRecord, HubError> {
        let current = self.get_site(site_id).await?;
        let name = req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&current.name);
        let timezone = req
            .timezone
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&current.timezone);
        let now = now_rfc3339();

        let client = self.get_client().await?;
        client
            .execute(
                "UPDATE sites SET name = $2, timezone = $3, updated_at = $4 WHERE id = $1",
                &[&site_id, &name, &timezone, &now],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(SiteRecord {
            id: current.id,
            tenant_id: current.tenant_id,
            slug: current.slug,
            name: name.to_owned(),
            timezone: timezone.to_owned(),
            created_at: current.created_at,
            updated_at: now,
        })
    }

    /// Creates a production line under `site_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty fields, [`HubError::NotFound`] if the site
    /// does not exist, [`HubError::Conflict`] for duplicate slugs, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn create_line(
        &self,
        site_id: &str,
        req: &CreateLineRequest,
    ) -> Result<LineRecord, HubError> {
        let slug = req.slug.trim();
        let name = req.name.trim();
        if slug.is_empty() || name.is_empty() {
            return Err(HubError::InvalidInput(
                "line slug and name must not be empty".to_owned(),
            ));
        }
        let site = self.get_site(site_id).await?;
        let id = generate_id("lin")?;
        let now = now_rfc3339();

        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO lines (id, tenant_id, site_id, slug, name, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $6)",
                &[&id, &site.tenant_id, &site.id, &slug, &name, &now],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(LineRecord {
            id,
            tenant_id: site.tenant_id,
            site_id: site.id,
            slug: slug.to_owned(),
            name: name.to_owned(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists all production lines under `site_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_lines(&self, site_id: &str) -> Result<Vec<LineRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, tenant_id, site_id, slug, name, created_at, updated_at
                 FROM lines WHERE site_id = $1 ORDER BY created_at, id",
                &[&site_id],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| LineRecord {
                id: r.get(0),
                tenant_id: r.get(1),
                site_id: r.get(2),
                slug: r.get(3),
                name: r.get(4),
                created_at: r.get(5),
                updated_at: r.get(6),
            })
            .collect())
    }

    /// Fetches a production line by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the line does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn get_line(&self, line_id: &str) -> Result<LineRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, tenant_id, site_id, slug, name, created_at, updated_at
                 FROM lines WHERE id = $1",
                &[&line_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("line not found: {line_id}")))?;

        Ok(LineRecord {
            id: row.get(0),
            tenant_id: row.get(1),
            site_id: row.get(2),
            slug: row.get(3),
            name: row.get(4),
            created_at: row.get(5),
            updated_at: row.get(6),
        })
    }

    /// Updates mutable production line attributes.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the line does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn update_line(
        &self,
        line_id: &str,
        req: &UpdateLineRequest,
    ) -> Result<LineRecord, HubError> {
        let current = self.get_line(line_id).await?;
        let name = req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&current.name);
        let now = now_rfc3339();

        let client = self.get_client().await?;
        client
            .execute(
                "UPDATE lines SET name = $2, updated_at = $3 WHERE id = $1",
                &[&line_id, &name, &now],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(LineRecord {
            id: current.id,
            tenant_id: current.tenant_id,
            site_id: current.site_id,
            slug: current.slug,
            name: name.to_owned(),
            created_at: current.created_at,
            updated_at: now,
        })
    }

    /// Registers an edge node under `site_id` and optional `line_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty fields or cross-site `line_id`,
    /// [`HubError::NotFound`] if the site or line does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn create_edge_node(
        &self,
        site_id: &str,
        req: &CreateEdgeNodeRequest,
    ) -> Result<EdgeNodeRecord, HubError> {
        let hostname = req.hostname.trim();
        let display_name = req.display_name.trim();
        if hostname.is_empty() || display_name.is_empty() {
            return Err(HubError::InvalidInput(
                "edge node hostname and display_name must not be empty".to_owned(),
            ));
        }
        let site = self.get_site(site_id).await?;
        if let Some(lid) = req.line_id.as_deref() {
            let line = self.get_line(lid).await?;
            if line.site_id != site.id {
                return Err(HubError::InvalidInput(
                    "line_id does not belong to target site".to_owned(),
                ));
            }
        }

        let id = generate_id("edg")?;
        let now = now_rfc3339();
        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO edge_nodes (
                    id, tenant_id, site_id, line_id, hostname, display_name,
                    status, cert_fingerprint_sha256, last_seen_at, created_at, updated_at
                 ) VALUES ($1, $2, $3, $4, $5, $6, 'PENDING', NULL, NULL, $7, $7)",
                &[
                    &id,
                    &site.tenant_id,
                    &site.id,
                    &req.line_id,
                    &hostname,
                    &display_name,
                    &now,
                ],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(EdgeNodeRecord {
            id,
            tenant_id: site.tenant_id,
            site_id: site.id,
            line_id: req.line_id.clone(),
            hostname: hostname.to_owned(),
            display_name: display_name.to_owned(),
            status: "PENDING".to_owned(),
            cert_fingerprint_sha256: None,
            last_seen_at: None,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists edge nodes under `site_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_edge_nodes(&self, site_id: &str) -> Result<Vec<EdgeNodeRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, tenant_id, site_id, line_id, hostname, display_name, status,
                        cert_fingerprint_sha256, last_seen_at, created_at, updated_at
                 FROM edge_nodes WHERE site_id = $1 ORDER BY created_at, id",
                &[&site_id],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| EdgeNodeRecord {
                id: r.get(0),
                tenant_id: r.get(1),
                site_id: r.get(2),
                line_id: r.get(3),
                hostname: r.get(4),
                display_name: r.get(5),
                status: r.get(6),
                cert_fingerprint_sha256: r.get(7),
                last_seen_at: r.get(8),
                created_at: r.get(9),
                updated_at: r.get(10),
            })
            .collect())
    }

    /// Fetches an edge node by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the edge node does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn get_edge_node(&self, node_id: &str) -> Result<EdgeNodeRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, tenant_id, site_id, line_id, hostname, display_name, status,
                        cert_fingerprint_sha256, last_seen_at, created_at, updated_at
                 FROM edge_nodes WHERE id = $1",
                &[&node_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("edge node not found: {node_id}")))?;

        Ok(EdgeNodeRecord {
            id: row.get(0),
            tenant_id: row.get(1),
            site_id: row.get(2),
            line_id: row.get(3),
            hostname: row.get(4),
            display_name: row.get(5),
            status: row.get(6),
            cert_fingerprint_sha256: row.get(7),
            last_seen_at: row.get(8),
            created_at: row.get(9),
            updated_at: row.get(10),
        })
    }

    /// Updates mutable edge node attributes.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the node or line does not exist,
    /// [`HubError::InvalidInput`] for invalid status or cross-site line, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn update_edge_node(
        &self,
        node_id: &str,
        req: &UpdateEdgeNodeRequest,
    ) -> Result<EdgeNodeRecord, HubError> {
        let current = self.get_edge_node(node_id).await?;
        let line_id = if let Some(lid) = req.line_id.as_deref() {
            let line = self.get_line(lid).await?;
            if line.site_id != current.site_id {
                return Err(HubError::InvalidInput(
                    "line_id does not belong to edge node site".to_owned(),
                ));
            }
            Some(lid.to_owned())
        } else {
            current.line_id.clone()
        };
        let display_name = req
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&current.display_name);
        let status = req.status.as_deref().unwrap_or(&current.status);
        let now = now_rfc3339();

        let client = self.get_client().await?;
        client
            .execute(
                "UPDATE edge_nodes SET line_id = $2, display_name = $3, status = $4, updated_at = $5
                 WHERE id = $1",
                &[&node_id, &line_id, &display_name, &status, &now],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(EdgeNodeRecord {
            id: current.id,
            tenant_id: current.tenant_id,
            site_id: current.site_id,
            line_id,
            hostname: current.hostname,
            display_name: display_name.to_owned(),
            status: status.to_owned(),
            cert_fingerprint_sha256: current.cert_fingerprint_sha256,
            last_seen_at: current.last_seen_at,
            created_at: current.created_at,
            updated_at: now,
        })
    }

    /// Creates a printer pool under `site_id` with optional line and edge node linkage.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty name or cross-site references,
    /// [`HubError::NotFound`] if the site/line/node does not exist, [`HubError::Conflict`]
    /// for duplicate pool names, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_printer_pool(
        &self,
        site_id: &str,
        req: &CreatePrinterPoolRequest,
    ) -> Result<PrinterPoolRecord, HubError> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(HubError::InvalidInput(
                "printer pool name must not be empty".to_owned(),
            ));
        }
        let site = self.get_site(site_id).await?;
        if let Some(lid) = req.line_id.as_deref() {
            let line = self.get_line(lid).await?;
            if line.site_id != site.id {
                return Err(HubError::InvalidInput(
                    "line_id does not belong to target site".to_owned(),
                ));
            }
        }
        if let Some(nid) = req.edge_node_id.as_deref() {
            let node = self.get_edge_node(nid).await?;
            if node.site_id != site.id {
                return Err(HubError::InvalidInput(
                    "edge_node_id does not belong to target site".to_owned(),
                ));
            }
        }

        let failover_policy = req.failover_policy.as_deref().unwrap_or("ACTIVE_STANDBY");
        let max_in_flight = req.max_in_flight.unwrap_or(1);
        let id = generate_id("pol")?;
        let now = now_rfc3339();

        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO printer_pools (
                    id, tenant_id, site_id, line_id, edge_node_id, name,
                    failover_policy, max_in_flight, created_at, updated_at
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)",
                &[
                    &id,
                    &site.tenant_id,
                    &site.id,
                    &req.line_id,
                    &req.edge_node_id,
                    &name,
                    &failover_policy,
                    &max_in_flight,
                    &now,
                ],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(PrinterPoolRecord {
            id,
            tenant_id: site.tenant_id,
            site_id: site.id,
            line_id: req.line_id.clone(),
            edge_node_id: req.edge_node_id.clone(),
            name: name.to_owned(),
            failover_policy: failover_policy.to_owned(),
            max_in_flight,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists printer pools under `site_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_printer_pools(
        &self,
        site_id: &str,
    ) -> Result<Vec<PrinterPoolRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, tenant_id, site_id, line_id, edge_node_id, name,
                        failover_policy, max_in_flight, created_at, updated_at
                 FROM printer_pools WHERE site_id = $1 ORDER BY created_at, id",
                &[&site_id],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| PrinterPoolRecord {
                id: r.get(0),
                tenant_id: r.get(1),
                site_id: r.get(2),
                line_id: r.get(3),
                edge_node_id: r.get(4),
                name: r.get(5),
                failover_policy: r.get(6),
                max_in_flight: r.get(7),
                created_at: r.get(8),
                updated_at: r.get(9),
            })
            .collect())
    }

    /// Fetches a printer pool by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the pool does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn get_printer_pool(&self, pool_id: &str) -> Result<PrinterPoolRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, tenant_id, site_id, line_id, edge_node_id, name,
                        failover_policy, max_in_flight, created_at, updated_at
                 FROM printer_pools WHERE id = $1",
                &[&pool_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("printer pool not found: {pool_id}")))?;

        Ok(PrinterPoolRecord {
            id: row.get(0),
            tenant_id: row.get(1),
            site_id: row.get(2),
            line_id: row.get(3),
            edge_node_id: row.get(4),
            name: row.get(5),
            failover_policy: row.get(6),
            max_in_flight: row.get(7),
            created_at: row.get(8),
            updated_at: row.get(9),
        })
    }

    /// Updates mutable printer pool attributes.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the pool does not exist, [`HubError::InvalidInput`]
    /// for invalid constraints, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn update_printer_pool(
        &self,
        pool_id: &str,
        req: &UpdatePrinterPoolRequest,
    ) -> Result<PrinterPoolRecord, HubError> {
        let current = self.get_printer_pool(pool_id).await?;
        let name = req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&current.name);
        let failover_policy = req
            .failover_policy
            .as_deref()
            .unwrap_or(&current.failover_policy);
        let max_in_flight = req.max_in_flight.unwrap_or(current.max_in_flight);
        let now = now_rfc3339();

        let client = self.get_client().await?;
        client
            .execute(
                "UPDATE printer_pools
                 SET name = $2, failover_policy = $3, max_in_flight = $4, updated_at = $5
                 WHERE id = $1",
                &[&pool_id, &name, &failover_policy, &max_in_flight, &now],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(PrinterPoolRecord {
            id: current.id,
            tenant_id: current.tenant_id,
            site_id: current.site_id,
            line_id: current.line_id,
            edge_node_id: current.edge_node_id,
            name: name.to_owned(),
            failover_policy: failover_policy.to_owned(),
            max_in_flight,
            created_at: current.created_at,
            updated_at: now,
        })
    }

    /// Creates a template scoped to `tenant_id` and optional site and line.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty fields or mismatched hierarchy,
    /// [`HubError::NotFound`] if parent entities do not exist, [`HubError::Conflict`] for
    /// duplicate slugs, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_template(
        &self,
        tenant_id: &str,
        req: &CreateTemplateRequest,
    ) -> Result<TemplateRecord, HubError> {
        let slug = req.slug.trim();
        let name = req.name.trim();
        if slug.is_empty() || name.is_empty() {
            return Err(HubError::InvalidInput(
                "template slug and name must not be empty".to_owned(),
            ));
        }
        if let Some(sid) = req.site_id.as_deref() {
            let site = self.get_site(sid).await?;
            if site.tenant_id != tenant_id {
                return Err(HubError::InvalidInput(
                    "site_id does not belong to tenant".to_owned(),
                ));
            }
        }
        if let Some(lid) = req.line_id.as_deref() {
            let line = self.get_line(lid).await?;
            if line.tenant_id != tenant_id {
                return Err(HubError::InvalidInput(
                    "line_id does not belong to tenant".to_owned(),
                ));
            }
            if let Some(sid) = req.site_id.as_deref()
                && line.site_id != sid
            {
                return Err(HubError::InvalidInput(
                    "line_id does not belong to site_id".to_owned(),
                ));
            }
        }

        let id = generate_id("tpl")?;
        let description = req.description.as_deref().unwrap_or("");
        let now = now_rfc3339();

        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO templates (
                    id, tenant_id, site_id, line_id, slug, name, description,
                    active_commit_id, lifecycle_state, created_at, updated_at
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, NULL, 'DRAFT', $8, $8)",
                &[
                    &id,
                    &tenant_id,
                    &req.site_id,
                    &req.line_id,
                    &slug,
                    &name,
                    &description,
                    &now,
                ],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(TemplateRecord {
            id,
            tenant_id: tenant_id.to_owned(),
            site_id: req.site_id.clone(),
            line_id: req.line_id.clone(),
            slug: slug.to_owned(),
            name: name.to_owned(),
            description: description.to_owned(),
            active_commit_id: None,
            lifecycle_state: LifecycleState::Draft,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists templates under `tenant_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_templates(&self, tenant_id: &str) -> Result<Vec<TemplateRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, tenant_id, site_id, line_id, slug, name, description,
                        active_commit_id, lifecycle_state, created_at, updated_at
                 FROM templates WHERE tenant_id = $1 ORDER BY created_at, id",
                &[&tenant_id],
            )
            .await
            .map_err(map_pg_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(TemplateRecord {
                id: r.get(0),
                tenant_id: r.get(1),
                site_id: r.get(2),
                line_id: r.get(3),
                slug: r.get(4),
                name: r.get(5),
                description: r.get(6),
                active_commit_id: r.get(7),
                lifecycle_state: LifecycleState::parse(r.get::<_, &str>(8))?,
                created_at: r.get(9),
                updated_at: r.get(10),
            });
        }
        Ok(out)
    }

    /// Fetches a template by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the template does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn get_template(&self, template_id: &str) -> Result<TemplateRecord, HubError> {
        let client = self.get_client().await?;
        let r = client
            .query_opt(
                "SELECT id, tenant_id, site_id, line_id, slug, name, description,
                        active_commit_id, lifecycle_state, created_at, updated_at
                 FROM templates WHERE id = $1",
                &[&template_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("template not found: {template_id}")))?;

        Ok(TemplateRecord {
            id: r.get(0),
            tenant_id: r.get(1),
            site_id: r.get(2),
            line_id: r.get(3),
            slug: r.get(4),
            name: r.get(5),
            description: r.get(6),
            active_commit_id: r.get(7),
            lifecycle_state: LifecycleState::parse(r.get::<_, &str>(8))?,
            created_at: r.get(9),
            updated_at: r.get(10),
        })
    }

    /// Creates an immutable template commit addressed by its 64-byte `SHA-512` `content_hash`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `ir_payload` is empty, [`HubError::NotFound`]
    /// if the template does not exist, [`HubError::Conflict`] if an identical content hash
    /// already exists for the template, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_template_commit(
        &self,
        actor: &AuthenticatedPrincipal,
        template_id: &str,
        req: &CreateTemplateCommitRequest,
    ) -> Result<TemplateCommitRecord, HubError> {
        if req.ir_payload.is_empty() {
            return Err(HubError::InvalidInput(
                "ir_payload must not be empty".to_owned(),
            ));
        }

        let payload_bytes = req.ir_payload.as_bytes();
        let content_hash = compute_content_hash(payload_bytes);
        let hash_slice: &[u8] = content_hash.as_bytes();
        let content_hash_hex = encode_hex(content_hash.as_bytes());
        let id = generate_id("tcm")?;
        let commit_message = req.commit_message.as_deref().unwrap_or("");
        let now = now_rfc3339();

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin create_template_commit tx: {err}")))?;

        let tpl_row = tx
            .query_opt(
                "SELECT tenant_id, site_id FROM templates WHERE id = $1",
                &[&template_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("template not found: {template_id}")))?;
        let tenant_id: String = tpl_row.get(0);
        let site_id: Option<String> = tpl_row.get(1);

        tx.execute(
            "INSERT INTO template_commits (
                id, template_id, parent_commit_id, content_hash, ir_payload,
                lifecycle_state, author_id, commit_message, created_at
             ) VALUES ($1, $2, $3, $4, $5, 'DRAFT', $6, $7, $8)",
            &[
                &id,
                &template_id,
                &req.parent_commit_id,
                &hash_slice,
                &payload_bytes,
                &actor.user_id,
                &commit_message,
                &now,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        let idempotency_key = format!("template-commit-snapshot:{id}");
        let s3_object_key = format!(
            "tenants/{tenant_id}/templates/{template_id}/commits/{id}-{content_hash_hex}.json"
        );
        enqueue_outbox_in_tx(
            &tx,
            &OutboxInsertParams {
                idempotency_key: &idempotency_key,
                artifact_kind: OutboxArtifactKind::TemplateCommitSnapshot,
                tenant_id: &tenant_id,
                site_id: site_id.as_deref(),
                edge_node_id: None,
                reference_id: &id,
                s3_object_key: &s3_object_key,
                content_type: "application/json",
                payload: payload_bytes,
            },
        )
        .await?;

        tx.commit().await.map_err(|err| {
            HubError::Database(format!("commit create_template_commit tx: {err}"))
        })?;

        Ok(TemplateCommitRecord {
            id,
            template_id: template_id.to_owned(),
            parent_commit_id: req.parent_commit_id.clone(),
            content_hash_hex,
            lifecycle_state: LifecycleState::Draft,
            author_id: actor.user_id.clone(),
            commit_message: commit_message.to_owned(),
            created_at: now,
        })
    }

    /// Lists all commits for `template_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_template_commits(
        &self,
        template_id: &str,
    ) -> Result<Vec<TemplateCommitRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, template_id, parent_commit_id, content_hash, lifecycle_state,
                        author_id, commit_message, created_at
                 FROM template_commits WHERE template_id = $1 ORDER BY created_at, id",
                &[&template_id],
            )
            .await
            .map_err(map_pg_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let hash_bytes: Vec<u8> = r.get(3);
            out.push(TemplateCommitRecord {
                id: r.get(0),
                template_id: r.get(1),
                parent_commit_id: r.get(2),
                content_hash_hex: encode_hex(&hash_bytes),
                lifecycle_state: LifecycleState::parse(r.get::<_, &str>(4))?,
                author_id: r.get(5),
                commit_message: r.get(6),
                created_at: r.get(7),
            });
        }
        Ok(out)
    }

    /// Resolves a template commit and its parent template's hierarchy [`ScopeTarget`].
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the commit does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn get_template_commit_with_scope(
        &self,
        commit_id: &str,
    ) -> Result<(TemplateCommitRecord, ScopeTarget), HubError> {
        let client = self.get_client().await?;
        let r = client
            .query_opt(
                "SELECT c.id, c.template_id, c.parent_commit_id, c.content_hash, c.lifecycle_state,
                        c.author_id, c.commit_message, c.created_at,
                        t.tenant_id, t.site_id, t.line_id
                 FROM template_commits c
                 JOIN templates t ON t.id = c.template_id
                 WHERE c.id = $1",
                &[&commit_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("template commit not found: {commit_id}")))?;

        let hash_bytes: Vec<u8> = r.get(3);
        let commit = TemplateCommitRecord {
            id: r.get(0),
            template_id: r.get(1),
            parent_commit_id: r.get(2),
            content_hash_hex: encode_hex(&hash_bytes),
            lifecycle_state: LifecycleState::parse(r.get::<_, &str>(4))?,
            author_id: r.get(5),
            commit_message: r.get(6),
            created_at: r.get(7),
        };
        let scope = ScopeTarget {
            tenant_id: Some(r.get(8)),
            site_id: r.get(9),
            line_id: r.get(10),
        };
        Ok((commit, scope))
    }

    /// Transitions a template commit across the 4-state lifecycle and audits the transition.
    ///
    /// Governed transitions (`QA_REVIEW -> APPROVED_PROD`, `QA_REVIEW -> DRAFT`,
    /// `APPROVED_PROD -> RETIRED`) enforce Four-Eyes separation, the approver role, an
    /// enumerated signature meaning, a regulatory reason, and a single-use re-authentication
    /// token, and record a PQC-signed approval manifest.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the commit does not exist, [`HubError::Conflict`] if
    /// the requested state transition is invalid or a transitive fragment dependency is not
    /// approved, [`HubError::Forbidden`] for self-approval or a missing role,
    /// [`HubError::InvalidInput`] for an invalid governed request,
    /// [`HubError::Unauthorized`] for a missing, expired, or replayed re-authentication
    /// token, or [`HubError::Database`] on PostgreSQL failure.
    #[expect(
        clippy::too_many_lines,
        reason = "transactional lifecycle transition, approval record, sync log, and audit stay atomic"
    )]
    pub async fn transition_template_commit(
        &self,
        actor: &AuthenticatedPrincipal,
        commit_id: &str,
        req: &TransitionTemplateCommitRequest,
    ) -> Result<TemplateCommitRecord, HubError> {
        let (current, scope) = self.get_template_commit_with_scope(commit_id).await?;
        let from = current.lifecycle_state;
        let governed = authorize_transition(actor, from, req, &current.author_id, &scope)?;
        let tenant_id = scope
            .tenant_id
            .clone()
            .ok_or_else(|| HubError::Internal("template missing tenant_id".to_owned()))?;

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin transition tx: {err}")))?;
        if req.target_state == LifecycleState::ApprovedProd
            && let Some(blocking) = first_unapproved_dependency_in_tx(&tx, commit_id, true).await?
        {
            return Err(HubError::Conflict(format!(
                "transitive fragment commit {blocking} is not APPROVED_PROD"
            )));
        }

        let target_str = req.target_state.as_str();
        let now = now_rfc3339();

        let updated = tx
            .execute(
                "UPDATE template_commits SET lifecycle_state = $2
                 WHERE id = $1 AND lifecycle_state = $3",
                &[&commit_id, &target_str, &from.as_str()],
            )
            .await
            .map_err(map_pg_err)?;
        if updated != 1 {
            return Err(HubError::Conflict(
                "template commit changed state concurrently".to_owned(),
            ));
        }

        let payload_row = tx
            .query_one(
                "SELECT ir_payload FROM template_commits WHERE id = $1",
                &[&commit_id],
            )
            .await
            .map_err(map_pg_err)?;
        let ir_payload: Vec<u8> = payload_row.get(0);

        let recorded = match &governed {
            Some(g) => Some(
                self.record_governed_decision_in_tx(
                    &tx,
                    actor,
                    &GovernedCommit {
                        kind: ApprovalTargetKind::TemplateCommit,
                        target_id: &current.template_id,
                        commit_id,
                        tenant_id: &tenant_id,
                        site_id: scope.site_id.as_deref(),
                        ir_payload: &ir_payload,
                        target_state: req.target_state,
                    },
                    g,
                )
                .await?,
            ),
            None => None,
        };

        let mut approved_sync_seq: Option<u64> = None;
        if req.target_state == LifecycleState::ApprovedProd {
            tx.execute(
                "UPDATE templates
                 SET active_commit_id = $2, lifecycle_state = 'APPROVED_PROD', updated_at = $3
                 WHERE id = $1",
                &[&current.template_id, &commit_id, &now],
            )
            .await
            .map_err(map_pg_err)?;

            let tenant_id = tenant_id.as_str();
            let sync_row = tx
                .query_one(
                    "INSERT INTO template_sync_log (
                        tenant_id, site_id, line_id, template_id, template_commit_id, created_at
                     ) VALUES ($1, $2, $3, $4, $5, $6)
                     RETURNING sync_seq",
                    &[
                        &tenant_id,
                        &scope.site_id,
                        &scope.line_id,
                        &current.template_id,
                        &commit_id,
                        &now,
                    ],
                )
                .await
                .map_err(map_pg_err)?;
            let sync_seq_i64: i64 = sync_row.get(0);
            approved_sync_seq = Some(u64::try_from(sync_seq_i64).unwrap_or(0));

            let idempotency_key = format!("template-commit-snapshot:{commit_id}");
            let s3_object_key = format!(
                "tenants/{tenant_id}/templates/{}/commits/{commit_id}-{}.json",
                current.template_id, current.content_hash_hex
            );
            enqueue_outbox_in_tx(
                &tx,
                &OutboxInsertParams {
                    idempotency_key: &idempotency_key,
                    artifact_kind: OutboxArtifactKind::TemplateCommitSnapshot,
                    tenant_id,
                    site_id: scope.site_id.as_deref(),
                    edge_node_id: None,
                    reference_id: commit_id,
                    s3_object_key: &s3_object_key,
                    content_type: "application/json",
                    payload: &ir_payload,
                },
            )
            .await?;
        } else {
            // Only the active commit (or any commit before the first approval) drives the
            // template state: rejecting a newer draft must not demote the released commit.
            tx.execute(
                "UPDATE templates SET lifecycle_state = $2, updated_at = $3
                 WHERE id = $1 AND (active_commit_id IS NULL OR active_commit_id = $4)",
                &[&current.template_id, &target_str, &now, &commit_id],
            )
            .await
            .map_err(map_pg_err)?;
        }

        let payload = transition_audit_payload(
            "template_id",
            &current.template_id,
            commit_id,
            from,
            req,
            governed.as_ref(),
            recorded.as_ref(),
        );
        let actor_kind = if actor.is_break_glass {
            "BREAK_GLASS"
        } else {
            "USER"
        };
        append_audit_in_tx(
            &tx,
            "TEMPLATE_LIFECYCLE_TRANSITIONED",
            &actor.user_id,
            actor_kind,
            &payload,
            scope.tenant_id.as_deref(),
            scope.site_id.as_deref(),
            scope.line_id.as_deref(),
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit transition tx: {err}")))?;

        if let (Some(_sync_seq), Some(tenant_id)) = (approved_sync_seq, scope.tenant_id) {
            let _ = self
                .sync_events
                .send(HubSyncEvent::TemplateApproved { tenant_id });
        }

        Ok(TemplateCommitRecord {
            lifecycle_state: req.target_state,
            ..current
        })
    }

    /// Creates a reusable fragment scoped to `tenant_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty slug or name, [`HubError::Conflict`]
    /// for duplicate slugs, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_fragment(
        &self,
        tenant_id: &str,
        req: &CreateFragmentRequest,
    ) -> Result<FragmentRecord, HubError> {
        let slug = req.slug.trim();
        let name = req.name.trim();
        if slug.is_empty() || name.is_empty() {
            return Err(HubError::InvalidInput(
                "fragment slug and name must not be empty".to_owned(),
            ));
        }
        let id = generate_id("frg")?;
        let now = now_rfc3339();
        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO fragments (
                    id, tenant_id, slug, name, active_commit_id, lifecycle_state, created_at, updated_at
                 ) VALUES ($1, $2, $3, $4, NULL, 'DRAFT', $5, $5)",
                &[&id, &tenant_id, &slug, &name, &now],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(FragmentRecord {
            id,
            tenant_id: tenant_id.to_owned(),
            slug: slug.to_owned(),
            name: name.to_owned(),
            active_commit_id: None,
            lifecycle_state: LifecycleState::Draft,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists the reusable fragments of `tenant_id`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_fragments(&self, tenant_id: &str) -> Result<Vec<FragmentRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, tenant_id, slug, name, active_commit_id, lifecycle_state,
                        created_at, updated_at
                 FROM fragments WHERE tenant_id = $1 ORDER BY created_at, id",
                &[&tenant_id],
            )
            .await
            .map_err(map_pg_err)?;
        rows.iter().map(row_to_fragment).collect()
    }

    /// Fetches a fragment by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the fragment does not exist, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn get_fragment(&self, fragment_id: &str) -> Result<FragmentRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, tenant_id, slug, name, active_commit_id, lifecycle_state,
                        created_at, updated_at
                 FROM fragments WHERE id = $1",
                &[&fragment_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("fragment not found: {fragment_id}")))?;
        row_to_fragment(&row)
    }

    /// Lists the commits of `fragment_id`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_fragment_commits(
        &self,
        fragment_id: &str,
    ) -> Result<Vec<FragmentCommitRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, fragment_id, parent_commit_id, content_hash, lifecycle_state,
                        author_id, commit_message, created_at
                 FROM fragment_commits WHERE fragment_id = $1 ORDER BY created_at, id",
                &[&fragment_id],
            )
            .await
            .map_err(map_pg_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let hash_bytes: Vec<u8> = r.get(3);
            out.push(FragmentCommitRecord {
                id: r.get(0),
                fragment_id: r.get(1),
                parent_commit_id: r.get(2),
                content_hash_hex: encode_hex(&hash_bytes),
                lifecycle_state: LifecycleState::parse(r.get::<_, &str>(4))?,
                author_id: r.get(5),
                commit_message: r.get(6),
                created_at: r.get(7),
            });
        }
        Ok(out)
    }

    /// Creates an immutable fragment commit addressed by its 64-byte `SHA-512` `content_hash`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty IR, [`HubError::NotFound`] if the
    /// fragment does not exist, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_fragment_commit(
        &self,
        actor: &AuthenticatedPrincipal,
        fragment_id: &str,
        req: &CreateFragmentCommitRequest,
    ) -> Result<FragmentCommitRecord, HubError> {
        if req.ir_payload.is_empty() {
            return Err(HubError::InvalidInput(
                "fragment ir_payload must not be empty".to_owned(),
            ));
        }
        let payload_bytes = req.ir_payload.as_bytes();
        let content_hash = compute_content_hash(payload_bytes);
        let hash_slice: &[u8] = content_hash.as_bytes();
        let id = generate_id("fcm")?;
        let commit_message = req.commit_message.as_deref().unwrap_or("");
        let now = now_rfc3339();

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin create_fragment_commit tx: {err}")))?;
        tx.execute(
            "INSERT INTO fragment_commits (
                id, fragment_id, parent_commit_id, content_hash, ir_payload,
                author_id, commit_message, created_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            &[
                &id,
                &fragment_id,
                &req.parent_commit_id,
                &hash_slice,
                &payload_bytes,
                &actor.user_id,
                &commit_message,
                &now,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        if req.activate {
            tx.execute(
                "UPDATE fragments SET active_commit_id = $2, updated_at = $3 WHERE id = $1",
                &[&fragment_id, &id, &now],
            )
            .await
            .map_err(map_pg_err)?;
        }

        tx.commit().await.map_err(|err| {
            HubError::Database(format!("commit create_fragment_commit tx: {err}"))
        })?;

        Ok(FragmentCommitRecord {
            id,
            fragment_id: fragment_id.to_owned(),
            parent_commit_id: req.parent_commit_id.clone(),
            content_hash_hex: encode_hex(content_hash.as_bytes()),
            lifecycle_state: LifecycleState::Draft,
            author_id: actor.user_id.clone(),
            commit_message: commit_message.to_owned(),
            created_at: now,
        })
    }

    /// Declares a dependency from a template commit onto a fragment commit.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for an empty alias or [`HubError::Database`] on failure.
    pub async fn attach_template_fragment_dependency(
        &self,
        template_commit_id: &str,
        fragment_commit_id: &str,
        alias: &str,
    ) -> Result<(), HubError> {
        let alias = alias.trim();
        if alias.is_empty() {
            return Err(HubError::InvalidInput(
                "fragment dependency alias must not be empty".to_owned(),
            ));
        }
        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO fragment_dependencies (template_commit_id, fragment_commit_id, alias)
                 VALUES ($1, $2, $3)
                 ON CONFLICT DO NOTHING",
                &[&template_commit_id, &fragment_commit_id, &alias],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(())
    }

    /// Declares a transitive dependency from a parent fragment commit onto a child fragment commit.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for self-dependency or empty alias, or
    /// [`HubError::Database`] on failure.
    pub async fn attach_fragment_dependency(
        &self,
        parent_fragment_commit_id: &str,
        child_fragment_commit_id: &str,
        alias: &str,
    ) -> Result<(), HubError> {
        let alias = alias.trim();
        if alias.is_empty() {
            return Err(HubError::InvalidInput(
                "fragment dependency alias must not be empty".to_owned(),
            ));
        }
        if parent_fragment_commit_id == child_fragment_commit_id {
            return Err(HubError::InvalidInput(
                "fragment commit cannot depend on itself".to_owned(),
            ));
        }
        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO fragment_fragment_dependencies (
                    parent_fragment_commit_id, child_fragment_commit_id, alias
                 ) VALUES ($1, $2, $3)
                 ON CONFLICT DO NOTHING",
                &[
                    &parent_fragment_commit_id,
                    &child_fragment_commit_id,
                    &alias,
                ],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(())
    }
}

fn row_to_fragment(r: &tokio_postgres::Row) -> Result<FragmentRecord, HubError> {
    Ok(FragmentRecord {
        id: r.get(0),
        tenant_id: r.get(1),
        slug: r.get(2),
        name: r.get(3),
        active_commit_id: r.get(4),
        lifecycle_state: LifecycleState::parse(r.get::<_, &str>(5))?,
        created_at: r.get(6),
        updated_at: r.get(7),
    })
}
