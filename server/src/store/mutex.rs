//! `MutexStore`: one `Mutex` per record, for comparison with `ArcSwapStore`
//! (FR-S16, FR-B08). A commit locks the record, validates with the same pure
//! `apply()`, replaces the snapshot and unlocks — so it never loses a race and
//! never retries, but readers wait while a commit holds the lock.
//! This store is lock-based; only `ArcSwapStore`'s commit path is lock-free.

use super::core::StoreCore;
use super::{Committed, Created, Store, StoreError};
use crate::lease::{LeaseCounts, LeaseGrant};
use crate::model::{CommitRequest, Field, Snapshot, StatsResponse};
use crate::stats::Stats;
use crate::wal::writer::WalHandle;
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

pub struct MutexStore {
    /// The guarded value is the current snapshot; readers clone the `Arc` under the lock.
    records: DashMap<String, Arc<Mutex<Arc<Snapshot>>>>,
    core: StoreCore,
}

impl MutexStore {
    /// An empty in-memory store (no commit log) at `incarnation`.
    pub fn new(incarnation: u64) -> Self {
        Self {
            records: DashMap::new(),
            core: StoreCore::new(incarnation, Arc::new(Stats::default()), None),
        }
    }

    /// A store rebuilt from the commit log that writes every change to it.
    pub fn with_wal(
        incarnation: u64,
        records: Vec<(String, Snapshot)>,
        wal: WalHandle,
        stats: Arc<Stats>,
    ) -> Self {
        let store = Self {
            records: DashMap::new(),
            core: StoreCore::new(incarnation, stats, Some(wal)),
        };
        for (id, snapshot) in records {
            store
                .records
                .insert(id, Arc::new(Mutex::new(Arc::new(snapshot))));
        }
        store
    }
}

impl Default for MutexStore {
    fn default() -> Self {
        Self::new(1)
    }
}

impl Store for MutexStore {
    fn create(&self, id: &str, fields: imbl::OrdMap<String, Field>) -> Result<Created, StoreError> {
        self.core.check_log()?;
        let line = self.core.encode_create(id, &fields)?;
        let snapshot = match self.records.entry(id.to_string()) {
            Entry::Occupied(_) => return Err(StoreError::AlreadyExists(id.to_string())),
            Entry::Vacant(slot) => {
                let snapshot = Arc::new(Snapshot {
                    record_version: 1,
                    fields,
                });
                slot.insert(Arc::new(Mutex::new(Arc::clone(&snapshot))));
                snapshot
            }
        };
        let durable = self.core.submit(id, 1, line);
        Ok(Created { snapshot, durable })
    }

    fn get(&self, id: &str) -> Option<Arc<Snapshot>> {
        let cell = self.records.get(id).map(|r| Arc::clone(r.value()))?;
        // Poisoning can't leave a half-updated record: the snapshot is replaced
        // in one assignment, so a panicking holder left either the old or new one.
        let snapshot = Arc::clone(&cell.lock().unwrap_or_else(PoisonError::into_inner));
        Some(snapshot)
    }

    fn commit(&self, id: &str, req: &CommitRequest) -> Result<Committed, StoreError> {
        self.core.check_log()?;
        let cell = self
            .records
            .get(id)
            .map(|r| Arc::clone(r.value()))
            .ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        self.core.check_lease(id, req)?;
        let (next, stale, field_versions, line) = {
            let mut current = cell.lock().unwrap_or_else(PoisonError::into_inner);
            let out = self.core.validate(&current, req)?; // a conflict is final
            let line = self.core.encode_commit(id, &out, req)?;
            let next = Arc::new(out.next);
            *current = Arc::clone(&next);
            (next, out.stale, out.field_versions, line)
        }; // unlocked here, before the log is touched
        self.core.stats.commit(req.mode, stale);
        let durable = self.core.submit(id, next.record_version, line);
        Ok(Committed {
            snapshot: next,
            stale,
            field_versions,
            durable,
        })
    }

    fn reset(&self) {
        self.records.clear();
        self.core.reset();
    }

    fn stats(&self) -> StatsResponse {
        self.core.stats(self.records.len() as u64)
    }

    fn incarnation(&self) -> u64 {
        self.core.incarnation()
    }

    fn acquire_lease(
        &self,
        id: &str,
        agent_id: &str,
        ttl: Duration,
    ) -> Result<LeaseGrant, StoreError> {
        if !self.records.contains_key(id) {
            return Err(StoreError::NotFound(id.to_string()));
        }
        self.core.acquire_lease(id, agent_id, ttl)
    }

    fn release_lease(&self, id: &str, lease_id: &str) -> Result<(), StoreError> {
        self.core.release_lease(id, lease_id)
    }

    fn lease_counts(&self) -> LeaseCounts {
        self.core.lease_counts()
    }
}
