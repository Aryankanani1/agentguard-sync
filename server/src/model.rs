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
}

/// A key that is present maps to `Some`, even when its value is `null`.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<serde_json::Value>, D::Error> {
    serde_json::Value::deserialize(d).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `DESIGN.md §3.4` request example, verbatim.
    const COMMIT_REQUEST: &str = r#"{
      "agent_id": "email-0",
      "task_id": "email-0/3",
      "mode": "field",
      "incarnation": 3,
      "expected_record_version": null,
      "lease_id": null,
      "read_set": { "name": 1, "tier": 4, "balance": 9 },
      "ops": [
        { "op": "set",    "field": "last_email_draft", "expected_version": 2, "value": "Dear Ada, ..." },
        { "op": "append", "field": "notes", "value": "email drafted (tier=gold)" }
      ]
    }"#;

    /// `DESIGN.md §3.4` "200 committed" example, verbatim.
    const COMMIT_RESPONSE: &str = r#"{ "committed": true, "record_version": 18, "incarnation": 3,
      "field_versions": { "last_email_draft": 3, "notes": 32 },
      "stale": false }"#;

    /// `DESIGN.md §3.4` "409 version_conflict" example, verbatim.
    const CONFLICT_RESPONSE: &str = r#"{ "committed": false, "error": "version_conflict", "record_version": 18, "incarnation": 3,
      "conflicts": [
        { "field": "tier", "expected_version": 4, "current_version": 5,
          "current_value": "platinum", "updated_by": "tier-0" }
      ] }"#;

    /// Parse `text` into `T`, serialize it back, and check the JSON is unchanged.
    fn round_trip<T: serde::Serialize + serde::de::DeserializeOwned>(text: &str) -> T {
        let original: serde_json::Value = serde_json::from_str(text).unwrap();
        let parsed: T = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), original);
        parsed
    }

    #[test]
    fn commit_request_round_trips_design_example() {
        let req: CommitRequest = round_trip(COMMIT_REQUEST);
        assert_eq!(req.agent_id, "email-0");
        assert_eq!(req.mode, Mode::Field);
        assert_eq!(req.incarnation, 3);
        assert_eq!(req.expected_record_version, None);
        assert_eq!(req.lease_id, None);
        assert_eq!(req.read_set.get("tier"), Some(&4));
        assert_eq!(
            req.ops,
            vec![
                Op::Set {
                    field: "last_email_draft".into(),
                    expected_version: 2,
                    value: json!("Dear Ada, ..."),
                },
                Op::Append {
                    field: "notes".into(),
                    value: "email drafted (tier=gold)".into(),
                },
            ]
        );
    }

    #[test]
    fn commit_response_round_trips_design_example() {
        let resp: CommitResponse = round_trip(COMMIT_RESPONSE);
        assert!(resp.committed);
        assert_eq!(resp.incarnation, 3);
        assert_eq!(resp.field_versions.get("notes"), Some(&32));
        assert!(!resp.stale);
    }

    #[test]
    fn conflict_response_round_trips_design_example() {
        let resp: ConflictResponse = round_trip(CONFLICT_RESPONSE);
        assert!(!resp.committed);
        assert_eq!(resp.incarnation, 3);
        assert_eq!(resp.error, ErrorCode::VersionConflict);
        assert_eq!(resp.conflicts[0].current_value, Some(json!("platinum")));
        assert_eq!(resp.conflicts[0].updated_by.as_deref(), Some("tier-0"));
    }

    #[test]
    fn record_mode_conflict_entry_has_no_value_fields() {
        let text = r#"{ "field": "*", "expected_version": 3, "current_version": 5 }"#;
        let entry: ConflictEntry = round_trip(text);
        assert_eq!(entry.current_value, None);
        assert_eq!(entry.updated_by, None);
    }

    #[test]
    fn null_scalar_current_value_is_kept() {
        // A scalar can hold JSON null; that must not turn into "no value".
        let text = r#"{ "field": "phone", "expected_version": 1, "current_version": 2,
                        "current_value": null, "updated_by": "enrichment-0" }"#;
        let entry: ConflictEntry = round_trip(text);
        assert_eq!(entry.current_value, Some(serde_json::Value::Null));
    }

    #[test]
    fn error_codes_match_design_section_3_7() {
        let codes = [
            (ErrorCode::BadRequest, "bad_request"),
            (ErrorCode::KindMismatch, "kind_mismatch"),
            (ErrorCode::NotFound, "not_found"),
            (ErrorCode::AlreadyExists, "already_exists"),
            (ErrorCode::VersionConflict, "version_conflict"),
            (ErrorCode::PayloadTooLarge, "payload_too_large"),
            (ErrorCode::Locked, "locked"),
            (ErrorCode::LeaseInvalid, "lease_invalid"),
            (ErrorCode::RateLimited, "rate_limited"),
            (ErrorCode::NodeUnavailable, "node_unavailable"),
            (ErrorCode::StorageUnavailable, "storage_unavailable"),
        ];
        for (code, text) in codes {
            assert_eq!(serde_json::to_value(code).unwrap(), json!(text));
        }
    }

    #[test]
    fn modes_are_lowercase_and_unknown_modes_are_rejected() {
        for (text, mode) in [
            ("\"unchecked\"", Mode::Unchecked),
            ("\"record\"", Mode::Record),
            ("\"field\"", Mode::Field),
            ("\"lease\"", Mode::Lease),
        ] {
            assert_eq!(serde_json::from_str::<Mode>(text).unwrap(), mode);
        }
        assert!(serde_json::from_str::<Mode>("\"optimistic\"").is_err());
    }

    #[test]
    fn optional_request_parts_default_to_absent() {
        let text = r#"{ "agent_id": "notes-4", "task_id": "notes-4/0", "mode": "unchecked", "incarnation": 1,
                        "ops": [ { "op": "append", "field": "notes", "value": "hi" } ] }"#;
        let req: CommitRequest = serde_json::from_str(text).unwrap();
        assert_eq!(req.expected_record_version, None);
        assert_eq!(req.lease_id, None);
        assert!(req.read_set.is_empty());
    }

    #[test]
    fn commit_request_without_incarnation_is_rejected() {
        // ADR-021: every commit must say which incarnation its versions come from.
        let text = r#"{ "agent_id": "a", "task_id": "a/0", "mode": "field",
                        "ops": [ { "op": "append", "field": "notes", "value": "hi" } ] }"#;
        assert!(serde_json::from_str::<CommitRequest>(text).is_err());
    }

    #[test]
    fn set_without_expected_version_and_unknown_ops_are_rejected() {
        let no_version = r#"{ "op": "set", "field": "tier", "value": "gold" }"#;
        assert!(serde_json::from_str::<Op>(no_version).is_err());
        let unknown_op = r#"{ "op": "delete", "field": "tier" }"#;
        assert!(serde_json::from_str::<Op>(unknown_op).is_err());
    }

    #[test]
    fn value_kind_and_absent_field_version() {
        assert_eq!(Value::Scalar(json!(100)).kind(), Kind::Scalar);
        assert_eq!(Value::Log(imbl::Vector::new()).kind(), Kind::Log);

        let mut snap = Snapshot {
            record_version: 1,
            fields: imbl::OrdMap::new(),
        };
        snap.fields.insert(
            "balance".into(),
            Field {
                value: Value::Scalar(json!(100)),
                version: 1,
                updated_by: "system".into(),
            },
        );
        assert_eq!(snap.version_of("balance"), 1);
        assert_eq!(snap.version_of("missing"), 0);
    }
}
