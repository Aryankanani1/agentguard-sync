//! The record store (`DESIGN.md §4`). It owns the data: a commit's check and
//! write happen inside the store as one compare-and-swap, never in two places.

pub mod arcswap;
mod core;
pub mod mutex;

#[cfg(test)]
mod contract_tests;

use crate::apply::Rejection;
use crate::lease::{LeaseCounts, LeaseError, LeaseGrant};
use crate::model::{CommitRequest, Field, Snapshot, StatsResponse};
use crate::wal::writer::AckReceiver;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// Every store implementation (`arcswap` now, `mutex` in T1.8) passes the same tests.
pub trait Store: Send + Sync {
    /// Create a record at record version 1. The caller sets each field's version (1) and `updated_by`.
    fn create(&self, id: &str, fields: imbl::OrdMap<String, Field>) -> Result<Created, StoreError>;
    /// The current snapshot: one consistent version of the whole record.
    fn get(&self, id: &str) -> Option<Arc<Snapshot>>;
    /// Validate with `apply()` and install the result atomically.
    fn commit(&self, id: &str, req: &CommitRequest) -> Result<Committed, StoreError>;
    /// Remove every record and zero the counters (`POST /admin/reset`).
    fn reset(&self);
    /// The `/stats` body: commit, conflict, CAS-retry, stale and lease counters, record count.
    fn stats(&self) -> StatsResponse;
    /// The node's current incarnation (ADR-021); `reset` starts a new one.
    fn incarnation(&self) -> u64;
    /// Exclusive, time-limited lease on an existing record (FR-S10).
    fn acquire_lease(
        &self,
        id: &str,
        agent_id: &str,
        ttl: Duration,
    ) -> Result<LeaseGrant, StoreError>;
    /// Release a live lease by id.
    fn release_lease(&self, id: &str, lease_id: &str) -> Result<(), StoreError>;
    fn lease_counts(&self) -> LeaseCounts;
}

/// A created record.
#[derive(Debug)]
pub struct Created {
    pub snapshot: Arc<Snapshot>,
    /// `fsync` mode: resolves once the create line is durable; await it before answering.
    pub durable: Option<AckReceiver>,
}

/// A successful commit (visible already; durable once `durable` resolves).
#[derive(Debug)]
pub struct Committed {
    pub snapshot: Arc<Snapshot>,
    pub stale: bool,
    pub field_versions: BTreeMap<String, u64>,
    pub durable: Option<AckReceiver>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum StoreError {
    #[error("record {0:?} not found")]
    NotFound(String),
    #[error("record {0:?} already exists")]
    AlreadyExists(String),
    #[error(transparent)]
    Rejected(#[from] Rejection),
    #[error("record is leased by {held_by:?}")]
    Locked {
        held_by: String,
        retry_after: Duration,
    },
    #[error("{0}")]
    LeaseInvalid(String),
    #[error("{0}")]
    LeaseNotFound(String),
    /// The commit log can't be written (ADR-020).
    #[error("{0}")]
    StorageUnavailable(String),
}

impl From<LeaseError> for StoreError {
    fn from(e: LeaseError) -> Self {
        match e {
            LeaseError::Locked {
                held_by,
                retry_after,
            } => Self::Locked {
                held_by,
                retry_after,
            },
            LeaseError::Invalid(m) => Self::LeaseInvalid(m),
            LeaseError::NotFound(m) => Self::LeaseNotFound(m),
        }
    }
}
