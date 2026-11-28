//! Rebuild the store from `commits.log` at startup (`DESIGN.md §7`).
//!
//! Lines may be out of order, so they are grouped by record and sorted by
//! version. A record is rebuilt from its `create` line up to the last version
//! with no gap before it (NFR-REL-03). Unreadable lines (e.g. a torn last line
//! after a crash) are skipped with a warning. Nothing here panics on bad input.

use super::line::{ChangeKind, LogLine};
use crate::model::{Field, Kind, Snapshot, Value};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Default)]
pub struct Replayed {
    /// Sorted by record id.
    pub records: Vec<(String, Snapshot)>,
    /// Largest incarnation in a `start` line; 0 for an empty log.
    pub max_incarnation: u64,
    pub warnings: Vec<String>,
    pub lines: usize,
}

/// Replay the log at `path`; a missing file is an empty log.
pub fn replay_file(path: &Path) -> io::Result<Replayed> {
    match File::open(path) {
        Ok(file) => {
            let lines = BufReader::new(file)
                .lines()
                .collect::<io::Result<Vec<_>>>()?;
            Ok(replay_lines(lines))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Replayed::default()),
        Err(e) => Err(e),
    }
}

pub fn replay_lines<I: IntoIterator<Item = String>>(lines: I) -> Replayed {
    let mut out = Replayed::default();
    let mut by_record: HashMap<String, BTreeMap<u64, LogLine>> = HashMap::new();
    for (index, text) in lines.into_iter().enumerate() {
        out.lines += 1;
        if text.trim().is_empty() {
            continue;
        }
        let line = match serde_json::from_str::<LogLine>(&text) {
            Ok(line) => line,
            Err(e) => {
                out.warnings
                    .push(format!("line {}: unreadable, skipped ({e})", index + 1));
                continue;
            }
        };
        let (rid, rv) = match &line {
            LogLine::Start { incarnation } => {
                out.max_incarnation = out.max_incarnation.max(*incarnation);
                continue;
            }
            LogLine::Create { rid, rv, .. } | LogLine::Commit { rid, rv, .. } => (rid.clone(), *rv),
        };
        let versions = by_record.entry(rid.clone()).or_default();
        match versions.entry(rv) {
            Entry::Vacant(slot) => {
                slot.insert(line);
            }
            Entry::Occupied(_) => out.warnings.push(format!(
                "record {rid:?} version {rv}: duplicate line, kept the first"
            )),
        }
    }
    let mut ids: Vec<String> = by_record.keys().cloned().collect();
    ids.sort();
    for id in ids {
        let Some(versions) = by_record.remove(&id) else {
            continue;
        };
        if let Some(snapshot) = rebuild(&id, versions, &mut out.warnings) {
            out.records.push((id, snapshot));
        }
    }
    out
}

/// Apply one record's lines in version order, stopping at the first gap.
fn rebuild(
    id: &str,
    versions: BTreeMap<u64, LogLine>,
    warnings: &mut Vec<String>,
) -> Option<Snapshot> {
    let mut lines = versions.into_iter();
    let Some((1, LogLine::Create { fields, .. })) = lines.next() else {
        warnings.push(format!(
            "record {id:?}: no create line at version 1; skipped"
        ));
        return None;
    };
    let system: Arc<str> = "system".into();
    let mut snapshot = Snapshot {
        record_version: 1,
        fields: imbl::OrdMap::new(),
    };
    for (name, f) in fields {
        let value = match (f.kind, f.value) {
            (Kind::Scalar, v) => Value::Scalar(v),
            (Kind::Log, serde_json::Value::Array(items)) => Value::Log(
                items
                    .iter()
                    .filter_map(|i| i.as_str().map(str::to_string))
                    .collect(),
            ),
            (Kind::Log, _) => {
                warnings.push(format!(
                    "record {id:?}: log field {name:?} is not an array; skipped"
                ));
                return None;
            }
        };
        let field = Field {
            value,
            version: f.version,
            updated_by: system.clone(),
        };
        snapshot.fields.insert(name, field);
    }
    for (rv, line) in lines {
        if rv != snapshot.record_version + 1 {
            warnings.push(format!(
                "record {id:?}: gap after version {}, next found is {rv}; stopped there",
                snapshot.record_version
            ));
            break;
        }
        let LogLine::Commit { agent, changes, .. } = line else {
            warnings.push(format!(
                "record {id:?} version {rv}: not a commit line; stopped there"
            ));
            break;
        };
        let by: Arc<str> = agent.as_str().into();
        let mut next = snapshot.clone();
        for c in changes {
            let value = match (c.k, next.fields.get(&c.f).map(|f| &f.value)) {
                (ChangeKind::Set, None | Some(Value::Scalar(_))) => Value::Scalar(c.v),
                (ChangeKind::Append, None) => {
                    Value::Log(c.v.as_str().map(str::to_string).into_iter().collect())
                }
                (ChangeKind::Append, Some(Value::Log(items))) => {
                    let mut items = items.clone();
                    items.extend(c.v.as_str().map(str::to_string));
                    Value::Log(items)
                }
                (ChangeKind::Set, Some(Value::Log(_)))
                | (ChangeKind::Append, Some(Value::Scalar(_))) => {
                    warnings.push(format!(
                        "record {id:?} version {rv}: kind mismatch on {:?}; stopped there",
                        c.f
                    ));
                    return Some(snapshot);
                }
            };
            let field = Field {
                value,
                version: c.fv,
                updated_by: by.clone(),
            };
            next.fields.insert(c.f, field);
        }
        next.record_version = rv;
        snapshot = next;
    }
    Some(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;
    use serde_json::json;

    fn lines(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|t| t.to_string()).collect()
    }

    const START_2: &str = r#"{"t":"start","incarnation":2}"#;
    const START_5: &str = r#"{"t":"start","incarnation":5}"#;
    const CREATE: &str = r#"{"t":"create","rid":"c1","rv":1,"fields":{"tier":{"kind":"scalar","value":"gold","version":1},"notes":{"kind":"log","value":[],"version":1}}}"#;
    const RV2: &str = r#"{"t":"commit","rid":"c1","rv":2,"agent":"tier-0","task":"tier-0/0","changes":[{"f":"tier","k":"set","v":"platinum","fv":2}]}"#;
    const RV3: &str = r#"{"t":"commit","rid":"c1","rv":3,"agent":"notes-4","task":"notes-4/0","changes":[{"f":"notes","k":"append","v":"hello","fv":2}]}"#;
    const RV4: &str = r#"{"t":"commit","rid":"c1","rv":4,"agent":"tier-0","task":"tier-0/1","changes":[{"f":"tier","k":"set","v":"silver","fv":3}]}"#;

    fn only(r: &Replayed) -> &Snapshot {
        assert_eq!(r.records.len(), 1);
        &r.records[0].1
    }

    #[test]
    fn valid_log_rebuilds_values_versions_and_writers() {
        let r = replay_lines(lines(&[START_2, CREATE, RV2, RV3]));
        let s = only(&r);
        assert_eq!(s.record_version, 3);
        assert_eq!(s.fields["tier"].value, Value::Scalar(json!("platinum")));
        assert_eq!(
            (s.fields["tier"].version, &*s.fields["tier"].updated_by),
            (2, "tier-0")
        );
        assert_eq!(
            s.fields["notes"].value,
            Value::Log(imbl::vector!["hello".to_string()])
        );
        assert_eq!(
            (s.fields["notes"].version, &*s.fields["notes"].updated_by),
            (2, "notes-4")
        );
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    }

    #[test]
    fn a_gap_stops_the_record_at_the_last_contiguous_version_and_warns() {
        let r = replay_lines(lines(&[CREATE, RV2, RV4]));
        assert_eq!(only(&r).record_version, 2);
        assert_eq!(
            only(&r).fields["tier"].value,
            Value::Scalar(json!("platinum"))
        );
        assert!(
            r.warnings.iter().any(|w| w.contains("gap")),
            "{:?}",
            r.warnings
        );
    }

    #[test]
    fn out_of_order_lines_replay_in_version_order() {
        let r = replay_lines(lines(&[RV3, CREATE, RV4, RV2]));
        let s = only(&r);
        assert_eq!(s.record_version, 4);
        assert_eq!(s.fields["tier"].value, Value::Scalar(json!("silver")));
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    }

    #[test]
    fn a_torn_last_line_is_skipped_with_a_warning() {
        let torn = &RV3[..40];
        let r = replay_lines(lines(&[CREATE, RV2, torn]));
        assert_eq!(only(&r).record_version, 2);
        assert!(
            r.warnings.iter().any(|w| w.contains("line 3")),
            "{:?}",
            r.warnings
        );
    }

    #[test]
    fn incarnation_is_the_largest_start_line() {
        assert_eq!(
            replay_lines(lines(&[START_5, CREATE, START_2])).max_incarnation,
            5
        );
        assert_eq!(replay_lines(Vec::<String>::new()).max_incarnation, 0);
    }

    #[test]
    fn commits_without_a_create_are_skipped_with_a_warning() {
        let r = replay_lines(lines(&[RV2, RV3]));
        assert!(r.records.is_empty());
        assert!(
            r.warnings.iter().any(|w| w.contains("c1")),
            "{:?}",
            r.warnings
        );
    }
}
