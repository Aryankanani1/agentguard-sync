//! Wire-format tests against the `DESIGN.md §3` examples.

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
        (ErrorCode::UpstreamError, "upstream_error"),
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

/// `DESIGN.md §3.2` create request, verbatim.
const CREATE_REQUEST: &str = r#"{
  "id": "cust-1",
  "fields": {
    "name":   { "kind": "scalar", "value": "Ada Lovelace" },
    "balance":{ "kind": "scalar", "value": 100 },
    "notes":  { "kind": "log",    "value": [] }
  }
}"#;

/// `DESIGN.md §3.3` GET response, verbatim.
const RECORD_VIEW: &str = r#"{
  "id": "cust-1",
  "record_version": 17,
  "incarnation": 3,
  "fields": {
    "balance": { "kind": "scalar", "value": 120, "version": 9,  "updated_by": "billing-1" },
    "notes":   { "kind": "log", "value": ["...last 20..."], "length": 31, "version": 31, "updated_by": "notes-4" }
  }
}"#;

#[test]
fn create_request_and_response_round_trip_design_examples() {
    let req: CreateRecordRequest = round_trip(CREATE_REQUEST);
    assert_eq!(req.fields["notes"].kind, Kind::Log);
    let resp: CreateRecordResponse =
        round_trip(r#"{ "id": "cust-1", "record_version": 1, "incarnation": 3 }"#);
    assert_eq!((resp.record_version, resp.incarnation), (1, 3));
}

#[test]
fn record_view_round_trips_design_example() {
    let view: RecordView = round_trip(RECORD_VIEW);
    assert_eq!(view.incarnation, 3);
    assert_eq!(view.fields["balance"].length, None);
    assert_eq!(view.fields["notes"].length, Some(31));
}

#[test]
fn error_body_round_trips() {
    let body: ErrorBody = round_trip(
        r#"{ "error": "kind_mismatch", "message": "set on \"notes\", which is a log field" }"#,
    );
    assert_eq!(body.error, ErrorCode::KindMismatch);
}
