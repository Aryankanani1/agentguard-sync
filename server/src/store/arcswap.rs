//! `ArcSwapStore`: each record is an atomic pointer to an immutable snapshot.
//!
//! A commit loads the current snapshot, builds the next one with the pure
//! `apply()`, and installs it with one compare-and-swap. If another commit got
//! there first, the loop re-validates against the newer snapshot; a 409 is
//! returned only when the caller's declared versions really changed (FR-S09).
//!
//! Lock-free scope (NFR-DOC-02): the per-record commit path never takes a lock,
//! and readers never wait for writers. The record index is a `DashMap`, which
//! uses sharded locks for lookup/insert.

use super::core::StoreCore;
use super::{Committed, Created, Store, StoreError};
use crate::lease::{LeaseCounts, LeaseGrant};
use crate::model::{CommitRequest, Field, Snapshot, StatsResponse};
use crate::stats::Stats;
use crate::wal::writer::WalHandle;
use arc_swap::ArcSwap;
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use std::sync::Arc;
use std::time::Duration;

pub struct ArcSwapStore {
    records: DashMap<String, Arc<ArcSwap<Snapshot>>>,
    core: StoreCore,
}

impl ArcSwapStore {
    /// An empty in-memory store (no commit log) at `incarnation`.
    pub fn new(incarnation: u64) -> Self {
        Self {
            records: DashMap::new(),
            core: StoreCore::new(incarnation, Arc::new(Stats::default()), None),
        }
    }

    /// A store rebuilt from the commit log that writes every change to it (T1.7).
    /// `stats` must be the same `Stats` the writer was given.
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
                .insert(id, Arc::new(ArcSwap::from_pointee(snapshot)));
        }
        store
    }
}

impl Default for ArcSwapStore {
    fn default() -> Self {
        Self::new(1)
    }
}

impl Store for ArcSwapStore {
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
                slot.insert(Arc::new(ArcSwap::new(Arc::clone(&snapshot))));
                snapshot
            }
        }; // the index shard lock is released here, before the log is touched
        let durable = self.core.submit(id, 1, line);
        Ok(Created { snapshot, durable })
    }

    fn get(&self, id: &str) -> Option<Arc<Snapshot>> {
        self.records.get(id).map(|cell| cell.load_full())
    }

    fn commit(&self, id: &str, req: &CommitRequest) -> Result<Committed, StoreError> {
        self.core.check_log()?;
        // Clone the cell's Arc out so the index shard lock is released before the loop.
        let cell = self
            .records
            .get(id)
            .map(|r| Arc::clone(r.value()))
            .ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        self.core.check_lease(id, req)?;
        loop {
            let cur = cell.load_full();
            let out = self.core.validate(&cur, req)?; // a conflict is final: no retry
            let line = self.core.encode_commit(id, &out, req)?;
            let next = Arc::new(out.next);
            // `cur` is still alive here, so its address can't be reused by another
            // snapshot: pointer equality means "nobody committed since we loaded".
            let prev = cell.compare_and_swap(&cur, Arc::clone(&next));
            if Arc::ptr_eq(&prev, &cur) {
                self.core.stats.commit(req.mode, out.stale);
                let durable = self.core.submit(id, next.record_version, line);
                return Ok(Committed {
                    snapshot: next,
                    stale: out.stale,
                    field_versions: out.field_versions,
                    durable,
                });
            }
            // Lost the race: validate again against the newer snapshot.
            self.core.stats.cas_retry();
        }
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
