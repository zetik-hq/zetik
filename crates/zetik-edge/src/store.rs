//! SQLite WAL persistence with a dedicated single-writer actor and parallel reader pool.

// Rust guideline compliant 2026-12-08

use std::fmt::{Debug, Formatter};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use zetik_crypto::{CompositeSigningKey, CompositeVerifyingKey, SuiteId};

use crate::auth::encode_hex;
use crate::clock::Clock;
use crate::error::EdgeError;
use crate::ledger::{
    DEFAULT_SEAL_EVERY_ENTRIES, DEFAULT_SEAL_INTERVAL_MS, LedgerEntry, LedgerEventInput,
    LedgerHeadState, LedgerVerificationReport, SealReason, append_entry_in_tx,
    append_seal_checkpoint_in_tx, load_ledger_head, read_entries_from_conn,
    verify_ledger_from_conn,
};
use crate::migrations::apply_migrations;
use crate::ports::{
    DomainMutation, DomainMutationHook, LocalSerialPoolPolicy, NoopDomainMutationHook,
    SerialPoolPolicy,
};

/// Default number of parallel read-only WAL connections in the reader pool.
///
/// Four readers allow concurrent supervision UI, API reads, and ledger verification
/// without contending with the dedicated single-writer actor.
const DEFAULT_READER_POOL_SIZE: usize = 4;

/// Default SQLite busy timeout in milliseconds.
///
/// Paired with the single-writer actor (`BEGIN IMMEDIATE`), this absorbs brief
/// WAL checkpoint contention under burst load without surfacing `SQLITE_BUSY`.
const DEFAULT_BUSY_TIMEOUT_MS: u64 = 5_000;

/// Maximum poll slice for the writer thread's periodic seal check.
///
/// Bounded to 250 ms so shutdown signals and time-based seals remain responsive.
const WRITER_POLL_CAP_MS: u64 = 250;

/// Name of the directory, beside the database file, holding raw shadow capture streams.
const SHADOW_CAPTURE_DIR_NAME: &str = "shadow-captures";

/// Configuration for opening an [`EdgeStore`].
#[derive(Debug, Clone)]
pub struct EdgeStoreConfig {
    /// Filesystem path to the SQLite WAL database file.
    pub path: PathBuf,
    /// Number of parallel read-only WAL reader connections.
    pub reader_pool_size: usize,
    /// Number of ledger entries between automatic PQC seals.
    pub seal_every_entries: u64,
    /// Maximum wall-clock milliseconds between automatic PQC seals.
    pub seal_interval_ms: i64,
    /// SQLite busy timeout in milliseconds.
    pub busy_timeout_ms: u64,
    /// Neutral hook intercepting critical domain mutations around SQLite commit.
    pub mutation_hook: Arc<dyn DomainMutationHook>,
    /// Neutral policy deciding whether serial pools are local or Hub-managed.
    pub serial_pool_policy: Arc<dyn SerialPoolPolicy>,
}

impl EdgeStoreConfig {
    /// Creates a configuration targeting `path` with production defaults.
    #[must_use]
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            reader_pool_size: DEFAULT_READER_POOL_SIZE,
            seal_every_entries: DEFAULT_SEAL_EVERY_ENTRIES,
            seal_interval_ms: DEFAULT_SEAL_INTERVAL_MS,
            busy_timeout_ms: DEFAULT_BUSY_TIMEOUT_MS,
            mutation_hook: Arc::new(NoopDomainMutationHook),
            serial_pool_policy: Arc::new(LocalSerialPoolPolicy),
        }
    }

    fn validate(&self) -> Result<(), EdgeError> {
        if self.path.as_os_str().is_empty() {
            return Err(EdgeError::InvalidConfig(
                "database path must not be empty".to_owned(),
            ));
        }
        if self.reader_pool_size == 0 {
            return Err(EdgeError::InvalidConfig(
                "reader_pool_size must be at least 1".to_owned(),
            ));
        }
        if self.seal_every_entries == 0 {
            return Err(EdgeError::InvalidConfig(
                "seal_every_entries must be at least 1".to_owned(),
            ));
        }
        if self.seal_interval_ms <= 0 {
            return Err(EdgeError::InvalidConfig(
                "seal_interval_ms must be positive".to_owned(),
            ));
        }
        Ok(())
    }
}

type WriteClosure = Box<
    dyn FnOnce(&mut Connection, &mut LedgerHeadState, i64, u64, i64, &CompositeSigningKey) + Send,
>;

enum WriterCommand {
    AppendLedger {
        event: LedgerEventInput,
        reply: mpsc::SyncSender<Result<LedgerEntry, EdgeError>>,
    },
    CustomWrite {
        op: WriteClosure,
    },
    SealNow {
        reason: SealReason,
        only_if_unsealed: bool,
        reply: mpsc::SyncSender<Result<Option<LedgerEntry>, EdgeError>>,
    },
    SealIfDue {
        reply: mpsc::SyncSender<Result<Option<LedgerEntry>, EdgeError>>,
    },
    Shutdown {
        reply: mpsc::SyncSender<Result<Option<LedgerEntry>, EdgeError>>,
    },
}

struct ReaderPool {
    conns: Mutex<Vec<Connection>>,
    available: Condvar,
}

impl ReaderPool {
    fn open(path: &Path, size: usize, busy_timeout_ms: u64) -> Result<Self, EdgeError> {
        let mut conns = Vec::with_capacity(size);
        for _ in 0..size {
            let conn = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|err| EdgeError::Storage(format!("failed to open WAL reader: {err}")))?;
            conn.busy_timeout(Duration::from_millis(busy_timeout_ms))
                .map_err(|err| {
                    EdgeError::Storage(format!("failed to set reader busy_timeout: {err}"))
                })?;
            conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA query_only = ON;")
                .map_err(|err| {
                    EdgeError::Storage(format!("failed to configure WAL reader pragmas: {err}"))
                })?;
            conns.push(conn);
        }
        Ok(Self {
            conns: Mutex::new(conns),
            available: Condvar::new(),
        })
    }

    fn with_conn<T>(
        &self,
        op: impl FnOnce(&Connection) -> Result<T, EdgeError>,
    ) -> Result<T, EdgeError> {
        let conn = {
            let mut guard = self
                .conns
                .lock()
                .map_err(|_| EdgeError::Storage("reader pool lock poisoned".to_owned()))?;
            loop {
                if let Some(c) = guard.pop() {
                    break c;
                }
                guard = self
                    .available
                    .wait(guard)
                    .map_err(|_| EdgeError::Storage("reader pool condvar poisoned".to_owned()))?;
            }
        };

        let result = op(&conn);

        if let Ok(mut guard) = self.conns.lock() {
            guard.push(conn);
            self.available.notify_one();
        }
        result
    }
}

struct EdgeStoreInner {
    writer_tx: Mutex<Option<mpsc::Sender<WriterCommand>>>,
    writer_join: Mutex<Option<JoinHandle<()>>>,
    readers: ReaderPool,
    verifying_key: CompositeVerifyingKey,
    shadow_capture_dir: PathBuf,
    mutation_hook: Arc<dyn DomainMutationHook>,
    serial_pool_policy: Arc<dyn SerialPoolPolicy>,
}

impl Drop for EdgeStoreInner {
    fn drop(&mut self) {
        let sender = self.writer_tx.lock().ok().and_then(|mut g| g.take());
        if let Some(tx) = sender {
            let (reply_tx, reply_rx) = mpsc::sync_channel(1);
            if tx.send(WriterCommand::Shutdown { reply: reply_tx }).is_ok() {
                let _ = reply_rx.recv();
            }
        }
        if let Ok(mut handle_guard) = self.writer_join.lock()
            && let Some(handle) = handle_guard.take()
        {
            let _ = handle.join();
        }
    }
}

/// Thread-safe handle to the embedded `zetik-edge` SQLite WAL store.
///
/// All mutations execute sequentially through a dedicated single-writer actor
/// using `BEGIN IMMEDIATE` transactions, while reads run in parallel over pooled
/// WAL reader connections.
#[derive(Clone)]
pub struct EdgeStore {
    inner: Arc<EdgeStoreInner>,
}

impl Debug for EdgeStore {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgeStore")
            .field("seal_suite", &self.inner.verifying_key.suite())
            .finish()
    }
}

impl EdgeStore {
    /// Opens or initializes the SQLite WAL database and starts the writer actor.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::InvalidConfig`] on invalid configuration or unsupported signing suite,
    /// [`EdgeError::MigrationFailed`] if embedded migrations fail, or [`EdgeError::Storage`] on
    /// SQLite errors.
    pub fn open(
        config: &EdgeStoreConfig,
        signing_key: CompositeSigningKey,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, EdgeError> {
        config.validate()?;
        if signing_key.suite() != SuiteId::Ed25519MlDsa65 {
            return Err(EdgeError::InvalidConfig(format!(
                "print_ledger sealing requires Ed25519+ML-DSA-65, got {}",
                signing_key.suite()
            )));
        }

        let mut writer_conn = Connection::open_with_flags(
            &config.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|err| EdgeError::Storage(format!("failed to open SQLite writer: {err}")))?;

        writer_conn
            .busy_timeout(Duration::from_millis(config.busy_timeout_ms))
            .map_err(|err| {
                EdgeError::Storage(format!("failed to set writer busy_timeout: {err}"))
            })?;

        writer_conn
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = NORMAL;
                 PRAGMA foreign_keys = ON;",
            )
            .map_err(|err| EdgeError::Storage(format!("failed to enable WAL mode: {err}")))?;

        let now_ms = clock.now_unix_ms();
        let _ = apply_migrations(&mut writer_conn, now_ms)?;
        let head = load_ledger_head(&writer_conn, now_ms)?;

        let readers = ReaderPool::open(
            &config.path,
            config.reader_pool_size,
            config.busy_timeout_ms,
        )?;
        let verifying_key = signing_key.verifying_key();
        let shadow_capture_dir = config
            .path
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join(SHADOW_CAPTURE_DIR_NAME);

        let (tx, rx) = mpsc::channel::<WriterCommand>();
        let seal_every_entries = config.seal_every_entries;
        let seal_interval_ms = config.seal_interval_ms;
        let mutation_hook = config.mutation_hook.clone();
        let writer_hook = mutation_hook.clone();
        let serial_pool_policy = config.serial_pool_policy.clone();

        let join_handle = thread::Builder::new()
            .name("zetik-edge-sqlite-writer".to_owned())
            .spawn(move || {
                run_writer_actor(
                    writer_conn,
                    head,
                    &signing_key,
                    clock.as_ref(),
                    seal_every_entries,
                    seal_interval_ms,
                    writer_hook.as_ref(),
                    &rx,
                );
            })?;

        Ok(Self {
            inner: Arc::new(EdgeStoreInner {
                writer_tx: Mutex::new(Some(tx)),
                writer_join: Mutex::new(Some(join_handle)),
                readers,
                verifying_key,
                shadow_capture_dir,
                mutation_hook,
                serial_pool_policy,
            }),
        })
    }

    /// Returns the directory holding raw shadow capture streams named by `SHA-256`.
    ///
    /// It sits beside the database file and is created by the first capture.
    #[must_use]
    pub fn shadow_capture_dir(&self) -> &Path {
        &self.inner.shadow_capture_dir
    }

    /// Returns the public composite verifying key used to seal `print_ledger`.
    #[must_use]
    pub fn verifying_key(&self) -> CompositeVerifyingKey {
        self.inner.verifying_key.clone()
    }

    /// Returns the active SQLite journal mode reported by a WAL reader.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if the pragma query fails.
    pub fn journal_mode(&self) -> Result<String, EdgeError> {
        self.inner.readers.with_conn(|conn| {
            conn.query_row("PRAGMA journal_mode", [], |row| row.get(0))
                .map_err(|err| EdgeError::Storage(format!("failed to read journal_mode: {err}")))
        })
    }

    /// Returns the highest applied schema migration version.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if querying `schema_migrations` fails.
    pub fn schema_version(&self) -> Result<u32, EdgeError> {
        self.inner.readers.with_conn(|conn| {
            conn.query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get(0),
            )
            .map_err(|err| EdgeError::Storage(format!("failed to read schema_version: {err}")))
        })
    }

    /// Runs `PRAGMA quick_check` and fails unless SQLite reports `ok`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if the pragma fails or reports corruption.
    pub fn quick_check(&self) -> Result<(), EdgeError> {
        let verdict: String = self.inner.readers.with_conn(|conn| {
            conn.query_row("PRAGMA quick_check", [], |row| row.get(0))
                .map_err(|err| EdgeError::Storage(format!("failed to run quick_check: {err}")))
        })?;
        if verdict == "ok" {
            Ok(())
        } else {
            Err(EdgeError::Storage(format!(
                "SQLite quick_check reported: {verdict}"
            )))
        }
    }

    /// Lists all user tables present in the SQLite schema.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if querying `sqlite_master` fails.
    pub fn list_tables(&self) -> Result<Vec<String>, EdgeError> {
        self.inner.readers.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT name FROM sqlite_master
                     WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
                     ORDER BY name ASC",
                )
                .map_err(|err| {
                    EdgeError::Storage(format!("failed to prepare table list: {err}"))
                })?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|err| EdgeError::Storage(format!("failed to list tables: {err}")))?;
            let mut tables = Vec::new();
            for row_res in rows {
                tables.push(row_res.map_err(|err| {
                    EdgeError::Storage(format!("failed to read table name: {err}"))
                })?);
            }
            Ok(tables)
        })
    }

    /// Appends one event to `print_ledger` via the dedicated single-writer actor.
    ///
    /// Automatically attaches an `Ed25519 + ML-DSA-65` composite seal when the
    /// configured entry count or time interval threshold is reached.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ActorClosed`] if the store is shut down, or
    /// [`EdgeError::Storage`] / [`EdgeError::Crypto`] on persistence failure.
    pub fn append_ledger_event(&self, event: LedgerEventInput) -> Result<LedgerEntry, EdgeError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send_writer(WriterCommand::AppendLedger {
            event,
            reply: reply_tx,
        })?;
        reply_rx.recv().map_err(|_| EdgeError::ActorClosed)?
    }

    /// Forces a composite PQC seal checkpoint when unsealed entries exist.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ActorClosed`] if the store is shut down, or
    /// [`EdgeError::Storage`] / [`EdgeError::Crypto`] on failure.
    pub fn seal_ledger(&self, reason: SealReason) -> Result<Option<LedgerEntry>, EdgeError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send_writer(WriterCommand::SealNow {
            reason,
            only_if_unsealed: true,
            reply: reply_tx,
        })?;
        reply_rx.recv().map_err(|_| EdgeError::ActorClosed)?
    }

    /// Evaluates the periodic 5-minute seal timer and seals if due.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ActorClosed`] if the store is shut down, or
    /// [`EdgeError::Storage`] / [`EdgeError::Crypto`] on failure.
    pub fn seal_if_due(&self) -> Result<Option<LedgerEntry>, EdgeError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send_writer(WriterCommand::SealIfDue { reply: reply_tx })?;
        reply_rx.recv().map_err(|_| EdgeError::ActorClosed)?
    }

    /// Reads up to `limit` ledger entries starting at `from_seq` via WAL readers.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] or [`EdgeError::LedgerIntegrityViolation`] on failure.
    pub fn read_ledger_entries(
        &self,
        from_seq: u64,
        limit: usize,
    ) -> Result<Vec<LedgerEntry>, EdgeError> {
        self.inner
            .readers
            .with_conn(|conn| read_entries_from_conn(conn, from_seq, limit))
    }

    /// Verifies complete `SHA-512` chain continuity and composite PQC seals.
    ///
    /// Executes on a pooled WAL reader connection without blocking concurrent writers.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::LedgerIntegrityViolation`] on any bit flip, missing row,
    /// broken hash link, or invalid PQC signature.
    pub fn verify_ledger(
        &self,
        expected_verifying_key: Option<&CompositeVerifyingKey>,
    ) -> Result<LedgerVerificationReport, EdgeError> {
        self.inner
            .readers
            .with_conn(|conn| verify_ledger_from_conn(conn, expected_verifying_key))
    }

    /// Gracefully seals any unsealed ledger entries and stops the writer actor.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] or [`EdgeError::Crypto`] if the final seal fails.
    pub fn shutdown(&self) -> Result<Option<LedgerEntry>, EdgeError> {
        let sender = self
            .inner
            .writer_tx
            .lock()
            .map_err(|_| EdgeError::Storage("writer channel lock poisoned".to_owned()))?
            .take();

        let result = if let Some(tx) = sender {
            let (reply_tx, reply_rx) = mpsc::sync_channel(1);
            tx.send(WriterCommand::Shutdown { reply: reply_tx })
                .map_err(|_| EdgeError::ActorClosed)?;
            reply_rx.recv().map_err(|_| EdgeError::ActorClosed)?
        } else {
            Ok(None)
        };

        if let Ok(mut join_guard) = self.inner.writer_join.lock()
            && let Some(handle) = join_guard.take()
        {
            let _ = handle.join();
        }

        result
    }

    pub(crate) fn mutation_hook(&self) -> Arc<dyn DomainMutationHook> {
        self.inner.mutation_hook.clone()
    }

    pub(crate) fn serial_pool_policy(&self) -> Arc<dyn SerialPoolPolicy> {
        self.inner.serial_pool_policy.clone()
    }

    pub(crate) fn run_read<T>(
        &self,
        op: impl FnOnce(&Connection) -> Result<T, EdgeError>,
    ) -> Result<T, EdgeError> {
        self.inner.readers.with_conn(op)
    }

    pub(crate) fn run_write<T: Send + 'static>(
        &self,
        op: impl FnOnce(
            &mut Connection,
            &mut LedgerHeadState,
            i64,
            u64,
            i64,
            &CompositeSigningKey,
        ) -> Result<T, EdgeError>
        + Send
        + 'static,
    ) -> Result<T, EdgeError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.send_writer(WriterCommand::CustomWrite {
            op: Box::new(
                move |conn, head, now_ms, seal_every, seal_interval, signing_key| {
                    let res = op(conn, head, now_ms, seal_every, seal_interval, signing_key);
                    let _ = reply_tx.send(res);
                },
            ),
        })?;
        reply_rx.recv().map_err(|_| EdgeError::ActorClosed)?
    }

    fn send_writer(&self, cmd: WriterCommand) -> Result<(), EdgeError> {
        let guard = self
            .inner
            .writer_tx
            .lock()
            .map_err(|_| EdgeError::Storage("writer channel lock poisoned".to_owned()))?;
        let Some(tx) = guard.as_ref() else {
            return Err(EdgeError::ActorClosed);
        };
        tx.send(cmd).map_err(|_| EdgeError::ActorClosed)
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "single-writer actor loop coordinates SQLite, clock, sealing, and mutation hook"
)]
fn run_writer_actor(
    mut conn: Connection,
    mut head: LedgerHeadState,
    signing_key: &CompositeSigningKey,
    clock: &dyn Clock,
    seal_every_entries: u64,
    seal_interval_ms: i64,
    mutation_hook: &dyn DomainMutationHook,
    rx: &mpsc::Receiver<WriterCommand>,
) {
    let poll_timeout = Duration::from_millis(
        u64::try_from(seal_interval_ms)
            .unwrap_or(WRITER_POLL_CAP_MS)
            .min(WRITER_POLL_CAP_MS),
    );

    loop {
        match rx.recv_timeout(poll_timeout) {
            Ok(WriterCommand::AppendLedger { event, reply }) => {
                let res = handle_append(
                    &mut conn,
                    &mut head,
                    event,
                    clock.now_unix_ms(),
                    seal_every_entries,
                    seal_interval_ms,
                    signing_key,
                    mutation_hook,
                );
                let _ = reply.send(res);
            }
            Ok(WriterCommand::CustomWrite { op }) => {
                op(
                    &mut conn,
                    &mut head,
                    clock.now_unix_ms(),
                    seal_every_entries,
                    seal_interval_ms,
                    signing_key,
                );
            }
            Ok(WriterCommand::SealNow {
                reason,
                only_if_unsealed,
                reply,
            }) => {
                let res = if only_if_unsealed && head.entries_since_last_seal == 0 {
                    Ok(None)
                } else {
                    handle_seal_checkpoint(
                        &mut conn,
                        &mut head,
                        reason,
                        clock.now_unix_ms(),
                        signing_key,
                    )
                    .map(Some)
                };
                let _ = reply.send(res);
            }
            Ok(WriterCommand::SealIfDue { reply }) => {
                let res = maybe_seal_by_timer(
                    &mut conn,
                    &mut head,
                    clock.now_unix_ms(),
                    seal_interval_ms,
                    signing_key,
                );
                let _ = reply.send(res);
            }
            Ok(WriterCommand::Shutdown { reply }) => {
                let res = if head.entries_since_last_seal > 0 {
                    handle_seal_checkpoint(
                        &mut conn,
                        &mut head,
                        SealReason::GracefulShutdown,
                        clock.now_unix_ms(),
                        signing_key,
                    )
                    .map(Some)
                } else {
                    Ok(None)
                };
                let _ = reply.send(res);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = maybe_seal_by_timer(
                    &mut conn,
                    &mut head,
                    clock.now_unix_ms(),
                    seal_interval_ms,
                    signing_key,
                );
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if head.entries_since_last_seal > 0 {
                    let _ = handle_seal_checkpoint(
                        &mut conn,
                        &mut head,
                        SealReason::GracefulShutdown,
                        clock.now_unix_ms(),
                        signing_key,
                    );
                }
                break;
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal ledger append coordinates SQLite tx, sealing, and mutation hook"
)]
fn handle_append(
    conn: &mut Connection,
    head: &mut LedgerHeadState,
    event: LedgerEventInput,
    now_unix_ms: i64,
    seal_every_entries: u64,
    seal_interval_ms: i64,
    signing_key: &CompositeSigningKey,
    mutation_hook: &dyn DomainMutationHook,
) -> Result<LedgerEntry, EdgeError> {
    let elapsed_ms = now_unix_ms.saturating_sub(head.last_seal_at_ms);
    let attach_seal = head.entries_since_last_seal.saturating_add(1) >= seal_every_entries
        || elapsed_ms >= seal_interval_ms;

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| EdgeError::Storage(format!("failed to begin immediate tx: {err}")))?;

    let mut next_head = *head;
    let entry = append_entry_in_tx(
        &tx,
        &mut next_head,
        event,
        now_unix_ms,
        attach_seal,
        signing_key,
    )?;

    let mutation = DomainMutation::LedgerEntryAppended {
        seq_no: entry.seq_no,
        event_type: entry.event_type.clone(),
        job_id: entry.job_id.clone(),
        entry_hash_hex: encode_hex(entry.entry_hash.as_bytes()),
    };
    mutation_hook.before_mutation(&mutation)?;

    tx.commit()
        .map_err(|err| EdgeError::Storage(format!("failed to commit ledger append: {err}")))?;
    *head = next_head;
    mutation_hook.after_mutation(&mutation);
    Ok(entry)
}

fn handle_seal_checkpoint(
    conn: &mut Connection,
    head: &mut LedgerHeadState,
    reason: SealReason,
    now_unix_ms: i64,
    signing_key: &CompositeSigningKey,
) -> Result<LedgerEntry, EdgeError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| EdgeError::Storage(format!("failed to begin immediate seal tx: {err}")))?;

    let mut next_head = *head;
    let entry =
        append_seal_checkpoint_in_tx(&tx, &mut next_head, reason, now_unix_ms, signing_key)?;

    tx.commit()
        .map_err(|err| EdgeError::Storage(format!("failed to commit seal checkpoint: {err}")))?;
    *head = next_head;
    Ok(entry)
}

fn maybe_seal_by_timer(
    conn: &mut Connection,
    head: &mut LedgerHeadState,
    now_unix_ms: i64,
    seal_interval_ms: i64,
    signing_key: &CompositeSigningKey,
) -> Result<Option<LedgerEntry>, EdgeError> {
    if head.entries_since_last_seal == 0 {
        return Ok(None);
    }
    let elapsed_ms = now_unix_ms.saturating_sub(head.last_seal_at_ms);
    if elapsed_ms < seal_interval_ms {
        return Ok(None);
    }
    handle_seal_checkpoint(
        conn,
        head,
        SealReason::TimeInterval,
        now_unix_ms,
        signing_key,
    )
    .map(Some)
}
