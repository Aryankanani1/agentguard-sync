//! One test per branch of `run()` (TASKS.md T1.2, NFR-COR-06).

use super::*;
use crate::model::{CommitRequest, ConflictEntry, Field, Mode, Op, Snapshot, Value};
use serde_json::json;
use std::collections::BTreeMap;

/// The node's current incarnation in these tests (ADR-021).
const INC: u64 = 3;

fn run(cur: &Snapshot, req: &CommitRequest) -> Result<Applied, Rejection> {
    apply(cur, req, INC)
}

fn scalar(v: serde_json::Value, version: u64, by: &str) -> Field {
    Field {
        value: Value::Scalar(v),
        version,
        updated_by: by.into(),
    }
}

/// A CRM record at record version 17.
fn snap() -> Snapshot {
    let mut fields = imbl::OrdMap::new();
    fields.insert("name".to_string(), scalar(json!("Ada"), 1, "system"));
    fields.insert("tier".to_string(), scalar(json!("platinum"), 5, "tier-0"));
    fields.insert("balance".to_string(), scalar(json!(100), 9, "billing-1"));
    fields.insert("phone".to_string(), scalar(json!(null), 2, "enrichment-0"));
    fields.insert(
        "notes".to_string(),
        Field {
            value: Value::Log(imbl::vector!["first".to_string()]),
            version: 1,
            updated_by: "system".into(),
        },
    );
    Snapshot {
        record_version: 17,
        fields,
    }
}

fn req(mode: Mode, read_set: &[(&str, u64)], ops: Vec<Op>) -> CommitRequest {
    CommitRequest {
        agent_id: "email-0".into(),
        task_id: "email-0/3".into(),
        mode,
        incarnation: INC,
        expected_record_version: None,
        lease_id: None,
        read_set: read_set
            .iter()
            .map(|(f, v)| (f.to_string(), *v))
            .collect::<BTreeMap<_, _>>(),
        ops,
    }
}

fn set(field: &str, expected_version: u64, value: serde_json::Value) -> Op {
    Op::Set {
        field: field.into(),
        expected_version,
        value,
    }
}

fn append(field: &str, value: &str) -> Op {
    Op::Append {
        field: field.into(),
        value: value.into(),
    }
}

fn conflicts(r: Result<Applied, Rejection>) -> (u64, Vec<ConflictEntry>) {
    match r {
        Err(Rejection::Conflict {
            record_version,
            conflicts,
        }) => (record_version, conflicts),
        other => panic!("expected a conflict, got {other:?}"),
    }
}

fn scalar_of(s: &Snapshot, f: &str) -> serde_json::Value {
    match &s.fields[f].value {
        Value::Scalar(v) => v.clone(),
        Value::Log(_) => panic!("{f} is a log"),
    }
}

// ---- unchecked -------------------------------------------------------------

#[test]
fn unchecked_commits_with_stale_read_set_and_flags_it() {
    let r = req(
        Mode::Unchecked,
        &[("tier", 4)],
        vec![set("last_email_draft", 0, json!("hi"))],
    );
    let out = run(&snap(), &r).unwrap();
    assert!(out.stale);
}

#[test]
fn unchecked_with_current_read_set_is_not_stale() {
    let r = req(
        Mode::Unchecked,
        &[("tier", 5)],
        vec![set("tier", 0, json!("gold"))],
    );
    assert!(!run(&snap(), &r).unwrap().stale);
}

// ---- record ----------------------------------------------------------------

#[test]
fn record_mode_match_commits() {
    let mut r = req(Mode::Record, &[], vec![set("tier", 0, json!("gold"))]);
    r.expected_record_version = Some(17);
    let out = run(&snap(), &r).unwrap();
    assert_eq!(out.next.record_version, 18);
    assert!(!out.stale);
}

#[test]
fn record_mode_mismatch_conflicts_with_star_entry() {
    let mut r = req(Mode::Record, &[], vec![set("balance", 0, json!(5))]);
    r.expected_record_version = Some(16);
    let (rv, c) = conflicts(run(&snap(), &r));
    assert_eq!(rv, 17);
    assert_eq!(
        c,
        vec![ConflictEntry {
            field: "*".into(),
            expected_version: 16,
            current_version: 17,
            current_value: None,
            updated_by: None
        }]
    );
}

#[test]
fn record_mode_mismatch_also_lists_changed_read_set_fields() {
    let mut r = req(
        Mode::Record,
        &[("tier", 4), ("name", 1)],
        vec![set("balance", 0, json!(5))],
    );
    r.expected_record_version = Some(16);
    let (_, c) = conflicts(run(&snap(), &r));
    let names: Vec<&str> = c.iter().map(|e| e.field.as_str()).collect();
    assert_eq!(names, vec!["*", "tier"]);
}

#[test]
fn record_mode_append_only_commit_still_checks_record_version() {
    // ADR-019: an append adds no conflict entry, but `record` mode checks the whole record.
    let mut r = req(Mode::Record, &[], vec![append("notes", "hi")]);
    r.expected_record_version = Some(16);
    let (_, c) = conflicts(run(&snap(), &r));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].field, "*");
}

#[test]
fn record_mode_without_expected_version_is_bad_request() {
    let r = req(Mode::Record, &[], vec![set("tier", 0, json!("gold"))]);
    assert!(matches!(run(&snap(), &r), Err(Rejection::BadRequest(_))));
}

// ---- field -----------------------------------------------------------------

#[test]
fn field_mode_match_commits() {
    let r = req(
        Mode::Field,
        &[("name", 1), ("tier", 5), ("balance", 9)],
        vec![set("last_email_draft", 0, json!("Dear Ada"))],
    );
    let out = run(&snap(), &r).unwrap();
    assert!(!out.stale);
    assert_eq!(out.next.version_of("last_email_draft"), 1);
}

#[test]
fn field_mode_set_version_mismatch_conflicts_with_current_value() {
    let r = req(Mode::Field, &[], vec![set("tier", 4, json!("gold"))]);
    let (rv, c) = conflicts(run(&snap(), &r));
    assert_eq!(rv, 17);
    assert_eq!(
        c,
        vec![ConflictEntry {
            field: "tier".into(),
            expected_version: 4,
            current_version: 5,
            current_value: Some(json!("platinum")),
            updated_by: Some("tier-0".into()),
        }]
    );
}

#[test]
fn field_mode_rejects_stale_read_set_on_unwritten_field() {
    // FR-S07: the agent read phone@1, someone set phone (now 2); writing only the draft must fail.
    let r = req(
        Mode::Field,
        &[("phone", 1)],
        vec![set("last_email_draft", 0, json!("hi"))],
    );
    let (_, c) = conflicts(run(&snap(), &r));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].field, "phone");
    assert_eq!((c[0].expected_version, c[0].current_version), (1, 2));
    assert_eq!(c[0].current_value, Some(json!(null)));
}

#[test]
fn field_mode_conflict_list_is_deduplicated() {
    let r = req(
        Mode::Field,
        &[("tier", 4)],
        vec![set("tier", 4, json!("gold"))],
    );
    let (_, c) = conflicts(run(&snap(), &r));
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].field, "tier");
}

#[test]
fn field_mode_conflict_on_absent_field_has_no_value() {
    let r = req(
        Mode::Field,
        &[],
        vec![set("last_email_draft", 2, json!("hi"))],
    );
    let (_, c) = conflicts(run(&snap(), &r));
    assert_eq!(
        (
            c[0].current_version,
            c[0].current_value.clone(),
            c[0].updated_by.clone()
        ),
        (0, None, None)
    );
}

#[test]
fn appends_never_conflict_in_field_mode() {
    // Other fields moved on (tier is 5, balance is 9); an append with an empty read set still commits.
    let r = req(Mode::Field, &[], vec![append("notes", "email drafted")]);
    assert!(run(&snap(), &r).is_ok());
}

// ---- lease -----------------------------------------------------------------

#[test]
fn lease_mode_ignores_versions_and_flags_stale_read_set() {
    let mut r = req(
        Mode::Lease,
        &[("tier", 4)],
        vec![set("tier", 1, json!("gold"))],
    );
    r.lease_id = Some("l-1".into());
    let out = run(&snap(), &r).unwrap();
    assert!(out.stale);
    assert_eq!(scalar_of(&out.next, "tier"), json!("gold"));
}

#[test]
fn lease_mode_without_lease_id_is_bad_request() {
    let r = req(Mode::Lease, &[], vec![set("tier", 0, json!("gold"))]);
    assert!(matches!(run(&snap(), &r), Err(Rejection::BadRequest(_))));
}

// ---- ops on absent fields, kinds -------------------------------------------

#[test]
fn set_on_absent_field_with_expected_zero_creates_scalar_at_version_1() {
    let r = req(
        Mode::Field,
        &[],
        vec![set("last_email_draft", 0, json!("hi"))],
    );
    let out = run(&snap(), &r).unwrap();
    let f = &out.next.fields["last_email_draft"];
    assert_eq!((f.version, f.value.kind()), (1, Kind::Scalar));
}

#[test]
fn append_to_absent_field_creates_log() {
    let r = req(Mode::Field, &[], vec![append("audit", "created")]);
    let out = run(&snap(), &r).unwrap();
    let f = &out.next.fields["audit"];
    assert_eq!(f.version, 1);
    assert_eq!(f.value, Value::Log(imbl::vector!["created".to_string()]));
}

#[test]
fn set_on_log_field_is_kind_mismatch() {
    let r = req(Mode::Unchecked, &[], vec![set("notes", 1, json!("x"))]);
    assert!(matches!(run(&snap(), &r), Err(Rejection::KindMismatch(_))));
}

#[test]
fn append_to_scalar_field_is_kind_mismatch() {
    let r = req(Mode::Unchecked, &[], vec![append("tier", "x")]);
    assert!(matches!(run(&snap(), &r), Err(Rejection::KindMismatch(_))));
}

// ---- input limits (FR-S17) --------------------------------------------------

#[test]
fn duplicate_field_in_ops_is_bad_request() {
    let r = req(
        Mode::Unchecked,
        &[],
        vec![set("tier", 0, json!("a")), set("tier", 0, json!("b"))],
    );
    assert!(matches!(run(&snap(), &r), Err(Rejection::BadRequest(_))));
}

#[test]
fn op_count_must_be_1_to_32() {
    let ops = |n: usize| {
        (0..n)
            .map(|i| append(&format!("log_{i}"), "x"))
            .collect::<Vec<_>>()
    };
    assert!(run(&snap(), &req(Mode::Unchecked, &[], ops(32))).is_ok());
    assert!(matches!(
        run(&snap(), &req(Mode::Unchecked, &[], ops(33))),
        Err(Rejection::BadRequest(_))
    ));
    assert!(matches!(
        run(&snap(), &req(Mode::Unchecked, &[], ops(0))),
        Err(Rejection::BadRequest(_))
    ));
}

#[test]
fn field_names_must_match_the_pattern() {
    let longest_ok = format!("a{}", "b".repeat(63));
    for ok in ["a", "last_email_draft", "x9_", longest_ok.as_str()] {
        assert!(
            run(&snap(), &req(Mode::Unchecked, &[], vec![append(ok, "x")])).is_ok(),
            "{ok}"
        );
    }
    let too_long = format!("a{}", "b".repeat(64));
    for bad in [
        "",
        "Tier",
        "1abc",
        "_x",
        "a-b",
        "a b",
        "tíer",
        too_long.as_str(),
    ] {
        let r = req(Mode::Unchecked, &[], vec![append(bad, "x")]);
        assert!(
            matches!(run(&snap(), &r), Err(Rejection::BadRequest(_))),
            "{bad:?}"
        );
    }
}

#[test]
fn scalar_over_16_kib_is_payload_too_large() {
    // JSON size counts the quotes: 16,382 chars + 2 quotes = 16,384 bytes is the largest allowed.
    let at_limit = json!("x".repeat(16_382));
    assert!(
        run(
            &snap(),
            &req(Mode::Unchecked, &[], vec![set("blob", 0, at_limit)])
        )
        .is_ok()
    );
    let over = json!("x".repeat(16_383));
    let r = req(Mode::Unchecked, &[], vec![set("blob", 0, over)]);
    assert!(matches!(
        run(&snap(), &r),
        Err(Rejection::PayloadTooLarge(_))
    ));
}

#[test]
fn log_item_over_4_kib_is_payload_too_large() {
    assert!(
        run(
            &snap(),
            &req(
                Mode::Unchecked,
                &[],
                vec![append("notes", &"x".repeat(4_096))]
            )
        )
        .is_ok()
    );
    let r = req(
        Mode::Unchecked,
        &[],
        vec![append("notes", &"x".repeat(4_097))],
    );
    assert!(matches!(
        run(&snap(), &r),
        Err(Rejection::PayloadTooLarge(_))
    ));
}

// ---- the new snapshot --------------------------------------------------------

#[test]
fn versions_increment_and_updated_by_is_set_on_touched_fields_only() {
    let r = req(
        Mode::Field,
        &[("tier", 5), ("balance", 9)],
        vec![
            set("balance", 9, json!(120)),
            append("notes", "billing updated"),
        ],
    );
    let cur = snap();
    let out = run(&cur, &r).unwrap();
    assert_eq!(out.next.record_version, cur.record_version + 1);
    assert_eq!(out.next.version_of("balance"), 10);
    assert_eq!(out.next.version_of("notes"), 2);
    assert_eq!(out.next.version_of("tier"), 5);
    assert_eq!(&*out.next.fields["balance"].updated_by, "email-0");
    assert_eq!(&*out.next.fields["notes"].updated_by, "email-0");
    assert_eq!(&*out.next.fields["tier"].updated_by, "tier-0");
    assert_eq!(scalar_of(&out.next, "balance"), json!(120));
    assert_eq!(
        out.field_versions,
        BTreeMap::from([("balance".to_string(), 10), ("notes".to_string(), 2)])
    );
}

#[test]
fn apply_never_changes_the_current_snapshot() {
    let cur = snap();
    let before = cur.clone();
    let r = req(
        Mode::Unchecked,
        &[],
        vec![set("tier", 0, json!("gold")), append("notes", "x")],
    );
    let out = run(&cur, &r).unwrap();
    assert_eq!(cur, before);
    assert_ne!(out.next, before);
}

// ---- incarnation (ADR-021) ---------------------------------------------------

fn incarnation_entry(sent: u64) -> ConflictEntry {
    ConflictEntry {
        field: INCARNATION_FIELD.into(),
        expected_version: sent,
        current_version: INC,
        current_value: None,
        updated_by: None,
    }
}

#[test]
fn old_incarnation_in_field_mode_is_one_incarnation_conflict() {
    // Versions from an older incarnation mean nothing, so no field entries are listed.
    let mut r = req(
        Mode::Field,
        &[("tier", 4)],
        vec![set("tier", 4, json!("gold"))],
    );
    r.incarnation = INC - 1;
    let (rv, c) = conflicts(run(&snap(), &r));
    assert_eq!(rv, 17);
    assert_eq!(c, vec![incarnation_entry(INC - 1)]);
}

#[test]
fn old_incarnation_in_record_mode_conflicts_even_if_record_version_matches() {
    let mut r = req(Mode::Record, &[], vec![set("tier", 0, json!("gold"))]);
    r.expected_record_version = Some(17);
    r.incarnation = INC - 1;
    let (_, c) = conflicts(run(&snap(), &r));
    assert_eq!(c, vec![incarnation_entry(INC - 1)]);
}

#[test]
fn old_incarnation_in_unchecked_mode_commits_and_is_stale_only_with_a_read_set() {
    let mut with_read_set = req(
        Mode::Unchecked,
        &[("tier", 5)],
        vec![set("tier", 0, json!("gold"))],
    );
    with_read_set.incarnation = INC - 1;
    assert!(run(&snap(), &with_read_set).unwrap().stale);
    let mut without = req(Mode::Unchecked, &[], vec![set("tier", 0, json!("gold"))]);
    without.incarnation = INC - 1;
    assert!(!run(&snap(), &without).unwrap().stale);
}

#[test]
fn old_incarnation_in_lease_mode_commits_and_is_stale_with_a_read_set() {
    let mut r = req(
        Mode::Lease,
        &[("tier", 5)],
        vec![set("tier", 0, json!("gold"))],
    );
    r.lease_id = Some("l-1".into());
    r.incarnation = INC - 1;
    assert!(run(&snap(), &r).unwrap().stale);
}
