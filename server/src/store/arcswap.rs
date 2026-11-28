//! `ArcSwapStore`: each record is an atomic pointer to an immutable snapshot.
//!
//! A commit loads the current snapshot, builds the next one with the pure
//! `apply()`, and installs it with one compare-and-swap. If another commit got
//! there first, the loop re-validates against the newer snapshot; a 409 is
//! returned only when the caller's declared versions really changed (FR-S09).
//! With a commit log, each change is sent to the writer after its swap.
//!
//! Lock-free scope (NFR-DOC-02): the per-record commit path never takes a lock.
//! The record index is a `DashMap`, which uses sharded locks for lookup/insert.

use super::{Committed, Created, Store, StoreError};
use crate::apply::{Rejection, apply};
use crate::lease::{LeaseCounts, LeaseGrant, LeaseTable};
use crate::model::{CommitRequest, Field, Mode, Snapshot, StatsResponse};
use crate::stats::Stats;
use crate::wal::line::{commit_line, create_line};
use crate::wal::writer::WalHandle;
use arc_swap::ArcSwap;
use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub struct ArcSwapStore {
    records: DashMap<String, Arc<ArcSwap<Snapshot>>>,
    incarnation: AtomicU64,
    leases: LeaseTable,
    /// Shared with the commit-log writer, which adds `wal_bytes`.
    stats: Arc<Stats>,
    /// `None` with `--durability none`.
    wal: Option<WalHandle>,
}

impl ArcSwapStore {
    /// An empty in-memory store (no commit log) at `incarnation`.
    pub fn new(incarnation: u64) -> Self {
        Self {
            records: DashMap::new(),
            incarnation: AtomicU64::new(incarnation),
            leases: LeaseTable::default(),
            stats: Arc::new(Stats::default()),
            wal: None,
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
            incarnation: AtomicU64::new(incarnation),
            leases: LeaseTable::default(),
            stats,
            wal: Some(wal),
        };
        for (id, snapshot) in records {
            store
                .records
                .insert(id, Arc::new(ArcSwap::from_pointee(snapshot)));
        }
        store
    }

    /// ADR-020: after a log write error, refuse before validating anything.
    fn check_log(&self) -> Result<(), StoreError> {
        match &self.wal {
            Some(wal) if !wal.healthy() => Err(StoreError::StorageUnavailable(
                "the commit log can't be written; commits are refused until restart".into(),
            )),
            _ => Ok(()),
        }
    }
}

impl Default for ArcSwapStore {
    fn default() -> Self {
        Self::new(1)
    }
}

fn log_error(e: serde_json::Error) -> StoreError {
    StoreError::StorageUnavailable(format!("could not encode the log line: {e}"))
}

impl Store for ArcSwapStore {
    fn create(&self, id: &str, fields: imbl::OrdMap<String, Field>) -> Result<Created, StoreError> {
        self.check_log()?;
        // Encode before inserting, so a failure changes nothing.
        let line = match &self.wal {
            Some(_) => Some(create_line(id, &fields).map_err(log_error)?),
            None => None,
        };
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
        let durable = match (&self.wal, line) {
            (Some(wal), Some(line)) => wal.submit(id, 1, line),
            _ => None,
        };
        Ok(Created { snapshot, durable })
    }

    fn get(&self, id: &str) -> Option<Arc<Snapshot>> {
        self.records.get(id).map(|cell| cell.load_full())
    }

    fn commit(&self, id: &str, req: &CommitRequest) -> Result<Committed, StoreError> {
        self.check_log()?;
        // Clone the cell's Arc out so the index shard lock is released before the loop.
        let cell = self
            .records
            .get(id)
            .map(|r| Arc::clone(r.value()))
            .ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        // Lease check before the loop, not inside it: the known fencing gap of the
        // S2 baseline (DESIGN.md §6). A missing lease_id is left to apply() (400).
        if req.mode == Mode::Lease
            && let Some(lease_id) = &req.lease_id
        {
            self.leases
                .check(id, lease_id, &req.agent_id, Instant::now())?;
        }
        loop {
            let cur = cell.load_full();
            let out = match apply(&cur, req, self.incarnation()) {
                Ok(out) => out,
                Err(rejection) => {
                    if matches!(rejection, Rejection::Conflict { .. }) {
                        self.stats.conflict(req.mode);
                    }
                    return Err(rejection.into()); // a conflict is final: no retry
                }
            };
            // Encode the log line before the swap: a failure here changes nothing.
            let line = match &self.wal {
                Some(_) => Some(
                    commit_line(id, out.next.record_version, req, &out.field_versions)
                        .map_err(log_error)?,
                ),
                None => None,
            };
            let next = Arc::new(out.next);
            // `cur` is still alive here, so its address can't be reused by another
            // snapshot: pointer equality means "nobody committed since we loaded".
            let prev = cell.compare_and_swap(&cur, Arc::clone(&next));
            if Arc::ptr_eq(&prev, &cur) {
                self.stats.commit(req.mode, out.stale);
                // Visible now; durable once the writer says so (DESIGN.md §7).
                let durable = match (&self.wal, line) {
                    (Some(wal), Some(line)) => wal.submit(id, next.record_version, line),
                    _ => None,
                };
                return Ok(Committed {
                    snapshot: next,
                    stale: out.stale,
                    field_versions: out.field_versions,
                    durable,
                });
            }
            // Lost the race: validate again against the newer snapshot.
            self.stats.cas_retry();
        }
    }

    fn reset(&self) {
        self.records.clear();
        self.leases.clear();
        self.stats.reset();
        // Versions restart at 1 for re-created records: old ones must not match (ADR-021).
        let incarnation = self.incarnation.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(wal) = &self.wal {
            wal.reset(incarnation);
        }
    }

    fn stats(&self) -> StatsResponse {
        self.stats
            .view(self.leases.counts(), self.records.len() as u64)
    }

    // Relaxed: the incarnation is a plain number compared by `apply`; no other
    // data is published through it, and resets happen between runs.
    fn incarnation(&self) -> u64 {
        self.incarnation.load(Ordering::Relaxed)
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
        Ok(self.leases.acquire(id, agent_id, ttl, Instant::now())?)
    }

    fn release_lease(&self, id: &str, lease_id: &str) -> Result<(), StoreError> {
        Ok(self.leases.release(id, lease_id, Instant::now())?)
    }

    fn lease_counts(&self) -> LeaseCounts {
        self.leases.counts()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::Rejection;
    use crate::model::{CommitRequest, Field, Mode, Op, Value};
    use crate::store::{Store, StoreError};
    use serde_json::json;
    use std::collections::BTreeMap;

    fn fields() -> imbl::OrdMap<String, Field> {
        let mut f = imbl::OrdMap::new();
        f.insert(
            "balance".to_string(),
            Field {
                value: Value::Scalar(json!(0)),
                version: 1,
                updated_by: "system".into(),
            },
        );
        f
    }

    fn set_balance(value: i64, expected: u64) -> CommitRequest {
        CommitRequest {
            agent_id: "billing-0".into(),
            task_id: "billing-0/0".into(),
            mode: Mode::Field,
            incarnation: 1,
            expected_record_version: None,
            lease_id: None,
            read_set: BTreeMap::new(),
            ops: vec![Op::Set {
                field: "balance".into(),
                expected_version: expected,
                value: json!(value),
            }],
        }
    }

    fn balance_of(s: &Snapshot) -> serde_json::Value {
        match &s.fields["balance"].value {
            Value::Scalar(v) => v.clone(),
            Value::Log(_) => panic!("balance is a log"),
        }
    }

    #[test]
    fn create_then_get_returns_record_version_1() {
        let store = ArcSwapStore::default();
        store.create("c1", fields()).unwrap();
        let snap = store.get("c1").unwrap();
        assert_eq!(snap.record_version, 1);
        assert_eq!(snap.version_of("balance"), 1);
    }

    #[test]
    fn create_existing_id_is_already_exists() {
        let store = ArcSwapStore::default();
        store.create("c1", fields()).unwrap();
        assert_eq!(
            store.create("c1", fields()).unwrap_err(),
            StoreError::AlreadyExists("c1".into())
        );
    }

    #[test]
    fn unknown_ids_are_not_found() {
        let store = ArcSwapStore::default();
        assert!(store.get("nope").is_none());
        assert_eq!(
            store.commit("nope", &set_balance(1, 1)).unwrap_err(),
            StoreError::NotFound("nope".into())
        );
    }

    #[test]
    fn commit_installs_the_next_snapshot() {
        let store = ArcSwapStore::default();
        store.create("c1", fields()).unwrap();
        let done = store.commit("c1", &set_balance(5, 1)).unwrap();
        assert_eq!(done.snapshot.record_version, 2);
        assert_eq!(done.field_versions.get("balance"), Some(&2));
        assert!(!done.stale);
        let now = store.get("c1").unwrap();
        assert_eq!((now.record_version, balance_of(&now)), (2, json!(5)));
    }

    #[test]
    fn conflict_is_passed_through_and_changes_nothing() {
        let store = ArcSwapStore::default();
        store.create("c1", fields()).unwrap();
        let err = store.commit("c1", &set_balance(5, 7)).unwrap_err();
        assert!(matches!(
            err,
            StoreError::Rejected(Rejection::Conflict { .. })
        ));
        assert_eq!(store.get("c1").unwrap().record_version, 1);
        assert_eq!(store.stats().conflicts_total.field, 1);
        assert_eq!(store.stats().cas_retries_total, 0);
    }

    #[test]
    fn a_reader_keeps_its_snapshot_while_commits_happen() {
        // Readers hold an immutable snapshot: a later commit installs a new one and never edits theirs.
        let store = ArcSwapStore::default();
        store.create("c1", fields()).unwrap();
        let before = store.get("c1").unwrap();
        store.commit("c1", &set_balance(5, 1)).unwrap();
        assert_eq!((before.record_version, balance_of(&before)), (1, json!(0)));
        assert_eq!(store.get("c1").unwrap().record_version, 2);
    }

    #[test]
    fn reset_clears_records_and_counters_and_starts_a_new_incarnation() {
        let store = ArcSwapStore::default();
        assert_eq!(store.incarnation(), 1);
        store.create("c1", fields()).unwrap();
        store.reset();
        assert!(store.get("c1").is_none());
        assert_eq!(store.stats().cas_retries_total, 0);
        assert_eq!(store.incarnation(), 2);
        store.create("c1", fields()).unwrap();
    }

    #[test]
    fn commit_from_an_old_incarnation_is_rejected_after_reset() {
        let store = ArcSwapStore::new(7);
        store.create("c1", fields()).unwrap();
        let mut req = set_balance(5, 1);
        req.incarnation = 7;
        store.commit("c1", &req).unwrap();
        store.reset();
        store.create("c1", fields()).unwrap();
        let err = store.commit("c1", &req).unwrap_err();
        assert!(matches!(
            err,
            StoreError::Rejected(Rejection::Conflict { .. })
        ));
    }
}
