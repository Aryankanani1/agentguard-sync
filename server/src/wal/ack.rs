//! Contiguous acknowledgement for `fsync` mode (`DESIGN.md §7`): version k of a
//! record is acknowledged only when every version ≤ k of that record is durable.
//! Lines can reach the writer out of order (rv 18 before rv 17), because handlers
//! send them after their compare-and-swap. Generic over the token so tests can
//! use plain values; the writer uses one-shot senders.

use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug)]
struct RecordAcks<T> {
    /// Every version ≤ this is durable.
    durable_upto: u64,
    /// Durable versions above `durable_upto` (a gap below them).
    ahead: BTreeSet<u64>,
    waiting: BTreeMap<u64, Vec<T>>,
}

impl<T> RecordAcks<T> {
    fn starting_at(durable_upto: u64) -> Self {
        Self {
            durable_upto,
            ahead: BTreeSet::new(),
            waiting: BTreeMap::new(),
        }
    }
}

#[derive(Debug)]
pub struct AckTracker<T> {
    records: HashMap<String, RecordAcks<T>>,
}

impl<T> Default for AckTracker<T> {
    fn default() -> Self {
        Self {
            records: HashMap::new(),
        }
    }
}

impl<T> AckTracker<T> {
    /// Start from what replay found on disk: record id → last durable version.
    pub fn with_durable(durable: impl IntoIterator<Item = (String, u64)>) -> Self {
        let records = durable
            .into_iter()
            .map(|(id, rv)| (id, RecordAcks::starting_at(rv)))
            .collect();
        Self { records }
    }

    /// `token` is released once version `rv` of `record` and all before it are durable.
    pub fn wait(&mut self, record: &str, rv: u64, token: T) {
        self.entry(record)
            .waiting
            .entry(rv)
            .or_default()
            .push(token);
    }

    /// Version `rv` of `record` is on disk. Returns the tokens that can be released now.
    pub fn mark_durable(&mut self, record: &str, rv: u64) -> Vec<T> {
        let r = self.entry(record);
        if rv > r.durable_upto {
            r.ahead.insert(rv);
        }
        while r.ahead.remove(&(r.durable_upto + 1)) {
            r.durable_upto += 1;
        }
        let still_waiting = r.waiting.split_off(&(r.durable_upto + 1));
        let ready = std::mem::replace(&mut r.waiting, still_waiting);
        ready.into_values().flatten().collect()
    }

    /// Every token still waiting (used when the log fails or is reset).
    pub fn drain_all(&mut self) -> Vec<T> {
        self.records
            .drain()
            .flat_map(|(_, r)| r.waiting.into_values().flatten())
            .collect()
    }

    fn entry(&mut self, record: &str) -> &mut RecordAcks<T> {
        self.records
            .entry(record.to_string())
            .or_insert_with(|| RecordAcks::starting_at(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_18_is_acked_only_after_17_is_durable() {
        let mut t = AckTracker::with_durable([("c1".to_string(), 16)]);
        t.wait("c1", 18, "ack-18");
        t.wait("c1", 17, "ack-17");
        assert!(t.mark_durable("c1", 18).is_empty(), "17 is not durable yet");
        let mut ready = t.mark_durable("c1", 17);
        ready.sort();
        assert_eq!(ready, vec!["ack-17", "ack-18"]);
    }

    #[test]
    fn a_new_record_starts_at_version_0() {
        let mut t = AckTracker::default();
        t.wait("new", 1, 1);
        assert_eq!(t.mark_durable("new", 1), vec![1]);
    }

    #[test]
    fn records_do_not_wait_for_each_other() {
        let mut t = AckTracker::with_durable([("a".to_string(), 5), ("b".to_string(), 9)]);
        t.wait("a", 7, "a7");
        t.wait("b", 10, "b10");
        assert_eq!(t.mark_durable("b", 10), vec!["b10"]);
        assert!(t.mark_durable("a", 7).is_empty(), "a6 is missing");
    }

    #[test]
    fn drain_all_returns_every_waiting_token() {
        let mut t = AckTracker::default();
        t.wait("a", 2, 1);
        t.wait("b", 3, 2);
        let mut all = t.drain_all();
        all.sort();
        assert_eq!(all, vec![1, 2]);
        assert!(t.drain_all().is_empty());
    }
}
