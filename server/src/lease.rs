//! Leases: the pessimistic baseline (strategy S2, `DESIGN.md §6`) — an exclusive,
//! time-limited claim on one record. Every function takes `now`, so tests control
//! time exactly; the store passes `Instant::now()` (a monotonic clock).
//!
//! Known gap, kept on purpose (`DESIGN.md §6`): the store checks the lease before
//! its compare-and-swap loop, not inside it. Acceptable for the baseline because
//! the TTL is many orders of magnitude longer than that window.

use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
struct Lease {
    lease_id: String,
    agent_id: Arc<str>,
    expires_at: Instant,
}

/// A granted lease.
#[derive(Debug, Clone, PartialEq)]
pub struct LeaseGrant {
    pub lease_id: String,
    pub expires_at: Instant,
}

/// `/stats` lease counters (FR-S12). `expired` counts expired leases taken over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeaseCounts {
    pub granted: u64,
    pub denied: u64,
    pub expired: u64,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LeaseError {
    #[error("record is leased by {held_by:?} for another {retry_after:?}")]
    Locked {
        held_by: String,
        retry_after: Duration,
    },
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    NotFound(String),
}

/// One lease per record id. Uses the `DashMap` entry API (sharded locks):
/// pessimistic by design.
#[derive(Default)]
pub struct LeaseTable {
    leases: DashMap<String, Lease>,
    granted: AtomicU64,
    denied: AtomicU64,
    expired: AtomicU64,
}

impl LeaseTable {
    /// Grant a lease if the record has none or only an expired one. Expiry is
    /// checked lazily here; no background reaper.
    pub fn acquire(
        &self,
        record: &str,
        agent_id: &str,
        ttl: Duration,
        now: Instant,
    ) -> Result<LeaseGrant, LeaseError> {
        let grant = LeaseGrant {
            lease_id: new_lease_id(),
            expires_at: now + ttl,
        };
        let lease = Lease {
            lease_id: grant.lease_id.clone(),
            agent_id: agent_id.into(),
            expires_at: grant.expires_at,
        };
        match self.leases.entry(record.to_string()) {
            Entry::Occupied(mut slot) => {
                let held = slot.get();
                if held.expires_at > now {
                    self.denied.fetch_add(1, Ordering::Relaxed);
                    return Err(LeaseError::Locked {
                        held_by: held.agent_id.to_string(),
                        retry_after: held.expires_at - now,
                    });
                }
                self.expired.fetch_add(1, Ordering::Relaxed);
                slot.insert(lease);
            }
            Entry::Vacant(slot) => {
                slot.insert(lease);
            }
        }
        self.granted.fetch_add(1, Ordering::Relaxed);
        Ok(grant)
    }

    /// Remove the lease only if `lease_id` is the current one and it is still live.
    pub fn release(&self, record: &str, lease_id: &str, now: Instant) -> Result<(), LeaseError> {
        match self.leases.remove_if(record, |_, l| l.lease_id == lease_id) {
            Some((_, l)) if l.expires_at > now => Ok(()),
            Some(_) => Err(LeaseError::NotFound(format!(
                "lease {lease_id:?} had already expired"
            ))),
            None => Err(LeaseError::NotFound(format!(
                "no lease {lease_id:?} on record {record:?}"
            ))),
        }
    }

    /// A `lease`-mode commit needs a live lease with this id, held by this agent.
    pub fn check(
        &self,
        record: &str,
        lease_id: &str,
        agent_id: &str,
        now: Instant,
    ) -> Result<(), LeaseError> {
        let Some(lease) = self.leases.get(record) else {
            return Err(LeaseError::Invalid(format!(
                "record {record:?} has no lease"
            )));
        };
        if lease.lease_id != lease_id {
            Err(LeaseError::Invalid(format!(
                "{lease_id:?} is not the current lease"
            )))
        } else if *lease.agent_id != *agent_id {
            Err(LeaseError::Invalid(format!(
                "the lease belongs to {:?}",
                lease.agent_id
            )))
        } else if lease.expires_at <= now {
            Err(LeaseError::Invalid(format!(
                "lease {lease_id:?} has expired"
            )))
        } else {
            Ok(())
        }
    }

    pub fn counts(&self) -> LeaseCounts {
        LeaseCounts {
            granted: self.granted.load(Ordering::Relaxed),
            denied: self.denied.load(Ordering::Relaxed),
            expired: self.expired.load(Ordering::Relaxed),
        }
    }

    pub fn clear(&self) {
        self.leases.clear();
        for c in [&self.granted, &self.denied, &self.expired] {
            c.store(0, Ordering::Relaxed);
        }
    }
}

/// `l-` + 128 random bits in hex (`DESIGN.md §6`).
fn new_lease_id() -> String {
    format!("l-{:032x}", rand::random::<u128>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const TTL: Duration = Duration::from_millis(1_000);

    #[test]
    fn acquire_grants_a_prefixed_random_id_and_counts_it() {
        let t = LeaseTable::default();
        let now = Instant::now();
        let a = t.acquire("c1", "billing-1", TTL, now).unwrap();
        let b = t.acquire("c2", "billing-1", TTL, now).unwrap();
        assert!(
            a.lease_id.starts_with("l-") && a.lease_id.len() == 34,
            "{}",
            a.lease_id
        );
        assert_ne!(a.lease_id, b.lease_id);
        assert_eq!(a.expires_at, now + TTL);
        assert_eq!(
            t.counts(),
            LeaseCounts {
                granted: 2,
                denied: 0,
                expired: 0
            }
        );
    }

    #[test]
    fn second_acquirer_is_locked_with_holder_and_wait() {
        let t = LeaseTable::default();
        let now = Instant::now();
        t.acquire("c1", "email-0", TTL, now).unwrap();
        let err = t
            .acquire("c1", "billing-1", TTL, now + Duration::from_millis(400))
            .unwrap_err();
        assert_eq!(
            err,
            LeaseError::Locked {
                held_by: "email-0".into(),
                retry_after: Duration::from_millis(600)
            }
        );
        assert_eq!(t.counts().denied, 1);
    }

    #[test]
    fn expired_lease_is_taken_over_and_counted() {
        let t = LeaseTable::default();
        let now = Instant::now();
        let old = t.acquire("c1", "email-0", TTL, now).unwrap();
        let new = t.acquire("c1", "billing-1", TTL, now + TTL).unwrap();
        assert_ne!(old.lease_id, new.lease_id);
        assert_eq!(
            t.counts(),
            LeaseCounts {
                granted: 2,
                denied: 0,
                expired: 1
            }
        );
        assert!(t.check("c1", &new.lease_id, "billing-1", now + TTL).is_ok());
    }

    #[test]
    fn release_needs_the_matching_live_lease() {
        let t = LeaseTable::default();
        let now = Instant::now();
        let lease = t.acquire("c1", "email-0", TTL, now).unwrap();
        assert!(matches!(
            t.release("c1", "l-wrong", now),
            Err(LeaseError::NotFound(_))
        ));
        assert!(t.release("c1", &lease.lease_id, now).is_ok());
        assert!(matches!(
            t.release("c1", &lease.lease_id, now),
            Err(LeaseError::NotFound(_))
        ));
        let expired = t.acquire("c1", "email-0", TTL, now).unwrap();
        assert!(matches!(
            t.release("c1", &expired.lease_id, now + TTL),
            Err(LeaseError::NotFound(_))
        ));
    }

    #[test]
    fn check_rejects_missing_wrong_foreign_and_expired_leases() {
        let t = LeaseTable::default();
        let now = Instant::now();
        assert!(
            matches!(
                t.check("c1", "l-x", "email-0", now),
                Err(LeaseError::Invalid(_))
            ),
            "missing"
        );
        let lease = t.acquire("c1", "email-0", TTL, now).unwrap();
        assert!(t.check("c1", &lease.lease_id, "email-0", now).is_ok());
        assert!(
            matches!(
                t.check("c1", "l-wrong", "email-0", now),
                Err(LeaseError::Invalid(_))
            ),
            "wrong id"
        );
        assert!(
            matches!(
                t.check("c1", &lease.lease_id, "billing-1", now),
                Err(LeaseError::Invalid(_))
            ),
            "foreign"
        );
        assert!(
            matches!(
                t.check("c1", &lease.lease_id, "email-0", now + TTL),
                Err(LeaseError::Invalid(_))
            ),
            "expired"
        );
    }

    #[test]
    fn clear_removes_leases_and_zeroes_counts() {
        let t = LeaseTable::default();
        let lease = t.acquire("c1", "email-0", TTL, Instant::now()).unwrap();
        t.clear();
        assert!(matches!(
            t.check("c1", &lease.lease_id, "email-0", Instant::now()),
            Err(LeaseError::Invalid(_))
        ));
        assert_eq!(t.counts(), LeaseCounts::default());
    }
}
