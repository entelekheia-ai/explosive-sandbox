// SPDX-License-Identifier: Apache-2.0
//! The published documents: their JSON Schemas, and spec text checked against its schema and the policy.

use std::path::Path;

use schemars::{JsonSchema, schema_for};

use crate::policy::{self, Policy, Refusal, resolve};
use crate::spec::RunSpec;
use crate::state::{self, JournalEntry, QueueEntry};
use crate::status::Status;
use crate::verdict::Verdict;

/// A document with a published schema.
#[derive(Clone, Copy)]
pub enum Document {
    RunSpec,
    Verdict,
    Policy,
    QueueEntry,
    JournalEntry,
    Status,
}

/// The JSON Schema of a document, as a JSON value.
pub fn schema_of(document: Document) -> serde_json::Value {
    fn render<T: JsonSchema>() -> serde_json::Value {
        serde_json::to_value(schema_for!(T)).expect("a schema is always JSON")
    }
    match document {
        Document::RunSpec => render::<RunSpec>(),
        Document::Verdict => render::<Verdict>(),
        Document::Policy => render::<Policy>(),
        Document::QueueEntry => render::<QueueEntry>(),
        Document::JournalEntry => {
            let mut schema = render::<JournalEntry>();
            state::open_schema(&mut schema);
            schema
        }
        Document::Status => render::<Status>(),
    }
}

/// Checks `instance` against `schema`, returning one `path: message` line per error.
pub fn schema_errors(schema: &serde_json::Value, instance: &serde_json::Value) -> Vec<String> {
    let validator = jsonschema::validator_for(schema).expect("a generated schema compiles");
    validator
        .iter_errors(instance)
        .map(|e| format!("{}: {e}", e.instance_path()))
        .collect()
}

/// The most schema errors a refusal lists.
const MAX_SCHEMA_ERRORS: usize = 10;

/// Joins the first [`MAX_SCHEMA_ERRORS`] errors, then `(+N more)`.
fn cap_errors(errors: &[String]) -> String {
    let mut text = errors
        .iter()
        .take(MAX_SCHEMA_ERRORS)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if errors.len() > MAX_SCHEMA_ERRORS {
        text.push_str(&format!(" (+{} more)", errors.len() - MAX_SCHEMA_ERRORS));
    }
    text
}

/// Reads spec text, then `check()`s and `resolve()`s it against the policy; returns the policy too,
/// because a run needs its masks and queue budget.
///
/// The text is deserialized first, so serde rejects a repeated key; only when that fails is the
/// schema pass run, to name the instance paths of what is wrong.
pub fn validate_text(
    text: &str,
    policy_path: &Path,
) -> Result<(Policy, policy::ResolvedRun), Refusal> {
    let spec: RunSpec = match serde_json::from_str(text) {
        Ok(spec) => spec,
        Err(read_error) => {
            let Ok(instance) = serde_json::from_str::<serde_json::Value>(text) else {
                return Err(Refusal::unkeyed(format!(
                    "spec is not valid JSON: {read_error}"
                )));
            };
            let errors = schema_errors(&schema_of(Document::RunSpec), &instance);
            return Err(Refusal::unkeyed(if errors.is_empty() {
                format!("spec cannot be read: {read_error}")
            } else {
                format!("spec does not match the schema: {}", cap_errors(&errors))
            }));
        }
    };
    let instance: serde_json::Value = serde_json::from_str(text).expect("it just parsed as a spec");
    let errors = schema_errors(&schema_of(Document::RunSpec), &instance);
    if !errors.is_empty() {
        return Err(Refusal::unkeyed(format!(
            "spec does not match the schema: {}",
            cap_errors(&errors)
        )));
    }
    spec.check()?;
    let policy = Policy::load(policy_path)?;
    // Refused here, with the malformed policy, so `run`, `validate` and every MCP call refuse an
    // unknown variable alike.
    policy::ContainerService::effective(&policy)?;
    let resolved = resolve(&spec, &policy)?;
    Ok((policy, resolved))
}

/// The output of `validate` and `sandbox_validate`: `{ok: true, resolved}` or `{ok: false, refusal}`,
/// and whether it is the first.
pub fn validate_output(result: Result<policy::ResolvedRun, Refusal>) -> (serde_json::Value, bool) {
    match result {
        Ok(resolved) => (
            serde_json::json!({ "ok": true, "resolved": resolved }),
            true,
        ),
        Err(refusal) => (
            serde_json::json!({ "ok": false, "refusal": refusal }),
            false,
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Serialize;
    use serde::de::DeserializeOwned;

    use super::*;
    use crate::context::RunContext;
    use crate::spec::{BackendId, Limits, NetworkProfile};
    use crate::state::Entry;
    use crate::verdict::*;

    /// Serializes, validates against the generated schema, deserializes, and compares.
    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(
        doc: Document,
        value: &T,
    ) -> serde_json::Value {
        let json = serde_json::to_value(value).unwrap();
        let errors = schema_errors(&schema_of(doc), &json);
        assert!(errors.is_empty(), "{errors:?}");
        let back: T = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(&back, value);
        json
    }

    fn assert_rejects_unknown_field<T: DeserializeOwned>(
        doc: Document,
        mut json: serde_json::Value,
    ) {
        json["bogus"] = serde_json::json!(1);
        assert!(
            !schema_errors(&schema_of(doc), &json).is_empty(),
            "schema accepted it"
        );
        assert!(
            serde_json::from_value::<T>(json).is_err(),
            "serde accepted it"
        );
    }

    #[test]
    fn run_spec_round_trips() {
        let spec = RunSpec {
            secure: false,
            argv: vec!["python".into(), "-c".into(), "1".into()],
            project: Some("/abs/project".into()),
            files: BTreeMap::from([("a.py".into(), "x".into())]),
            cwd: Some("sub".into()),
            env: BTreeMap::from([("K".into(), "V".into())]),
            backend: Some(BackendId::AppleContainer),
            network: Some(NetworkProfile::NetClient),
            image: Some("alpine".into()),
            limits: Limits {
                memory_mib: Some(256),
                timeout_ms: Some(1000),
                output_bytes: Some(1024),
                pids: Some(8),
                cpus: Some(1),
                disk_mib: Some(512),
                disk: Some(crate::spec::DiskMode::Hard),
            },
        };
        let json = round_trip(Document::RunSpec, &spec);
        assert_eq!(json["limits"]["memoryMiB"], 256);
        assert_rejects_unknown_field::<RunSpec>(Document::RunSpec, json);
    }

    #[test]
    fn run_spec_schema_rejects_empty_argv() {
        let json = serde_json::json!({"argv": [], "files": {"a": "b"}});
        assert!(!schema_errors(&schema_of(Document::RunSpec), &json).is_empty());
    }

    #[test]
    fn policy_round_trips() {
        let json = round_trip(Document::Policy, &Policy::default());
        assert_eq!(json["memoryMiB"]["max"], 2048);
        assert_rejects_unknown_field::<Policy>(Document::Policy, json);
    }

    #[test]
    fn verdict_round_trips() {
        let v = Verdict::finished(
            &Observations {
                exit_code: Some(2),
                ..Default::default()
            },
            BackendId::MacosNative,
            Enforced {
                memory: Strength::Soft,
                network: NetworkEnforcement::Blocked,
                filesystem: FilesystemEnforcement::Clone,
                pids: Strength::None,
                disk: Strength::None,
                tree: TreeEnforcement::BestEffort,
            },
            RunOutcome {
                peak_mib: Some(12),
                disk_peak_mib: None,
                duration_ms: 5,
                queued_ms: 1,
                stdout: "o".into(),
                stderr: "e".into(),
                truncated: true,
                changed_files: vec![ChangedFile {
                    path: "a".into(),
                    content: None,
                    truncated: false,
                }],
            },
        );
        let json = round_trip(Document::Verdict, &v);
        assert_eq!(json["verdict"], "exit_nonzero");
        assert_eq!(json["enforced"]["tree"], "best-effort");
        assert_eq!(json["peakMiB"], 12);
        assert_rejects_unknown_field::<Verdict>(Document::Verdict, json);
    }

    #[test]
    fn refused_verdict_round_trips() {
        let v = Verdict::refused(Refusal::keyed("memoryMiB.max", "too much"), None, None);
        let json = round_trip(Document::Verdict, &v);
        assert_eq!(json["verdict"], "refused");
        assert_eq!(json["refusal"]["key"], "memoryMiB.max");
    }

    /// Every committed example of the run state is what the types write, the schema admits and the
    /// scheme stores; together they show every kind of verdict and every case with no project name.
    #[test]
    fn the_run_state_fixtures_hold() {
        fn check<T>(doc: Document, text: &str) -> state::Envelope<T>
        where
            T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
        {
            let value: state::Envelope<T> = serde_json::from_str(text).unwrap();
            let json = round_trip(doc, &value);
            let committed: serde_json::Value = serde_json::from_str(text).unwrap();
            assert_eq!(json, committed);
            value.to_line().unwrap();
            value
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/run-state");
        let mut seen = std::collections::BTreeSet::new();
        for file in std::fs::read_dir(dir).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if name == "status.json" {
                continue; // A view over entries, checked beside `status::read`.
            }
            let text = std::fs::read_to_string(&path).unwrap();
            if name.starts_with("queue-") {
                let e = check::<state::QueueData>(Document::QueueEntry, &text);
                seen.insert(format!("held {}", e.data.held_since.is_some()));
            } else {
                let e = check::<state::JournalData>(Document::JournalEntry, &text);
                let v = &e.data.verdict;
                assert_eq!(v.enforced.is_some(), v.backend.is_some(), "{name}");
                assert_eq!(e.data.backend, v.backend, "{name}");
                seen.insert(format!("{:?}", v.verdict));
                seen.extend(e.data.unnamed.map(|u| u.as_str().to_owned()));
                seen.extend(e.data.omitted.map(|_| "omitted".to_owned()));
            }
        }
        for want in [
            "held true",
            "held false",
            "Ok",
            "ExitNonzero",
            "Oom",
            "Timeout",
            "DiskLimit",
            "PidLimit",
            "Interrupted",
            "Refused",
            "inline-files",
            "unnamed-project",
            "unreadable-spec",
            "omitted",
        ] {
            assert!(seen.contains(want), "no fixture shows {want}");
        }
    }

    /// Class: an entry a later version wrote. A field added to any object at any depth passes the schema,
    /// and it and a new enum value are read and kept.
    #[test]
    fn an_entry_of_a_later_version_is_still_read() {
        fn add_everywhere(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(map) => {
                    map.values_mut().for_each(add_everywhere);
                    map.insert("later".into(), serde_json::json!(1));
                }
                serde_json::Value::Array(items) => items.iter_mut().for_each(add_everywhere),
                _ => {}
            }
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/run-state");
        for (doc, name) in [
            (Document::QueueEntry, "queue-holder.json"),
            (Document::JournalEntry, "journal-ok.json"),
            (
                Document::JournalEntry,
                "journal-refused-before-a-backend.json",
            ),
        ] {
            let text = std::fs::read_to_string(dir.join(name)).unwrap();
            let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
            add_everywhere(&mut json["data"]);
            let errors = schema_errors(&schema_of(doc), &json);
            assert!(errors.is_empty(), "{name}: {errors:?}");
            json["data"]["backend"] = serde_json::json!("a-later-backend");
            let stored: state::StoredEntry = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(&stored).unwrap(), json);
        }
    }

    #[test]
    fn a_new_entry_round_trips() {
        let run = RunContext::mint(Entry::Mcp, None);
        let verdict = Verdict::refused(Refusal::unkeyed("no"), None, None);
        round_trip(
            Document::JournalEntry,
            &JournalEntry::ended(&run, None, verdict),
        );
    }
}
