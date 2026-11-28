// Included into each store's module by `contract_tests.rs`.

fn fields() -> imbl::OrdMap<String, Field> {
    let mut f = imbl::OrdMap::new();
    f.insert(
        "balance".to_string(),
        Field {
            value: Value::Scalar(json!(0)),
            version: 1,
            updated_by: "system".into(),
        },
    );
    f
}

fn set_balance(value: i64, expected: u64) -> CommitRequest {
    CommitRequest {
        agent_id: "billing-0".into(),
        task_id: "billing-0/0".into(),
        mode: Mode::Field,
        incarnation: 1,
        expected_record_version: None,
        lease_id: None,
        read_set: BTreeMap::new(),
        ops: vec![Op::Set {
            field: "balance".into(),
            expected_version: expected,
            value: json!(value),
        }],
    }
}

fn balance_of(s: &Snapshot) -> serde_json::Value {
    match &s.fields["balance"].value {
        Value::Scalar(v) => v.clone(),
        Value::Log(_) => panic!("balance is a log"),
    }
}

#[test]
fn create_then_get_returns_record_version_1() {
    let store = make(1);
    store.create("c1", fields()).unwrap();
    let snap = store.get("c1").unwrap();
    assert_eq!(snap.record_version, 1);
    assert_eq!(snap.version_of("balance"), 1);
}

#[test]
fn create_existing_id_is_already_exists() {
    let store = make(1);
    store.create("c1", fields()).unwrap();
    assert_eq!(
        store.create("c1", fields()).unwrap_err(),
        StoreError::AlreadyExists("c1".into())
    );
}

#[test]
fn unknown_ids_are_not_found() {
    let store = make(1);
    assert!(store.get("nope").is_none());
    assert_eq!(
        store.commit("nope", &set_balance(1, 1)).unwrap_err(),
        StoreError::NotFound("nope".into())
    );
}

#[test]
fn commit_installs_the_next_snapshot() {
    let store = make(1);
    store.create("c1", fields()).unwrap();
    let done = store.commit("c1", &set_balance(5, 1)).unwrap();
    assert_eq!(done.snapshot.record_version, 2);
    assert_eq!(done.field_versions.get("balance"), Some(&2));
    assert!(!done.stale);
    let now = store.get("c1").unwrap();
    assert_eq!((now.record_version, balance_of(&now)), (2, json!(5)));
}

#[test]
fn conflict_is_passed_through_and_changes_nothing() {
    let store = make(1);
    store.create("c1", fields()).unwrap();
    let err = store.commit("c1", &set_balance(5, 7)).unwrap_err();
    assert!(matches!(
        err,
        StoreError::Rejected(Rejection::Conflict { .. })
    ));
    assert_eq!(store.get("c1").unwrap().record_version, 1);
    assert_eq!(store.stats().conflicts_total.field, 1);
    assert_eq!(store.stats().cas_retries_total, 0);
}

#[test]
fn a_reader_keeps_its_snapshot_while_commits_happen() {
    // Readers hold an immutable snapshot: a later commit installs a new one and never edits theirs.
    let store = make(1);
    store.create("c1", fields()).unwrap();
    let before = store.get("c1").unwrap();
    store.commit("c1", &set_balance(5, 1)).unwrap();
    assert_eq!((before.record_version, balance_of(&before)), (1, json!(0)));
    assert_eq!(store.get("c1").unwrap().record_version, 2);
}

#[test]
fn reset_clears_records_and_counters_and_starts_a_new_incarnation() {
    let store = make(1);
    assert_eq!(store.incarnation(), 1);
    store.create("c1", fields()).unwrap();
    store.reset();
    assert!(store.get("c1").is_none());
    assert_eq!(store.stats().cas_retries_total, 0);
    assert_eq!(store.incarnation(), 2);
    store.create("c1", fields()).unwrap();
}

#[test]
fn commit_from_an_old_incarnation_is_rejected_after_reset() {
    let store = make(7);
    store.create("c1", fields()).unwrap();
    let mut req = set_balance(5, 1);
    req.incarnation = 7;
    store.commit("c1", &req).unwrap();
    store.reset();
    store.create("c1", fields()).unwrap();
    let err = store.commit("c1", &req).unwrap_err();
    assert!(matches!(
        err,
        StoreError::Rejected(Rejection::Conflict { .. })
    ));
}
