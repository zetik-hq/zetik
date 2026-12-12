//! Axum REST handlers previewing and applying Cold Root signed `.zfix` patches.
//!
//! Both routes need the Admin scope and the [`EdgeCapability::AirGapDiagnostics`]
//! capability, which only the Enterprise edition enables. A preview hands out a
//! single-use token bound to the SHA-512 digest of the file; the apply must
//! present that token with the same file.
//!
//! An Edge configured with a replicated write port (an HA Cluster voter) refuses
//! both routes with 409 Conflict: the apply writes the local SQLite store only and
//! would leave the other voters behind.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::sync::Mutex;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use serde::Serialize;
use tracing::{Level, event};
use zetik_assist::{VerifiedZfix, verify_zfix};

use crate::auth::{ApiKeyScope, AuthPrincipal, encode_hex, random_bytes};
use crate::entitlement::EdgeCapability;
use crate::error::EdgeError;
use crate::server::{ApiResult, EdgeServer};
use crate::zfix::{ZfixChange, ZfixImportedCommit};

/// Header carrying the token a `.zfix` preview returned.
pub(crate) const ZFIX_TOKEN_HEADER: &str = "x-zetik-zfix-token";

/// Lifetime of a preview token.
pub(crate) const ZFIX_TOKEN_TTL_MS: i64 = 5 * 60 * 1000;

/// Most preview tokens held at once; the soonest-expiring one is evicted past it.
pub(crate) const MAX_ZFIX_PENDING_TOKENS: usize = 16;

const ZFIX_FEATURE: &str = ".zfix configuration patches";

/// Pending preview tokens, keyed by token, holding the bound digest and expiry.
#[derive(Default)]
pub(crate) struct ZfixTokens {
    pending: Mutex<BTreeMap<String, ([u8; 64], i64)>>,
}

impl ZfixTokens {
    fn issue(&self, digest: [u8; 64], now_ms: i64) -> Result<(String, i64), EdgeError> {
        let token = encode_hex(&random_bytes::<32>()?);
        let expires_at = now_ms.saturating_add(ZFIX_TOKEN_TTL_MS);
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| EdgeError::Internal("zfix token store poisoned".to_owned()))?;
        pending.retain(|_, (_, expiry)| *expiry > now_ms);
        while pending.len() >= MAX_ZFIX_PENDING_TOKENS {
            let soonest = pending
                .iter()
                .min_by_key(|(_, (_, expiry))| *expiry)
                .map(|(key, _)| key.clone());
            match soonest {
                Some(key) => {
                    let _ = pending.remove(&key);
                }
                None => break,
            }
        }
        let _ = pending.insert(token.clone(), (digest, expires_at));
        Ok((token, expires_at))
    }

    /// Removes `token` and checks it was live and bound to `digest`.
    fn consume(&self, token: &str, digest: &[u8; 64], now_ms: i64) -> Result<(), EdgeError> {
        let entry = self
            .pending
            .lock()
            .map_err(|_| EdgeError::Internal("zfix token store poisoned".to_owned()))?
            .remove(token);
        let Some((bound, expires_at)) = entry else {
            return Err(EdgeError::Conflict(
                ".zfix token is unknown or was already used".to_owned(),
            ));
        };
        if expires_at <= now_ms {
            return Err(EdgeError::Conflict(".zfix token expired".to_owned()));
        }
        if &bound != digest {
            return Err(EdgeError::Conflict(
                ".zfix token was issued for a different file".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Attaches the `.zfix` preview and apply routes.
pub(crate) fn with_zfix_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route("/api/v1/airgap/zfix/preview", post(preview_handler))
        .route("/api/v1/airgap/zfix/apply", post(apply_handler))
}

impl EdgeServer {
    /// Authenticates an administrator, checks the capability and verifies the file.
    async fn authorize_zfix(
        &self,
        headers: &HeaderMap,
        body: Bytes,
    ) -> Result<(AuthPrincipal, VerifiedZfix), EdgeError> {
        let principal = self.authenticate_request(headers)?;
        principal.require_scope(ApiKeyScope::Admin)?;
        self.require_capability(EdgeCapability::AirGapDiagnostics, ZFIX_FEATURE)?;
        if self.replicated_write_port().is_some() {
            // The apply writes the local store only; on an HA Cluster voter it would
            // diverge from the other voters, so refuse it until it is replicated.
            return Err(EdgeError::Conflict(
                ".zfix patches are not supported on an HA Cluster voter: the apply is not \
                 replicated; apply the patch on a standalone Edge"
                    .to_owned(),
            ));
        }
        let Some(root) = self.zfix_cold_root().cloned() else {
            return Err(EdgeError::ServiceUnavailable(
                "no Cold Root key is configured for .zfix patches".to_owned(),
            ));
        };
        let now_ms = self.now_unix_ms();
        let node_id = self.node_id();
        let verified =
            tokio::task::spawn_blocking(move || verify_zfix(&body, &root, now_ms, &node_id))
                .await
                .map_err(|err| {
                    EdgeError::Internal(format!(".zfix verification task failed: {err}"))
                })?
                .map_err(|err| EdgeError::BadRequest(format!("rejected .zfix patch: {err}")))?;
        Ok((principal, verified))
    }
}

/// Not `Debug`: it carries the single-use apply token.
#[derive(Serialize)]
struct ZfixPreviewResponse {
    patch_id: String,
    summary: String,
    digest_sha512: String,
    token: String,
    token_expires_at_unix_ms: i64,
    changes: Vec<ZfixChange>,
}

#[derive(Debug, Serialize)]
struct ZfixApplyResponse {
    patch_id: String,
    digest_sha512: String,
    ledger_seq_no: u64,
    changes: Vec<ZfixChange>,
    imported_commits: Vec<ZfixImportedCommit>,
}

async fn preview_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<ZfixPreviewResponse>> {
    let (_, verified) = server.authorize_zfix(&headers, body).await?;
    let changes = server.store().preview_zfix_patch(&verified)?;
    let (token, expires_at) = server
        .zfix_tokens()
        .issue(*verified.digest(), server.now_unix_ms())?;
    Ok(Json(ZfixPreviewResponse {
        patch_id: verified.patch().patch_id.clone(),
        summary: verified.patch().summary.clone(),
        digest_sha512: verified.digest_hex(),
        token,
        token_expires_at_unix_ms: expires_at,
        changes,
    }))
}

async fn apply_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<ZfixApplyResponse>> {
    let (principal, verified) = server.authorize_zfix(&headers, body).await?;
    let Some(token) = headers
        .get(ZFIX_TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
    else {
        return Err(EdgeError::BadRequest(format!(
            "missing `{ZFIX_TOKEN_HEADER}` header; preview the patch first"
        ))
        .into());
    };
    server
        .zfix_tokens()
        .consume(token, verified.digest(), server.now_unix_ms())?;
    let report = server
        .store()
        .apply_zfix_patch(&verified, &principal.actor_id)?;

    for pool_id in &report.touched_pool_ids {
        if let Err(err) = server.rebuild_pool_spooler(pool_id).await {
            event!(Level::WARN, pool_id = %pool_id, error = %err, "failed to rebuild spooler after .zfix apply");
        }
    }
    if report.watched_folders_changed {
        server.notify_watched_folder_reload().await;
    }
    if report.mqtt_changed {
        server.reload_mqtt_bridges().await;
    }
    event!(
        Level::INFO,
        patch_id = %report.patch_id,
        digest = %report.digest_sha512,
        actor_id = %principal.actor_id,
        "applied .zfix configuration patch"
    );

    Ok(Json(ZfixApplyResponse {
        patch_id: report.patch_id,
        digest_sha512: report.digest_sha512,
        ledger_seq_no: report.ledger_seq_no,
        changes: report.changes,
        imported_commits: report.imported_commits,
    }))
}
