//! Stateless in-memory rendezvous registry with TTL, rate limiting, and 5-failure revocation.

// Rust guideline compliant 2026-12-08

use std::collections::{BTreeMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use tokio::sync::{oneshot, watch};
use zetik_crypto::constant_time_eq_bytes;

use crate::clock::RelayClock;
use crate::code::RendezvousCode;
use crate::error::RelayError;

/// Maximum time a generated `ZTK-XXX-YYY` code remains valid before pairing (10 minutes).
///
/// Enforces EPIC 1.6 short-lived rendezvous pairing window.
pub const PAIRING_TTL_MS: i64 = 10 * 60 * 1_000;

/// Default maximum duration of a paired support session (2 hours).
///
/// Extendable by the client administrator via the authenticated extend endpoint.
pub const DEFAULT_MAX_SESSION_DURATION_MS: i64 = 2 * 60 * 60 * 1_000;

/// Anti-brute-force rolling window length in milliseconds (60 seconds).
pub const RATE_LIMIT_WINDOW_MS: i64 = 60 * 1_000;

/// Maximum pairing attempts permitted from a single client IP per minute.
pub const MAX_ATTEMPTS_PER_IP_PER_MINUTE: usize = 3;

/// Number of failed pairing attempts that triggers automatic revocation of pending codes.
pub const MAX_FAILED_ATTEMPTS_BEFORE_REVOCATION: u32 = 5;

/// Runtime policy configuration for `zetik-relay`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayConfig {
    /// Pairing TTL in milliseconds (defaults to [`PAIRING_TTL_MS`]).
    pub pairing_ttl_ms: i64,
    /// Default max session duration in milliseconds (defaults to [`DEFAULT_MAX_SESSION_DURATION_MS`]).
    pub max_session_duration_ms: i64,
    /// Rolling per-IP rate-limit window in milliseconds (defaults to [`RATE_LIMIT_WINDOW_MS`]).
    pub rate_limit_window_ms: i64,
    /// Max join attempts per IP per window (defaults to [`MAX_ATTEMPTS_PER_IP_PER_MINUTE`]).
    pub max_attempts_per_ip: usize,
    /// Failed attempts before automatic code revocation (defaults to [`MAX_FAILED_ATTEMPTS_BEFORE_REVOCATION`]).
    pub max_failed_attempts: u32,
    /// Timeout in milliseconds for proxied ERP node requests (defaults to 30 seconds).
    pub node_proxy_timeout_ms: u64,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            pairing_ttl_ms: PAIRING_TTL_MS,
            max_session_duration_ms: DEFAULT_MAX_SESSION_DURATION_MS,
            rate_limit_window_ms: RATE_LIMIT_WINDOW_MS,
            max_attempts_per_ip: MAX_ATTEMPTS_PER_IP_PER_MINUTE,
            max_failed_attempts: MAX_FAILED_ATTEMPTS_BEFORE_REVOCATION,
            node_proxy_timeout_ms: crate::node_tunnel::DEFAULT_NODE_PROXY_TIMEOUT_MS,
        }
    }
}

/// Registration receipt returned when a `zetik-edge` host opens a rendezvous slot.
pub struct HostRegistration {
    /// Registered `ZTK-XXX-YYY` rendezvous code.
    pub code: RendezvousCode,
    /// Opaque hex token authorizing the client admin to extend this session.
    pub extend_token: String,
    /// Unix timestamp (ms) when the pairing window expires.
    pub pairing_expires_at_ms: i64,
    /// Receiver notified when a support peer pairs with this slot.
    pub(crate) paired_rx: oneshot::Receiver<PairedSessionTicket>,
}

impl std::fmt::Debug for HostRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostRegistration")
            .field("code", &self.code)
            .field("extend_token", &"[REDACTED]")
            .field("pairing_expires_at_ms", &self.pairing_expires_at_ms)
            .finish_non_exhaustive()
    }
}

/// Ticket handed to both peers upon successful single-use pairing.
#[derive(Debug)]
pub struct PairedSessionTicket {
    /// Session expiration timestamp in Unix milliseconds.
    pub expires_at_ms: i64,
    /// Watch receiver delivering updated expiration timestamps on admin extension.
    pub(crate) deadline_rx: watch::Receiver<i64>,
}

enum SlotState {
    Pending {
        extend_token: String,
        pairing_expires_at_ms: i64,
        extra_session_ms: i64,
        failed_attempts: u32,
        paired_tx: Option<oneshot::Sender<PairedSessionTicket>>,
    },
    Active {
        extend_token: String,
        expires_at_ms: i64,
        deadline_tx: watch::Sender<i64>,
    },
    Revoked,
    Expired,
    Closed,
}

struct RegistryInner {
    slots: BTreeMap<RendezvousCode, SlotState>,
    ip_attempts: BTreeMap<IpAddr, VecDeque<i64>>,
}

/// Thread-safe ephemeral rendezvous registry enforcing TTL, rate limiting, and revocation.
#[derive(Clone)]
pub struct RelayRegistry {
    clock: Arc<dyn RelayClock>,
    config: RelayConfig,
    inner: Arc<Mutex<RegistryInner>>,
}

impl std::fmt::Debug for RelayRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayRegistry")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl RelayRegistry {
    /// Creates a new stateless in-memory [`RelayRegistry`] backed by `clock` and `config`.
    #[must_use]
    pub fn new(clock: Arc<dyn RelayClock>, config: RelayConfig) -> Self {
        Self {
            clock,
            config,
            inner: Arc::new(Mutex::new(RegistryInner {
                slots: BTreeMap::new(),
                ip_attempts: BTreeMap::new(),
            })),
        }
    }

    /// Returns the active [`RelayConfig`].
    #[must_use]
    pub const fn config(&self) -> &RelayConfig {
        &self.config
    }

    /// Returns the current clock timestamp in Unix milliseconds.
    #[must_use]
    pub fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    /// Registers a waiting host slot for `code` and returns its [`HostRegistration`].
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::CodeAlreadyRegistered`] if `code` is already present,
    /// or [`RelayError::RngFailure`] if generating the extend token fails.
    pub fn register_host(&self, code: RendezvousCode) -> Result<HostRegistration, RelayError> {
        let now = self.clock.now_ms();
        let extend_token = generate_hex_token_32()?;
        let pairing_expires_at_ms = now.saturating_add(self.config.pairing_ttl_ms);
        let (paired_tx, paired_rx) = oneshot::channel();

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(existing) = guard.slots.get(&code)
            && !matches!(existing, SlotState::Closed)
        {
            return Err(RelayError::CodeAlreadyRegistered);
        }

        guard.slots.insert(
            code.clone(),
            SlotState::Pending {
                extend_token: extend_token.clone(),
                pairing_expires_at_ms,
                extra_session_ms: 0,
                failed_attempts: 0,
                paired_tx: Some(paired_tx),
            },
        );

        Ok(HostRegistration {
            code,
            extend_token,
            pairing_expires_at_ms,
            paired_rx,
        })
    }

    /// Attempts to pair a support client from `client_ip` with waiting code `code`.
    ///
    /// Enforces the 3 attempts/IP/min rate limit, 10-minute pairing TTL, single-use
    /// consumption, and automatic revocation after 5 failed attempts.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::RateLimited`], [`RelayError::CodeRevoked`],
    /// [`RelayError::CodeExpired`], [`RelayError::CodeAlreadyUsed`], or
    /// [`RelayError::CodeNotFound`].
    pub fn try_join(
        &self,
        code: &RendezvousCode,
        client_ip: IpAddr,
    ) -> Result<PairedSessionTicket, RelayError> {
        let now = self.clock.now_ms();
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        // 1. Enforce per-IP sliding-window rate limit (3 attempts / IP / min).
        let window_start = now.saturating_sub(self.config.rate_limit_window_ms);
        let attempts = guard.ip_attempts.entry(client_ip).or_default();
        while let Some(&front) = attempts.front() {
            if front < window_start {
                attempts.pop_front();
            } else {
                break;
            }
        }
        if attempts.len() >= self.config.max_attempts_per_ip {
            return Err(RelayError::RateLimited);
        }
        attempts.push_back(now);

        // 2. Inspect target slot state.
        let outcome = match guard.slots.get_mut(code) {
            None => Err(RelayError::CodeNotFound),
            Some(SlotState::Revoked) => Err(RelayError::CodeRevoked),
            Some(SlotState::Expired) => Err(RelayError::CodeExpired),
            Some(SlotState::Active { .. } | SlotState::Closed) => Err(RelayError::CodeAlreadyUsed),
            Some(slot @ SlotState::Pending { .. }) => {
                let is_expired = matches!(
                    slot,
                    SlotState::Pending {
                        pairing_expires_at_ms,
                        ..
                    } if now > *pairing_expires_at_ms
                );
                if is_expired {
                    *slot = SlotState::Expired;
                    Err(RelayError::CodeExpired)
                } else {
                    let prev = std::mem::replace(slot, SlotState::Closed);
                    if let SlotState::Pending {
                        extend_token,
                        extra_session_ms,
                        mut paired_tx,
                        ..
                    } = prev
                    {
                        let expires_at_ms = now
                            .saturating_add(self.config.max_session_duration_ms)
                            .saturating_add(extra_session_ms);
                        let (deadline_tx, deadline_rx_support) = watch::channel(expires_at_ms);
                        let deadline_rx_host = deadline_tx.subscribe();
                        if let Some(tx) = paired_tx.take() {
                            let _ = tx.send(PairedSessionTicket {
                                expires_at_ms,
                                deadline_rx: deadline_rx_host,
                            });
                        }
                        *slot = SlotState::Active {
                            extend_token,
                            expires_at_ms,
                            deadline_tx,
                        };
                        Ok(PairedSessionTicket {
                            expires_at_ms,
                            deadline_rx: deadline_rx_support,
                        })
                    } else {
                        Err(RelayError::CodeNotFound)
                    }
                }
            }
        };

        // 3. On invalid-code probe, increment failure count on all active pending slots;
        //    revoke any pending slot that reaches 5 failed attempts.
        if matches!(outcome, Err(RelayError::CodeNotFound)) {
            let max_failures = self.config.max_failed_attempts;
            for slot in guard.slots.values_mut() {
                if let SlotState::Pending {
                    failed_attempts, ..
                } = slot
                {
                    *failed_attempts = failed_attempts.saturating_add(1);
                    if *failed_attempts >= max_failures {
                        *slot = SlotState::Revoked;
                    }
                }
            }
        }

        outcome
    }

    /// Extends an active paired session's deadline by `extra_ms` milliseconds.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::UnauthorizedExtension`] if the session is not active or
    /// `extend_token` does not match in constant time.
    pub fn extend_session(
        &self,
        code: &RendezvousCode,
        extend_token: &str,
        extra_ms: i64,
    ) -> Result<i64, RelayError> {
        if extra_ms <= 0 {
            return Err(RelayError::UnauthorizedExtension);
        }
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match guard.slots.get_mut(code) {
            Some(SlotState::Active {
                extend_token: stored_token,
                expires_at_ms,
                deadline_tx,
            }) => {
                if !constant_time_eq_bytes(stored_token.as_bytes(), extend_token.as_bytes()) {
                    return Err(RelayError::UnauthorizedExtension);
                }
                let new_expiry = expires_at_ms.saturating_add(extra_ms);
                *expires_at_ms = new_expiry;
                let _ = deadline_tx.send(new_expiry);
                Ok(new_expiry)
            }
            Some(SlotState::Pending {
                extend_token: stored_token,
                extra_session_ms,
                ..
            }) => {
                if !constant_time_eq_bytes(stored_token.as_bytes(), extend_token.as_bytes()) {
                    return Err(RelayError::UnauthorizedExtension);
                }
                *extra_session_ms = extra_session_ms.saturating_add(extra_ms);
                let projected_expiry = self
                    .clock
                    .now_ms()
                    .saturating_add(self.config.max_session_duration_ms)
                    .saturating_add(*extra_session_ms);
                Ok(projected_expiry)
            }
            _ => Err(RelayError::UnauthorizedExtension),
        }
    }

    /// Marks a slot as closed once the host disconnects or the session terminates.
    pub fn close_slot(&self, code: &RendezvousCode) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(slot) = guard.slots.get_mut(code)
            && !matches!(slot, SlotState::Revoked | SlotState::Expired)
        {
            *slot = SlotState::Closed;
        }
    }
}

fn generate_hex_token_32() -> Result<String, RelayError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| RelayError::RngFailure)?;
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}
