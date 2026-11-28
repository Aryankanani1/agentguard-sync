//! Data model and the commit wire format (`DESIGN.md §2`, `§3.4`, `§3.7`).
//!
//! Core types (`Value`, `Field`, `Snapshot`) are what the store keeps; the
//! request/response types are the JSON on the wire, field for field.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The two kinds of field (`DESIGN.md §2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Replaced by `set`.
    Scalar,
    /// Grown by `append`; never conflicts.
    Log,
}

/// A field's value. The variant decides the kind, so a log can't hold a
/// scalar and a scalar can't hold a log.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// string | number | bool | null | object
    Scalar(serde_json::Value),
    /// Persistent vector: cheap clone, O(log n) append (ADR-004).
    Log(imbl::Vector<String>),
}

impl Value {
    pub fn kind(&self) -> Kind {
        match self {
            Value::Scalar(_) => Kind::Scalar,
            Value::Log(_) => Kind::Log,
        }
    }

    /// The value as JSON: the scalar itself, or the log as an array of strings.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Value::Scalar(v) => v.clone(),
            Value::Log(items) => items.iter().cloned().collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub value: Value,
    /// 1 on create; +1 per committed write to this field.
    pub version: u64,
    /// `agent_id` of the last writer ("system" on create).
    pub updated_by: Arc<str>,
}

/// One immutable version of a record. Commits build a new one; they never
/// change a published snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// 1 on create; +1 per commit.
    pub record_version: u64,
    pub fields: imbl::OrdMap<String, Field>,
}

impl Snapshot {
    /// Current version of `field`; an absent field has version 0.
    pub fn version_of(&self, field: &str) -> u64 {
        self.fields.get(field).map_or(0, |f| f.version)
    }
}

/// How a commit is checked (`DESIGN.md §5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Last-write-wins: no checks.
    Unchecked,
    /// Whole-record OCC: `expected_record_version` must match.
    Record,
    /// Per-field OCC: every `read_set` field and every `set` field must match.
    Field,
    /// The caller must hold a valid lease.
    Lease,
}

impl Mode {
    /// The wire name, also used in logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Unchecked => "unchecked",
            Mode::Record => "record",
            Mode::Field => "field",
            Mode::Lease => "lease",
        }
    }
}

/// One operation in a commit, tagged by `"op"` on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Op {
    /// Replace a scalar. `expected_version` is checked in `field` mode only.
    Set {
        field: String,
        expected_version: u64,
        value: serde_json::Value,
    },
    /// Add one item to a log field.
    Append { field: String, value: String },
}

impl Op {
    /// The field this op writes.
    pub fn field(&self) -> &str {
        match self {
            Op::Set { field, .. } | Op::Append { field, .. } => field,
        }
    }
}

/// Body of `POST /records/{id}/commit`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommitRequest {
    pub agent_id: String,
    pub task_id: String,
    pub mode: Mode,
    /// The incarnation the agent's versions come from (ADR-021). Checked in
    /// `record` and `field` mode; makes a read set stale in the other modes.
    pub incarnation: u64,
    /// Required in `record` mode, ignored otherwise.
    #[serde(default)]
    pub expected_record_version: Option<u64>,
    /// Required in `lease` mode, ignored otherwise.
    #[serde(default)]
    pub lease_id: Option<String>,
    /// field → version the agent used. Validated in `field` mode; used for
    /// stale accounting in every mode (FR-S11).
    #[serde(default)]
    pub read_set: BTreeMap<String, u64>,
    pub ops: Vec<Op>,
}

/// 200 body of a successful commit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommitResponse {
    pub committed: bool,
    pub record_version: u64,
    pub incarnation: u64,
    pub field_versions: BTreeMap<String, u64>,
    pub stale: bool,
}

/// 409 body: everything a client needs to rebase without another GET (FR-S08).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConflictResponse {
    pub committed: bool,
    pub error: ErrorCode,
    pub record_version: u64,
    pub incarnation: u64,
    pub conflicts: Vec<ConflictEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConflictEntry {
    /// Field name, `"*"` for the whole record in `record` mode, or
    /// `"@incarnation"` when the commit came from another incarnation (ADR-021).
    pub field: String,
    pub expected_version: u64,
    pub current_version: u64,
    /// Absent for `"*"` and for fields that don't exist. `Some(Null)` is a
    /// scalar whose value is JSON null.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub current_value: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

/// One field in `POST /records` (`DESIGN.md §3.2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldInit {
    pub kind: Kind,
    /// A scalar's value, or a log's items as an array of strings.
    pub value: serde_json::Value,
}

/// Body of `POST /records`. A record may start with no fields (ADR-023).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateRecordRequest {
    pub id: String,
    #[serde(default)]
    pub fields: BTreeMap<String, FieldInit>,
}

/// 201 body of `POST /records`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateRecordResponse {
    pub id: String,
    pub record_version: u64,
    pub incarnation: u64,
}

/// 200 body of `GET /records/{id}` (`DESIGN.md §3.3`): one snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordView {
    pub id: String,
    pub record_version: u64,
    pub incarnation: u64,
    pub fields: BTreeMap<String, FieldView>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldView {
    pub kind: Kind,
    /// The scalar, or the last `log_tail` log items.
    pub value: serde_json::Value,
    /// Full log length; absent for scalars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
    pub version: u64,
    pub updated_by: String,
}

/// Body of `POST /records/{id}/lease` (`DESIGN.md §3.5`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeaseRequest {
    pub agent_id: String,
    /// 1..=86,400,000 (24 h), ADR-024.
    pub ttl_ms: u64,
}

/// 200 body of a granted lease. `expires_at_ms` is wall-clock, for display only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeaseResponse {
    pub lease_id: String,
    pub expires_at_ms: u64,
}

/// 429 `rate_limited` body: the `§3.7` fields plus when one token is back (§16.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateLimitedBody {
    pub error: ErrorCode,
    pub message: String,
    pub retry_after_ms: u64,
}

/// 423 `locked` body: the `§3.7` fields plus who holds the lease and for how long.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LockedBody {
    pub error: ErrorCode,
    pub message: String,
    pub held_by: String,
    pub retry_after_ms: u64,
}

/// `GET /stats` body (`DESIGN.md §3.6`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatsResponse {
    pub commits_total: ModeCounts,
    pub conflicts_total: CheckedModeCounts,
    pub cas_retries_total: u64,
    pub stale_commits_total: u64,
    pub leases: LeaseStats,
    pub records: u64,
    pub wal_bytes: u64,
    /// Commits refused by the rate limiter (T4.3); 0 when it is off.
    pub rate_limited_total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModeCounts {
    pub unchecked: u64,
    pub record: u64,
    pub field: u64,
    pub lease: u64,
}

/// Only `record` and `field` mode can conflict.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckedModeCounts {
    pub record: u64,
    pub field: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeaseStats {
    pub granted: u64,
    pub denied: u64,
    pub expired: u64,
}

/// Body of every error except 409 `version_conflict` (`DESIGN.md §3.7`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorCode,
    pub message: String,
}

/// Error codes of `DESIGN.md §3.7`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    KindMismatch,
    NotFound,
    AlreadyExists,
    VersionConflict,
    PayloadTooLarge,
    Locked,
    LeaseInvalid,
    RateLimited,
    NodeUnavailable,
    StorageUnavailable,
    /// Router only: forwarding failed after the request may have reached the node (ADR-037).
    UpstreamError,
}

/// A key that is present maps to `Some`, even when its value is `null`.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<serde_json::Value>, D::Error> {
    serde_json::Value::deserialize(d).map(Some)
}

#[cfg(test)]
mod tests;
