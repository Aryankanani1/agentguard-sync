//! The JSON-lines commit-log format (`DESIGN.md §7`, ADR-021).

use crate::model::{CommitRequest, Field, Kind, Op};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One line of `commits.log`, tagged by `"t"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum LogLine {
    /// Written and fsynced at every start (and reset) before the node serves.
    Start { incarnation: u64 },
    Create {
        rid: String,
        rv: u64,
        fields: BTreeMap<String, LoggedField>,
    },
    Commit {
        rid: String,
        rv: u64,
        agent: String,
        task: String,
        changes: Vec<Change>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoggedField {
    pub kind: Kind,
    /// A scalar, or a log's items as an array of strings.
    pub value: serde_json::Value,
    pub version: u64,
}

/// One op of a commit with the field version it produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub f: String,
    pub k: ChangeKind,
    pub v: serde_json::Value,
    pub fv: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Set,
    Append,
}

pub fn start_line(incarnation: u64) -> Result<String, serde_json::Error> {
    serde_json::to_string(&LogLine::Start { incarnation })
}

pub fn create_line(
    rid: &str,
    fields: &imbl::OrdMap<String, Field>,
) -> Result<String, serde_json::Error> {
    let fields = fields
        .iter()
        .map(|(name, f)| {
            let logged = LoggedField {
                kind: f.value.kind(),
                value: f.value.to_json(),
                version: f.version,
            };
            (name.clone(), logged)
        })
        .collect();
    serde_json::to_string(&LogLine::Create {
        rid: rid.to_string(),
        rv: 1,
        fields,
    })
}

/// `field_versions` is `Applied::field_versions`: the new version of every touched field.
pub fn commit_line(
    rid: &str,
    rv: u64,
    req: &CommitRequest,
    field_versions: &BTreeMap<String, u64>,
) -> Result<String, serde_json::Error> {
    let changes = req
        .ops
        .iter()
        .map(|op| {
            let (k, v) = match op {
                Op::Set { value, .. } => (ChangeKind::Set, value.clone()),
                Op::Append { value, .. } => {
                    (ChangeKind::Append, serde_json::Value::from(value.as_str()))
                }
            };
            let fv = field_versions.get(op.field()).copied().unwrap_or_default();
            Change {
                f: op.field().to_string(),
                k,
                v,
                fv,
            }
        })
        .collect();
    serde_json::to_string(&LogLine::Commit {
        rid: rid.to_string(),
        rv,
        agent: req.agent_id.clone(),
        task: req.task_id.clone(),
        changes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CommitRequest, Field, Mode, Op, Value};
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn lines_round_trip_the_design_formats() {
        for text in [
            r#"{"t":"start","incarnation":3}"#,
            r#"{"t":"create","rid":"cust-1","rv":1,"fields":{"name":{"kind":"scalar","value":"Ada","version":1}}}"#,
            r#"{"t":"commit","rid":"cust-1","rv":18,"agent":"email-0","task":"email-0/3","changes":[{"f":"last_email_draft","k":"set","v":"Dear Ada...","fv":3},{"f":"notes","k":"append","v":"email drafted","fv":32}]}"#,
        ] {
            let line: LogLine = serde_json::from_str(text).unwrap();
            assert_eq!(
                serde_json::to_value(&line).unwrap(),
                serde_json::from_str::<serde_json::Value>(text).unwrap()
            );
        }
    }

    #[test]
    fn commit_line_records_each_change_with_its_new_version() {
        let req = CommitRequest {
            agent_id: "email-0".into(),
            task_id: "email-0/3".into(),
            mode: Mode::Field,
            incarnation: 1,
            expected_record_version: None,
            lease_id: None,
            read_set: BTreeMap::new(),
            ops: vec![
                Op::Set {
                    field: "draft".into(),
                    expected_version: 2,
                    value: json!("hi"),
                },
                Op::Append {
                    field: "notes".into(),
                    value: "sent".into(),
                },
            ],
        };
        let versions = BTreeMap::from([("draft".to_string(), 3), ("notes".to_string(), 32)]);
        let text = commit_line("cust-1", 18, &req, &versions).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            json!({
                "t": "commit", "rid": "cust-1", "rv": 18, "agent": "email-0", "task": "email-0/3",
                "changes": [{ "f": "draft", "k": "set", "v": "hi", "fv": 3 }, { "f": "notes", "k": "append", "v": "sent", "fv": 32 }]
            })
        );
    }

    #[test]
    fn create_line_keeps_kinds_values_and_versions() {
        let mut fields = imbl::OrdMap::new();
        fields.insert(
            "notes".to_string(),
            Field {
                value: Value::Log(imbl::vector!["a".to_string()]),
                version: 1,
                updated_by: "system".into(),
            },
        );
        let text = create_line("cust-1", &fields).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            json!({
                "t": "create", "rid": "cust-1", "rv": 1,
                "fields": { "notes": { "kind": "log", "value": ["a"], "version": 1 } }
            })
        );
    }
}
