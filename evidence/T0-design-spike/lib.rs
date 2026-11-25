//! Spike: per-field versioned record store with lock-free snapshot CAS.
//! Purpose: prove the DESIGN.md algorithm compiles and holds its invariants
//! under contention before it goes into the spec.

use arc_swap::ArcSwap;
use dashmap::DashMap;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Text(String),
    Log(imbl::Vector<String>),
}

#[derive(Clone, Debug)]
pub struct Field {
    pub value: Value,
    pub version: u64,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub record_version: u64,
    pub fields: imbl::OrdMap<String, Field>,
}

#[derive(Clone, Debug)]
pub enum Op {
    Set { field: String, expected_version: u64, value: Value },
    Append { field: String, item: String },
}

#[derive(Clone, Debug)]
pub enum Mode {
    /// Last-write-wins: no checks (baseline).
    Unchecked,
    /// Whole-record OCC.
    Record { expected_record_version: u64 },
    /// Per-field OCC + declared read set.
    Field { read_set: BTreeMap<String, u64> },
}

#[derive(Debug, PartialEq)]
pub struct Conflict {
    pub field: String,
    pub expected: u64,
    pub current: u64,
}

#[derive(Debug)]
pub enum CommitError {
    NotFound,
    Conflict(Vec<Conflict>),
}

/// Pure validation + apply. No I/O, no atomics: unit-testable in isolation.
pub fn apply(cur: &Snapshot, mode: &Mode, ops: &[Op]) -> Result<Snapshot, Vec<Conflict>> {
    let mut conflicts = Vec::new();
    match mode {
        Mode::Unchecked => {}
        Mode::Record { expected_record_version } => {
            if *expected_record_version != cur.record_version {
                conflicts.push(Conflict {
                    field: "*".into(),
                    expected: *expected_record_version,
                    current: cur.record_version,
                });
            }
        }
        Mode::Field { read_set } => {
            let ver = |f: &str| cur.fields.get(f).map(|x| x.version).unwrap_or(0);
            for (f, v) in read_set {
                if ver(f) != *v {
                    conflicts.push(Conflict { field: f.clone(), expected: *v, current: ver(f) });
                }
            }
            for op in ops {
                if let Op::Set { field, expected_version, .. } = op {
                    let c = ver(field);
                    if c != *expected_version && !conflicts.iter().any(|x| &x.field == field) {
                        conflicts.push(Conflict { field: field.clone(), expected: *expected_version, current: c });
                    }
                }
            }
        }
    }
    if !conflicts.is_empty() {
        return Err(conflicts);
    }
    let mut next = cur.clone();
    next.record_version += 1;
    for op in ops {
        match op {
            Op::Set { field, value, .. } => {
                let e = next.fields.entry(field.clone()).or_insert(Field { value: value.clone(), version: 0 });
                e.value = value.clone();
                e.version += 1;
            }
            Op::Append { field, item } => {
                let e = next
                    .fields
                    .entry(field.clone())
                    .or_insert(Field { value: Value::Log(imbl::Vector::new()), version: 0 });
                if let Value::Log(v) = &mut e.value {
                    v.push_back(item.clone());
                }
                e.version += 1;
            }
        }
    }
    Ok(next)
}

#[derive(Default)]
pub struct Store {
    records: DashMap<String, Arc<ArcSwap<Snapshot>>>,
    pub cas_retries: std::sync::atomic::AtomicU64,
}

impl Store {
    pub fn create(&self, id: &str, fields: imbl::OrdMap<String, Field>) {
        self.records
            .insert(id.into(), Arc::new(ArcSwap::from_pointee(Snapshot { record_version: 1, fields })));
    }

    pub fn get(&self, id: &str) -> Option<Arc<Snapshot>> {
        self.records.get(id).map(|r| r.load_full())
    }

    /// Validate-and-write as ONE atomic step: build the next snapshot from the
    /// current one and swap the pointer only if nobody swapped it meanwhile.
    /// Losing the CAS race is NOT a conflict: we re-validate against the new
    /// snapshot, and only report a conflict if the caller's declared versions moved.
    pub fn commit(&self, id: &str, mode: &Mode, ops: &[Op]) -> Result<Arc<Snapshot>, CommitError> {
        let cell = self.records.get(id).map(|r| r.clone()).ok_or(CommitError::NotFound)?;
        loop {
            let cur = cell.load_full();
            let next = Arc::new(apply(&cur, mode, ops).map_err(CommitError::Conflict)?);
            let prev = cell.compare_and_swap(&cur, Arc::clone(&next));
            if Arc::ptr_eq(&*prev, &cur) {
                return Ok(next);
            }
            self.cas_retries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use std::thread;

    fn int(s: &Snapshot, f: &str) -> (i64, u64) {
        match &s.fields[f] {
            Field { value: Value::Int(i), version } => (*i, *version),
            _ => panic!(),
        }
    }

    fn seed(store: &Store) {
        let mut f = imbl::OrdMap::new();
        f.insert("balance".into(), Field { value: Value::Int(0), version: 1 });
        f.insert("phone".into(), Field { value: Value::Text("000".into()), version: 1 });
        store.create("c1", f);
    }

    /// N threads do read-modify-write increments with per-field OCC + retry.
    /// Invariant: final balance == number of committed increments (no lost updates).
    #[test]
    fn field_occ_no_lost_updates_under_contention() {
        let store = Arc::new(Store::default());
        seed(&store);
        let (threads, per) = (64, 2_000);
        let conflicts = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                let (s, c) = (store.clone(), conflicts.clone());
                thread::spawn(move || {
                    for _ in 0..per {
                        loop {
                            let snap = s.get("c1").unwrap();
                            let (bal, ver) = int(&snap, "balance");
                            let mut rs = BTreeMap::new();
                            rs.insert("balance".to_string(), ver);
                            let ops = [Op::Set { field: "balance".into(), expected_version: ver, value: Value::Int(bal + 1) }];
                            match s.commit("c1", &Mode::Field { read_set: rs }, &ops) {
                                Ok(_) => break,
                                Err(CommitError::Conflict(_)) => { c.fetch_add(1, Ordering::Relaxed); }
                                Err(e) => panic!("{e:?}"),
                            }
                        }
                    }
                })
            })
            .collect();
        hs.into_iter().for_each(|h| h.join().unwrap());
        let (bal, _) = int(&store.get("c1").unwrap(), "balance");
        println!(
            "EVIDENCE field_occ: expected={} actual={} conflicts={} cas_retries={}",
            threads * per, bal, conflicts.load(Ordering::Relaxed), store.cas_retries.load(Ordering::Relaxed)
        );
        assert_eq!(bal, (threads * per) as i64);
    }

    /// Same workload with last-write-wins: demonstrates the bug the project fixes.
    #[test]
    fn unchecked_mode_loses_updates() {
        let store = Arc::new(Store::default());
        seed(&store);
        let (threads, per) = (64, 2_000);
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                let s = store.clone();
                thread::spawn(move || {
                    for _ in 0..per {
                        let (bal, _) = int(&s.get("c1").unwrap(), "balance");
                        let ops = [Op::Set { field: "balance".into(), expected_version: 0, value: Value::Int(bal + 1) }];
                        s.commit("c1", &Mode::Unchecked, &ops).unwrap();
                    }
                })
            })
            .collect();
        hs.into_iter().for_each(|h| h.join().unwrap());
        let (bal, _) = int(&store.get("c1").unwrap(), "balance");
        println!("EVIDENCE lww: expected={} actual={} lost={}", threads * per, bal, (threads * per) as i64 - bal);
        assert!(bal < (threads * per) as i64, "LWW should lose updates under contention");
    }

    /// Writes to different fields never conflict; CAS losses are retried internally.
    #[test]
    fn disjoint_fields_never_conflict() {
        let store = Arc::new(Store::default());
        seed(&store);
        let hs: Vec<_> = (0..32)
            .map(|t| {
                let s = store.clone();
                thread::spawn(move || {
                    for i in 0..1_000 {
                        let ops = [Op::Append { field: format!("notes_{}", t % 2), item: format!("{t}-{i}") }];
                        s.commit("c1", &Mode::Field { read_set: BTreeMap::new() }, &ops).expect("appends must not conflict");
                    }
                })
            })
            .collect();
        hs.into_iter().for_each(|h| h.join().unwrap());
        let snap = store.get("c1").unwrap();
        let n: usize = ["notes_0", "notes_1"]
            .iter()
            .map(|f| match &snap.fields[*f].value { Value::Log(v) => v.len(), _ => 0 })
            .sum();
        println!("EVIDENCE appends: expected=32000 actual={n} cas_retries={}", store.cas_retries.load(Ordering::Relaxed));
        assert_eq!(n, 32_000);
    }

    /// Read-set validation catches a stale dependency even when the written field is untouched.
    #[test]
    fn stale_read_set_is_rejected() {
        let store = Store::default();
        seed(&store);
        // Agent A reads phone@v1, plans to write "draft" based on it.
        let mut rs = BTreeMap::new();
        rs.insert("phone".to_string(), 1);
        // Agent B changes phone first.
        store
            .commit("c1", &Mode::Field { read_set: BTreeMap::new() },
                &[Op::Set { field: "phone".into(), expected_version: 1, value: Value::Text("111".into()) }])
            .unwrap();
        let r = store.commit("c1", &Mode::Field { read_set: rs },
            &[Op::Set { field: "draft".into(), expected_version: 0, value: Value::Text("hi".into()) }]);
        match r {
            Err(CommitError::Conflict(c)) => assert_eq!(c, vec![Conflict { field: "phone".into(), expected: 1, current: 2 }]),
            other => panic!("expected conflict, got {other:?}"),
        }
    }
}
