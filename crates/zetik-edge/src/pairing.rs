//! Self-describing single-use connector pairing keys and RFC 4648 Base64 codecs.

// Rust guideline compliant 2026-12-08

use std::fmt::{Debug, Formatter};

use serde::{Deserialize, Serialize};

use crate::auth::{ApiKeyScope, hash_domain_32};
use crate::error::EdgeError;

/// Prefix shared by all self-describing single-use Zetik connector pairing keys.
pub const PAIRING_KEY_PREFIX: &str = "ztk_pair_";

/// Default lifetime of a single-use pairing key (15 minutes in milliseconds).
///
/// Short enough to limit exposure if pasted into a chat or ticket, while giving
/// an Odoo administrator ample time to complete 1-click pairing.
pub const DEFAULT_PAIRING_KEY_TTL_MS: i64 = 15 * 60 * 1_000;

/// Prefix shared by all HMAC-SHA256 webhook signing secrets issued during pairing.
pub const WEBHOOK_SECRET_PREFIX: &str = "whsec_";

/// Maximum allowed pairing key TTL (1 hour in milliseconds).
///
/// Prevents accidentally minting long-lived bootstrap tokens.
pub const MAX_PAIRING_KEY_TTL_MS: i64 = 60 * 60 * 1_000;

/// Self-describing JSON payload encoded inside a `ztk_pair_<base64url>` key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingPayload {
    /// Direct LAN base URL of the `zetik-edge` daemon.
    pub edge_url: String,
    /// Optional outbound cloud relay URL for Odoo.sh / Cloud mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    /// Stable identifier of the edge node.
    pub node_id: String,
    /// High-entropy single-use pairing token burned on exchange.
    pub token: String,
}

impl Debug for PairingPayload {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingPayload")
            .field("edge_url", &self.edge_url)
            .field("relay_url", &self.relay_url)
            .field("node_id", &self.node_id)
            .field("token", &"[REDACTED]")
            .finish()
    }
}

/// One-time response returned when an administrator mints a pairing key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuedPairingKey {
    /// Unique identifier of the stored pairing token record.
    pub id: String,
    /// Self-describing `ztk_pair_<base64url>` pairing key string.
    pub pairing_key: String,
    /// Stable identifier of the edge node.
    pub node_id: String,
    /// Direct LAN base URL encoded inside the pairing key.
    pub edge_url: String,
    /// Optional outbound cloud relay URL encoded inside the pairing key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    /// Expiration timestamp in RFC 3339 UTC format.
    pub expires_at: String,
    /// Expiration timestamp in Unix milliseconds.
    pub expires_at_ms: i64,
}

impl Debug for IssuedPairingKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedPairingKey")
            .field("id", &self.id)
            .field("pairing_key", &"[REDACTED]")
            .field("node_id", &self.node_id)
            .field("edge_url", &self.edge_url)
            .field("relay_url", &self.relay_url)
            .field("expires_at", &self.expires_at)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

/// Response returned by `POST /api/v1/auth/pair` after burning a pairing token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairExchangeResponse {
    /// Stable identifier of the paired edge node.
    pub node_id: String,
    /// Direct LAN base URL of the paired edge node.
    pub edge_url: String,
    /// Optional outbound cloud relay URL of the paired edge node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    /// Newly minted `connector`-scoped Bearer API key (`ztk_...`).
    pub api_key: String,
    /// Persistent identifier of the minted API key record.
    pub api_key_id: String,
    /// Granted authorization scope (`connector`).
    pub scope: ApiKeyScope,
    /// Newly minted HMAC-SHA256 webhook signing secret (`whsec_...`).
    pub webhook_secret: String,
}

impl Debug for PairExchangeResponse {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairExchangeResponse")
            .field("node_id", &self.node_id)
            .field("edge_url", &self.edge_url)
            .field("relay_url", &self.relay_url)
            .field("api_key", &"[REDACTED]")
            .field("api_key_id", &self.api_key_id)
            .field("scope", &self.scope)
            .field("webhook_secret", &"[REDACTED]")
            .finish()
    }
}

/// Encodes `payload` into a `ztk_pair_<base64url>` self-describing pairing key.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if JSON serialization fails.
pub fn encode_pairing_key(payload: &PairingPayload) -> Result<String, EdgeError> {
    let json_bytes = serde_json::to_vec(payload)
        .map_err(|err| EdgeError::BadRequest(format!("failed to encode pairing payload: {err}")))?;
    Ok(format!(
        "{PAIRING_KEY_PREFIX}{}",
        encode_base64url_nopad(&json_bytes)
    ))
}

/// Decodes a `ztk_pair_<base64url>` pairing key into its [`PairingPayload`].
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if the prefix, Base64url encoding, or JSON
/// payload is malformed, or if required fields are empty.
pub fn decode_pairing_key(raw: &str) -> Result<PairingPayload, EdgeError> {
    let trimmed = raw.trim();
    let encoded = trimmed.strip_prefix(PAIRING_KEY_PREFIX).ok_or_else(|| {
        EdgeError::BadRequest(format!(
            "pairing key must start with `{PAIRING_KEY_PREFIX}`"
        ))
    })?;
    let bytes = decode_base64url_nopad(encoded)?;
    let payload: PairingPayload = serde_json::from_slice(&bytes)
        .map_err(|err| EdgeError::BadRequest(format!("invalid pairing key JSON payload: {err}")))?;
    if payload.token.trim().is_empty() || payload.node_id.trim().is_empty() {
        return Err(EdgeError::BadRequest(
            "pairing key payload must contain non-empty node_id and token".to_owned(),
        ));
    }
    Ok(payload)
}

/// Computes the 32-byte domain-separated digest of a single-use pairing token.
#[must_use]
pub(crate) fn hash_pairing_token(token: &str) -> [u8; 32] {
    hash_domain_32(b"zetik:edge:pairing-token:v1:", token.as_bytes())
}

const B64_URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const B64_STD_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encodes `bytes` using RFC 4648 Section 5 Base64url without `=` padding.
#[must_use]
pub(crate) fn encode_base64url_nopad(bytes: &[u8]) -> String {
    encode_base64_with(bytes, B64_URL_ALPHABET, false)
}

/// Encodes `bytes` using RFC 4648 Section 4 standard Base64 with `=` padding.
#[must_use]
pub(crate) fn encode_base64_std(bytes: &[u8]) -> String {
    encode_base64_with(bytes, B64_STD_ALPHABET, true)
}

fn encode_base64_with(bytes: &[u8], alphabet: &[u8; 64], pad: bool) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);

        let i0 = usize::from(b0 >> 2);
        let i1 = usize::from(((b0 & 0x03) << 4) | (b1 >> 4));
        let i2 = usize::from(((b1 & 0x0f) << 2) | (b2 >> 6));
        let i3 = usize::from(b2 & 0x3f);

        out.push(char::from(alphabet[i0]));
        out.push(char::from(alphabet[i1]));
        if chunk.len() > 1 {
            out.push(char::from(alphabet[i2]));
        } else if pad {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(alphabet[i3]));
        } else if pad {
            out.push('=');
        }
    }
    out
}

/// Decodes an RFC 4648 Section 5 Base64url string (padding optional).
pub(crate) fn decode_base64url_nopad(input: &str) -> Result<Vec<u8>, EdgeError> {
    let clean = input.trim_end_matches('=');
    let raw = clean.as_bytes();
    if raw.len() % 4 == 1 {
        return Err(EdgeError::BadRequest(
            "invalid Base64url length in pairing key".to_owned(),
        ));
    }

    let mut out = Vec::with_capacity((raw.len() * 3) / 4);
    let mut idx = 0_usize;
    while idx < raw.len() {
        let rem = raw.len() - idx;
        let v0 = decode_b64url_byte(raw[idx])?;
        let v1 = decode_b64url_byte(raw[idx + 1])?;
        out.push((v0 << 2) | (v1 >> 4));
        if rem >= 3 {
            let v2 = decode_b64url_byte(raw[idx + 2])?;
            out.push((v1 << 4) | (v2 >> 2));
            if rem >= 4 {
                let v3 = decode_b64url_byte(raw[idx + 3])?;
                out.push((v2 << 6) | v3);
            }
        }
        idx += 4;
    }
    Ok(out)
}

fn decode_b64url_byte(byte: u8) -> Result<u8, EdgeError> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'-' => Ok(62),
        b'_' => Ok(63),
        other => Err(EdgeError::BadRequest(format!(
            "invalid Base64url byte 0x{other:02x} in pairing key"
        ))),
    }
}
