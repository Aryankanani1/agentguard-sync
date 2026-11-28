//! Server counters for `GET /stats` (FR-S12). Atomics only, `Relaxed`: each
//! counter is independent and nothing else is published through it, so no
//! lock is ever taken on the commit path (NFR-OBS-02).

use crate::lease::LeaseCounts;
use crate::model::{CheckedModeCounts, LeaseStats, Mode, ModeCounts, StatsResponse};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub struct Stats {
    /// Indexed by `mode_index`.
    commits: [AtomicU64; 4],
    /// `record` and `field` only: the other modes never conflict.
    conflicts: [AtomicU64; 2],
    cas_retries: AtomicU64,
    stale_commits: AtomicU64,
    wal_bytes: AtomicU64,
}

impl Stats {
    /// A commit was installed. `stale`: accepted with an out-of-date read set (FR-S11).
    pub fn commit(&self, mode: Mode, stale: bool) {
        self.commits[mode_index(mode)].fetch_add(1, Ordering::Relaxed);
        if stale {
            self.stale_commits.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// A commit was rejected with 409 `version_conflict`.
    pub fn conflict(&self, mode: Mode) {
        match mode {
            Mode::Record => self.conflicts[0].fetch_add(1, Ordering::Relaxed),
            Mode::Field => self.conflicts[1].fetch_add(1, Ordering::Relaxed),
            Mode::Unchecked | Mode::Lease => return,
        };
    }

    /// A commit lost the compare-and-swap race and was re-validated (FR-S09).
    pub fn cas_retry(&self) {
        self.cas_retries.fetch_add(1, Ordering::Relaxed);
    }

    /// Bytes written to the commit log (T1.7).
    pub fn add_wal_bytes(&self, n: u64) {
        self.wal_bytes.fetch_add(n, Ordering::Relaxed);
    }

    /// The `/stats` body. Lease counts and the record count come from their owners.
    pub fn view(&self, leases: LeaseCounts, records: u64) -> StatsResponse {
        let load = |c: &AtomicU64| c.load(Ordering::Relaxed);
        StatsResponse {
            commits_total: ModeCounts {
                unchecked: load(&self.commits[0]),
                record: load(&self.commits[1]),
                field: load(&self.commits[2]),
                lease: load(&self.commits[3]),
            },
            conflicts_total: CheckedModeCounts {
                record: load(&self.conflicts[0]),
                field: load(&self.conflicts[1]),
            },
            cas_retries_total: load(&self.cas_retries),
            stale_commits_total: load(&self.stale_commits),
            leases: LeaseStats {
                granted: leases.granted,
                denied: leases.denied,
                expired: leases.expired,
            },
            records,
            wal_bytes: load(&self.wal_bytes),
            rate_limited_total: 0, // filled in by the API layer, which owns the limiter
        }
    }

    pub fn reset(&self) {
        let all = self.commits.iter().chain(&self.conflicts);
        for c in all.chain([&self.cas_retries, &self.stale_commits, &self.wal_bytes]) {
            c.store(0, Ordering::Relaxed);
        }
    }
}

fn mode_index(mode: Mode) -> usize {
    match mode {
        Mode::Unchecked => 0,
        Mode::Record => 1,
        Mode::Field => 2,
        Mode::Lease => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lease::LeaseCounts;
    use crate::model::Mode;

    #[test]
    fn counters_add_up_per_mode_and_reset_to_zero() {
        let s = Stats::default();
        s.commit(Mode::Unchecked, true);
        s.commit(Mode::Field, false);
        s.commit(Mode::Field, false);
        s.commit(Mode::Lease, false);
        s.conflict(Mode::Record);
        s.conflict(Mode::Field);
        s.conflict(Mode::Unchecked); // can't happen; ignored rather than miscounted
        s.cas_retry();
        s.add_wal_bytes(100);
        let leases = LeaseCounts {
            granted: 3,
            denied: 1,
            expired: 0,
        };
        let v = s.view(leases, 2);
        assert_eq!(
            (
                v.commits_total.unchecked,
                v.commits_total.record,
                v.commits_total.field,
                v.commits_total.lease
            ),
            (1, 0, 2, 1)
        );
        assert_eq!((v.conflicts_total.record, v.conflicts_total.field), (1, 1));
        assert_eq!(
            (
                v.cas_retries_total,
                v.stale_commits_total,
                v.wal_bytes,
                v.records
            ),
            (1, 1, 100, 2)
        );
        assert_eq!(v.leases.granted, 3);
        s.reset();
        let z = s.view(LeaseCounts::default(), 0);
        assert_eq!(
            (
                z.commits_total.field,
                z.conflicts_total.field,
                z.cas_retries_total,
                z.stale_commits_total,
                z.wal_bytes
            ),
            (0, 0, 0, 0, 0)
        );
    }
}
