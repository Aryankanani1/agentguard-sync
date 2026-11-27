//! Pure commit logic (`DESIGN.md §4`). Every validation rule lives here.
//!
//! `apply` reads only the current snapshot and the request: no I/O, no
//! atomics, no clocks. The store calls it inside its compare-and-swap loop and
//! installs `Applied::next` only if the snapshot it validated is still current.

use crate::model::{
    CommitRequest, ConflictEntry, CreateRecordRequest, Field, Kind, Mode, Op, Snapshot, Value,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// FR-S17 limits.
pub const MAX_OPS: usize = 32;
pub const MAX_FIELD_NAME_LEN: usize = 64;
pub const MAX_SCALAR_BYTES: usize = 16 * 1024;
pub const MAX_LOG_ITEM_BYTES: usize = 4 * 1024;
/// Record ids: 1..=128 bytes of `[A-Za-z0-9_.:-]` (ADR-023).
pub const MAX_RECORD_ID_LEN: usize = 128;

/// Conflict-entry name for "your versions come from another incarnation" (ADR-021).
/// Field names start with `a-z`, so it can't collide with a real field.
pub const INCARNATION_FIELD: &str = "@incarnation";

/// A commit that passed validation, ready to be installed.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub next: Snapshot,
    /// The read set was out of date. Only possible in `unchecked` and `lease`
    /// mode: the checked modes reject a stale read set instead.
    pub stale: bool,
    /// New version of every field the commit touched.
    pub field_versions: BTreeMap<String, u64>,
}

/// Why a commit was not applied. `api.rs` maps each variant to a status code.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Rejection {
    #[error("version conflict on {} field(s)", conflicts.len())]
    Conflict {
        record_version: u64,
        conflicts: Vec<ConflictEntry>,
    },
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    KindMismatch(String),
    #[error("{0}")]
    PayloadTooLarge(String),
}

/// Validate `req` against `cur` and build the next snapshot. `incarnation` is
/// the node's current incarnation (ADR-021); passing it in keeps `apply` pure.
pub fn apply(cur: &Snapshot, req: &CommitRequest, incarnation: u64) -> Result<Applied, Rejection> {
    check_request(req)?;
    let checked = matches!(req.mode, Mode::Record | Mode::Field);
    if checked && req.incarnation != incarnation {
        // The caller's versions belong to an earlier incarnation and may have been
        // reused since: none of them can be compared, so this is the only entry.
        return Err(Rejection::Conflict {
            record_version: cur.record_version,
            conflicts: vec![ConflictEntry {
                field: INCARNATION_FIELD.into(),
                expected_version: req.incarnation,
                current_version: incarnation,
                current_value: None,
                updated_by: None,
            }],
        });
    }
    check_kinds(cur, &req.ops)?;

    let conflicts = find_conflicts(cur, req);
    if !conflicts.is_empty() {
        return Err(Rejection::Conflict {
            record_version: cur.record_version,
            conflicts,
        });
    }
    let stale = !req.read_set.is_empty()
        && (req.incarnation != incarnation
            || req.read_set.iter().any(|(f, v)| cur.version_of(f) != *v));

    let by: Arc<str> = req.agent_id.as_str().into();
    let mut next = cur.clone(); // cheap: persistent map, shared structure (ADR-004)
    next.record_version += 1;
    let mut field_versions = BTreeMap::new();
    for op in &req.ops {
        match op {
            Op::Set { field, value, .. } => {
                let version = cur.version_of(field) + 1; // absent field: 0 → 1
                let new = Field {
                    value: Value::Scalar(value.clone()),
                    version,
                    updated_by: by.clone(),
                };
                next.fields.insert(field.clone(), new);
            }
            Op::Append { field, value } => {
                let entry = next.fields.entry(field.clone()).or_insert_with(|| Field {
                    value: Value::Log(imbl::Vector::new()),
                    version: 0,
                    updated_by: by.clone(),
                });
                if let Value::Log(items) = &mut entry.value {
                    items.push_back(value.clone());
                }
                entry.version += 1;
                entry.updated_by = by.clone();
            }
        }
        field_versions.insert(op.field().to_string(), next.version_of(op.field()));
    }
    Ok(Applied {
        next,
        stale,
        field_versions,
    })
}

/// FR-S17 request rules that don't depend on the record.
fn check_request(req: &CommitRequest) -> Result<(), Rejection> {
    let n = req.ops.len();
    if n == 0 || n > MAX_OPS {
        return Err(bad(format!(
            "ops must hold 1..={MAX_OPS} operations, got {n}"
        )));
    }
    match req.mode {
        Mode::Record if req.expected_record_version.is_none() => {
            return Err(bad("record mode needs expected_record_version".into()));
        }
        Mode::Lease if req.lease_id.is_none() => {
            return Err(bad("lease mode needs lease_id".into()));
        }
        Mode::Unchecked | Mode::Record | Mode::Field | Mode::Lease => {}
    }
    let mut seen = BTreeSet::new();
    for op in &req.ops {
        let field = op.field();
        if !is_valid_field_name(field) {
            return Err(bad(format!(
                "invalid field name {field:?}: must match ^[a-z][a-z0-9_]{{0,63}}$"
            )));
        }
        if !seen.insert(field) {
            return Err(bad(format!(
                "field {field:?} appears more than once in ops"
            )));
        }
        match op {
            Op::Set { value, .. } => check_scalar_size(field, value)?,
            Op::Append { value, .. } => check_log_item_size(field, value)?,
        }
    }
    Ok(())
}

/// FR-S17 rules for `POST /records`: record id, field names, kinds and sizes.
/// Returns the initial fields at version 1, written by "system".
pub fn validate_create(
    req: &CreateRecordRequest,
) -> Result<imbl::OrdMap<String, Field>, Rejection> {
    if !is_valid_record_id(&req.id) {
        return Err(bad(format!(
            "invalid record id {:?}: 1..={MAX_RECORD_ID_LEN} characters from [A-Za-z0-9_.:-]",
            req.id
        )));
    }
    let system: Arc<str> = "system".into();
    let mut fields = imbl::OrdMap::new();
    for (name, init) in &req.fields {
        if !is_valid_field_name(name) {
            return Err(bad(format!(
                "invalid field name {name:?}: must match ^[a-z][a-z0-9_]{{0,63}}$"
            )));
        }
        let value = match init.kind {
            Kind::Scalar => {
                check_scalar_size(name, &init.value)?;
                Value::Scalar(init.value.clone())
            }
            Kind::Log => {
                let Some(items) = init.value.as_array() else {
                    return Err(bad(format!("log field {name:?} needs an array of strings")));
                };
                let mut log = imbl::Vector::new();
                for item in items {
                    let Some(text) = item.as_str() else {
                        return Err(bad(format!("log field {name:?} needs an array of strings")));
                    };
                    check_log_item_size(name, text)?;
                    log.push_back(text.to_string());
                }
                Value::Log(log)
            }
        };
        let field = Field {
            value,
            version: 1,
            updated_by: system.clone(),
        };
        fields.insert(name.clone(), field);
    }
    Ok(fields)
}

fn check_scalar_size(field: &str, value: &serde_json::Value) -> Result<(), Rejection> {
    let size = serde_json::to_vec(value).map_or(usize::MAX, |b| b.len());
    if size > MAX_SCALAR_BYTES {
        return Err(Rejection::PayloadTooLarge(format!(
            "scalar for {field:?} is {size} bytes; the limit is {MAX_SCALAR_BYTES}"
        )));
    }
    Ok(())
}

fn check_log_item_size(field: &str, item: &str) -> Result<(), Rejection> {
    if item.len() > MAX_LOG_ITEM_BYTES {
        return Err(Rejection::PayloadTooLarge(format!(
            "log item for {field:?} is {} bytes; the limit is {MAX_LOG_ITEM_BYTES}",
            item.len()
        )));
    }
    Ok(())
}

/// `set` needs a scalar (or absent) field, `append` a log (or absent) field.
fn check_kinds(cur: &Snapshot, ops: &[Op]) -> Result<(), Rejection> {
    for op in ops {
        let (name, wanted) = match op {
            Op::Set { .. } => ("set", Kind::Scalar),
            Op::Append { .. } => ("append", Kind::Log),
        };
        if let Some(existing) = cur.fields.get(op.field())
            && existing.value.kind() != wanted
        {
            return Err(Rejection::KindMismatch(format!(
                "{name} on {:?}, which is a {} field",
                op.field(),
                kind_name(existing.value.kind())
            )));
        }
    }
    Ok(())
}

/// The version checks of each mode (`DESIGN.md §5`). Appends add no entries.
fn find_conflicts(cur: &Snapshot, req: &CommitRequest) -> Vec<ConflictEntry> {
    let mut out = Vec::new();
    match req.mode {
        Mode::Unchecked | Mode::Lease => {} // lease validity is checked by the store
        Mode::Record => {
            if let Some(expected) = req.expected_record_version
                && expected != cur.record_version
            {
                out.push(ConflictEntry {
                    field: "*".into(),
                    expected_version: expected,
                    current_version: cur.record_version,
                    current_value: None,
                    updated_by: None,
                });
                // Informational: which of the fields the agent used changed.
                push_stale_read_set(cur, req, &mut out);
            }
        }
        Mode::Field => {
            push_stale_read_set(cur, req, &mut out);
            for op in &req.ops {
                if let Op::Set {
                    field,
                    expected_version,
                    ..
                } = op
                    && cur.version_of(field) != *expected_version
                    && !out.iter().any(|c| &c.field == field)
                {
                    out.push(field_conflict(cur, field, *expected_version));
                }
            }
        }
    }
    out
}

fn push_stale_read_set(cur: &Snapshot, req: &CommitRequest, out: &mut Vec<ConflictEntry>) {
    for (field, expected) in &req.read_set {
        if cur.version_of(field) != *expected {
            out.push(field_conflict(cur, field, *expected));
        }
    }
}

/// A conflict entry with everything a client needs to rebase (FR-S08).
fn field_conflict(cur: &Snapshot, field: &str, expected: u64) -> ConflictEntry {
    let current = cur.fields.get(field);
    ConflictEntry {
        field: field.to_string(),
        expected_version: expected,
        current_version: current.map_or(0, |f| f.version),
        current_value: current.map(|f| f.value.to_json()),
        updated_by: current.map(|f| f.updated_by.to_string()),
    }
}

/// `^[a-z][a-z0-9_]{0,63}$`, checked without a regex dependency.
fn is_valid_field_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= MAX_FIELD_NAME_LEN
        && matches!(bytes.next(), Some(b'a'..=b'z'))
        && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

fn is_valid_record_id(id: &str) -> bool {
    (1..=MAX_RECORD_ID_LEN).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Scalar => "scalar",
        Kind::Log => "log",
    }
}

fn bad(message: String) -> Rejection {
    Rejection::BadRequest(message)
}

#[cfg(test)]
mod create_tests;
#[cfg(test)]
mod tests;
