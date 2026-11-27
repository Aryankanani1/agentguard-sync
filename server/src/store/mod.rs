//! The record store (`DESIGN.md §4`). It owns the data: a commit's check and
//! write happen inside the store as one compare-and-swap, never in two places.

pub mod arcswap;

use crate::apply::Rejection;
use crate::model::{CommitRequest, Field, Snapshot};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Every store implementation (`arcswap` now, `mutex` in T1.8) passes the same tests.
pub trait Store: Send + Sync {
    /// Create a record at record version 1. The caller sets each field's version (1) and `updated_by`.
    fn create(
        &self,
        id: &str,
        fields: imbl::OrdMap<String, Field>,
    ) -> Result<Arc<Snapshot>, StoreError>;
    /// The current snapshot: one consistent version of the whole record.
    fn get(&self, id: &str) -> Option<Arc<Snapshot>>;
    /// Validate with `apply()` and install the result atomically.
    fn commit(&self, id: &str, req: &CommitRequest) -> Result<Committed, StoreError>;
    /// Remove every record and zero the counters (`POST /admin/reset`).
    fn reset(&self);
    /// Commits that lost the race and were re-validated. Moves to `stats.rs` in T1.6.
    fn cas_retries(&self) -> u64;
    /// The node's current incarnation (ADR-021); `reset` starts a new one.
    fn incarnation(&self) -> u64;
}

/// A successful commit.
#[derive(Debug, Clone, PartialEq)]
pub struct Committed {
    pub snapshot: Arc<Snapshot>,
    pub stale: bool,
    pub field_versions: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum StoreError {
    #[error("record {0:?} not found")]
    NotFound(String),
    #[error("record {0:?} already exists")]
    AlreadyExists(String),
    #[error(transparent)]
    Rejected(#[from] Rejection),
}
