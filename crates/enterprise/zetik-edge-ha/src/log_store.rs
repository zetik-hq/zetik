//! In-memory `openraft` log store for low-latency Edge HA replication.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::io;
use std::ops::RangeBounds;
use std::sync::Arc;

use openraft::OptionalSend;
use openraft::entry::RaftEntry as _;
use openraft::storage::{IOFlushed, LogState, RaftLogReader, RaftLogStorage};
use openraft::type_config::alias::{EntryOf, LogIdOf, VoteOf};
use tokio::sync::RwLock;

use crate::raft_types::HaTypeConfig;

#[derive(Debug, Default)]
struct LogStoreInner {
    last_purged_log_id: Option<LogIdOf<HaTypeConfig>>,
    vote: Option<VoteOf<HaTypeConfig>>,
    committed: Option<LogIdOf<HaTypeConfig>>,
    log: BTreeMap<u64, EntryOf<HaTypeConfig>>,
}

/// Cloneable `openraft` log storage and reader backed by a synchronized `BTreeMap`.
#[derive(Debug, Clone, Default)]
pub(crate) struct HaLogStore {
    inner: Arc<RwLock<LogStoreInner>>,
}

impl HaLogStore {
    /// Creates an empty Raft log store.
    pub(crate) fn new() -> Self {
        Self::default()
    }
}

impl RaftLogReader<HaTypeConfig> for HaLogStore {
    async fn try_get_log_entries<RB>(
        &mut self,
        range: RB,
    ) -> Result<Vec<EntryOf<HaTypeConfig>>, io::Error>
    where
        RB: RangeBounds<u64> + Clone + Debug + OptionalSend,
    {
        let guard = self.inner.read().await;
        let entries = guard
            .log
            .range(range)
            .map(|(_, entry)| entry.clone())
            .collect();
        Ok(entries)
    }

    async fn read_vote(&mut self) -> Result<Option<VoteOf<HaTypeConfig>>, io::Error> {
        let guard = self.inner.read().await;
        Ok(guard.vote)
    }
}

impl RaftLogStorage<HaTypeConfig> for HaLogStore {
    type LogReader = Self;

    async fn get_log_state(&mut self) -> Result<LogState<HaTypeConfig>, io::Error> {
        let guard = self.inner.read().await;
        let last_log_id = guard
            .log
            .iter()
            .next_back()
            .map(|(_, entry)| entry.log_id())
            .or(guard.last_purged_log_id);
        Ok(LogState {
            last_purged_log_id: guard.last_purged_log_id,
            last_log_id,
        })
    }

    fn get_log_reader(&mut self) -> impl std::future::Future<Output = Self::LogReader> {
        std::future::ready(self.clone())
    }

    async fn save_vote(&mut self, vote: &VoteOf<HaTypeConfig>) -> Result<(), io::Error> {
        let mut guard = self.inner.write().await;
        guard.vote = Some(*vote);
        Ok(())
    }

    async fn save_committed(
        &mut self,
        committed: Option<LogIdOf<HaTypeConfig>>,
    ) -> Result<(), io::Error> {
        let mut guard = self.inner.write().await;
        guard.committed = committed;
        Ok(())
    }

    async fn read_committed(&mut self) -> Result<Option<LogIdOf<HaTypeConfig>>, io::Error> {
        let guard = self.inner.read().await;
        Ok(guard.committed)
    }

    async fn append<I>(
        &mut self,
        entries: I,
        callback: IOFlushed<HaTypeConfig>,
    ) -> Result<(), io::Error>
    where
        I: IntoIterator<Item = EntryOf<HaTypeConfig>> + OptionalSend,
        I::IntoIter: OptionalSend,
    {
        {
            let mut guard = self.inner.write().await;
            for entry in entries {
                guard.log.insert(entry.index(), entry);
            }
        }
        callback.io_completed(Ok(()));
        Ok(())
    }

    async fn truncate_after(
        &mut self,
        last_log_id: Option<LogIdOf<HaTypeConfig>>,
    ) -> Result<(), io::Error> {
        let mut guard = self.inner.write().await;
        match last_log_id {
            Some(log_id) => {
                let split_at = log_id.index().saturating_add(1);
                let _ = guard.log.split_off(&split_at);
            }
            None => {
                guard.log.clear();
            }
        }
        Ok(())
    }

    async fn purge(&mut self, log_id: LogIdOf<HaTypeConfig>) -> Result<(), io::Error> {
        let mut guard = self.inner.write().await;
        guard.last_purged_log_id = Some(log_id);
        let retain_from = log_id.index().saturating_add(1);
        let retained = guard.log.split_off(&retain_from);
        guard.log = retained;
        Ok(())
    }
}
