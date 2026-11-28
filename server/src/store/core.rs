//! What every store shares: the incarnation, leases, counters and the commit
//! log. Each store keeps only its record map and its way of installing a new
//! snapshot (`arcswap`: compare-and-swap; `mutex`: a lock per record).

use super::StoreError;
use crate::apply::{Applied, Rejection, apply};
use crate::lease::{LeaseCounts, LeaseGrant, LeaseTable};
use crate::model::{CommitRequest, Field, Mode, Snapshot, StatsResponse};
use crate::stats::Stats;
use crate::wal::line::{commit_line, create_line};
use crate::wal::writer::{AckReceiver, WalHandle};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub(crate) struct StoreCore {
    incarnation: AtomicU64,
    leases: LeaseTable,
    /// Shared with the commit-log writer, which adds `wal_bytes`.
    pub(crate) stats: Arc<Stats>,
    /// `None` with `--durability none`.
    wal: Option<WalHandle>,
}

impl StoreCore {
    pub(crate) fn new(incarnation: u64, stats: Arc<Stats>, wal: Option<WalHandle>) -> Self {
        Self {
            incarnation: AtomicU64::new(incarnation),
            leases: LeaseTable::default(),
            stats,
            wal,
        }
    }

    // Relaxed: the incarnation is a plain number compared by `apply`; no other
    // data is published through it, and resets happen between runs.
    pub(crate) fn incarnation(&self) -> u64 {
        self.incarnation.load(Ordering::Relaxed)
    }

    /// ADR-020: after a log write error, refuse before validating anything.
    pub(crate) fn check_log(&self) -> Result<(), StoreError> {
        match &self.wal {
            Some(wal) if !wal.healthy() => Err(StoreError::StorageUnavailable(
                "the commit log can't be written; commits are refused until restart".into(),
            )),
            _ => Ok(()),
        }
    }

    /// Lease check before installing, not atomic with it: the known fencing gap
    /// of the S2 baseline (DESIGN.md §6). A missing `lease_id` is left to `apply()` (400).
    pub(crate) fn check_lease(&self, id: &str, req: &CommitRequest) -> Result<(), StoreError> {
        if req.mode == Mode::Lease
            && let Some(lease_id) = &req.lease_id
        {
            self.leases
                .check(id, lease_id, &req.agent_id, Instant::now())?;
        }
        Ok(())
    }

    /// `apply()` at the current incarnation, counting conflicts.
    pub(crate) fn validate(
        &self,
        cur: &Snapshot,
        req: &CommitRequest,
    ) -> Result<Applied, StoreError> {
        apply(cur, req, self.incarnation()).map_err(|rejection| {
            if matches!(rejection, Rejection::Conflict { .. }) {
                self.stats.conflict(req.mode);
            }
            rejection.into()
        })
    }

    /// Encode before installing, so an encoding failure changes nothing (ADR-025).
    pub(crate) fn encode_create(
        &self,
        id: &str,
        fields: &imbl::OrdMap<String, Field>,
    ) -> Result<Option<String>, StoreError> {
        match &self.wal {
            Some(_) => create_line(id, fields).map(Some).map_err(log_error),
            None => Ok(None),
        }
    }

    pub(crate) fn encode_commit(
        &self,
        id: &str,
        out: &Applied,
        req: &CommitRequest,
    ) -> Result<Option<String>, StoreError> {
        match &self.wal {
            Some(_) => commit_line(id, out.next.record_version, req, &out.field_versions)
                .map(Some)
                .map_err(log_error),
            None => Ok(None),
        }
    }

    /// After a change is installed: send its line to the writer. Visible now,
    /// durable once the returned receiver resolves (`fsync` mode, DESIGN.md §7).
    pub(crate) fn submit(&self, id: &str, rv: u64, line: Option<String>) -> Option<AckReceiver> {
        match (&self.wal, line) {
            (Some(wal), Some(line)) => wal.submit(id, rv, line),
            _ => None,
        }
    }

    /// Everything but the records (the store clears those first).
    pub(crate) fn reset(&self) {
        self.leases.clear();
        self.stats.reset();
        // Versions restart at 1 for re-created records: old ones must not match (ADR-021).
        let incarnation = self.incarnation.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some(wal) = &self.wal {
            wal.reset(incarnation);
        }
    }

    pub(crate) fn stats(&self, records: u64) -> StatsResponse {
        self.stats.view(self.leases.counts(), records)
    }

    pub(crate) fn acquire_lease(
        &self,
        id: &str,
        agent_id: &str,
        ttl: Duration,
    ) -> Result<LeaseGrant, StoreError> {
        Ok(self.leases.acquire(id, agent_id, ttl, Instant::now())?)
    }

    pub(crate) fn release_lease(&self, id: &str, lease_id: &str) -> Result<(), StoreError> {
        Ok(self.leases.release(id, lease_id, Instant::now())?)
    }

    pub(crate) fn lease_counts(&self) -> LeaseCounts {
        self.leases.counts()
    }
}

fn log_error(e: serde_json::Error) -> StoreError {
    StoreError::StorageUnavailable(format!("could not encode the log line: {e}"))
}
