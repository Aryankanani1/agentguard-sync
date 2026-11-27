//! `validate_create` (FR-S17 rules for `POST /records`).

use super::*;
use crate::model::{CreateRecordRequest, FieldInit, Kind, Value};
use serde_json::json;
use std::collections::BTreeMap;

fn create(id: &str, fields: &[(&str, Kind, serde_json::Value)]) -> CreateRecordRequest {
    CreateRecordRequest {
        id: id.into(),
        fields: fields
            .iter()
            .map(|(n, k, v)| {
                (
                    n.to_string(),
                    FieldInit {
                        kind: *k,
                        value: v.clone(),
                    },
                )
            })
            .collect::<BTreeMap<_, _>>(),
    }
}

#[test]
fn valid_create_gives_version_1_fields_by_system() {
    let req = create(
        "cust-1",
        &[
            ("balance", Kind::Scalar, json!(100)),
            ("notes", Kind::Log, json!(["a", "b"])),
        ],
    );
    let fields = validate_create(&req).unwrap();
    assert_eq!(fields["balance"].version, 1);
    assert_eq!(&*fields["balance"].updated_by, "system");
    assert_eq!(
        fields["notes"].value,
        Value::Log(imbl::vector!["a".to_string(), "b".to_string()])
    );
}

#[test]
fn record_without_fields_is_allowed() {
    assert!(validate_create(&create("cust-2", &[])).unwrap().is_empty());
}

#[test]
fn record_ids_must_be_1_to_128_safe_characters() {
    for ok in ["cust-1", "a", "Cust_1.v2:x"] {
        assert!(validate_create(&create(ok, &[])).is_ok(), "{ok}");
    }
    let too_long = "a".repeat(129);
    for bad in ["", "a/b", "a b", "ä", too_long.as_str()] {
        assert!(
            matches!(
                validate_create(&create(bad, &[])),
                Err(Rejection::BadRequest(_))
            ),
            "{bad:?}"
        );
    }
}

#[test]
fn create_field_names_follow_the_commit_rules() {
    let req = create("cust-1", &[("Tier", Kind::Scalar, json!("gold"))]);
    assert!(matches!(
        validate_create(&req),
        Err(Rejection::BadRequest(_))
    ));
}

#[test]
fn log_field_must_be_an_array_of_strings() {
    for bad in [json!("x"), json!([1, 2]), json!(null)] {
        let req = create("cust-1", &[("notes", Kind::Log, bad.clone())]);
        assert!(
            matches!(validate_create(&req), Err(Rejection::BadRequest(_))),
            "{bad}"
        );
    }
}

#[test]
fn create_sizes_follow_the_commit_limits() {
    let big_scalar = create(
        "cust-1",
        &[("blob", Kind::Scalar, json!("x".repeat(16_383)))],
    );
    assert!(matches!(
        validate_create(&big_scalar),
        Err(Rejection::PayloadTooLarge(_))
    ));
    let big_item = create(
        "cust-1",
        &[("notes", Kind::Log, json!(["x".repeat(4_097)]))],
    );
    assert!(matches!(
        validate_create(&big_item),
        Err(Rejection::PayloadTooLarge(_))
    ));
}
