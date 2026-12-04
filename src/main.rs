// SPDX-License-Identifier: Apache-2.0
//! explosive-sandbox: run a command in a disposable, memory-capped sandbox and get a typed verdict.

// The contract modules are consumed by tracks 3-6 (queue, backends, run); until they land, part of
// their API has no caller in this binary.
#![allow(dead_code)]

mod policy;
mod spec;
mod verdict;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use schemars::{JsonSchema, schema_for};

use crate::policy::{Policy, Refusal, resolve};
use crate::spec::RunSpec;
use crate::verdict::Verdict;

/// The command line.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the JSON Schema of one of the documents.
    Schema {
        /// Which document.
        document: Document,
    },
    /// Check a run spec against the policy without running it.
    Validate {
        /// Path to the spec JSON, or `-` for standard input.
        #[arg(long)]
        spec: String,
        /// Policy file; default `$EXPLOSIVE_SANDBOX_DATA/policy.json`, else the Application Support one.
        #[arg(long)]
        policy: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Document {
    RunSpec,
    Verdict,
    Policy,
}

/// The JSON Schema of a document, as a JSON value.
fn schema_of(document: Document) -> serde_json::Value {
    fn render<T: JsonSchema>() -> serde_json::Value {
        serde_json::to_value(schema_for!(T)).expect("a schema is always JSON")
    }
    match document {
        Document::RunSpec => render::<RunSpec>(),
        Document::Verdict => render::<Verdict>(),
        Document::Policy => render::<Policy>(),
    }
}

/// Checks `instance` against `schema`, returning one `path: message` line per error.
fn schema_errors(schema: &serde_json::Value, instance: &serde_json::Value) -> Vec<String> {
    let validator = jsonschema::validator_for(schema).expect("a generated schema compiles");
    validator
        .iter_errors(instance)
        .map(|e| format!("{}: {e}", e.instance_path()))
        .collect()
}

/// Where the policy lives when `--policy` is not given.
fn default_policy_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("EXPLOSIVE_SANDBOX_DATA") {
        return Path::new(&dir).join("policy.json");
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    Path::new(&home)
        .join("Library/Application Support/explosive-sandbox")
        .join("policy.json")
}

fn read_spec(source: &str) -> Result<String, Refusal> {
    let mut text = String::new();
    let read = if source == "-" {
        std::io::stdin().read_to_string(&mut text).map(|_| ())
    } else {
        std::fs::read_to_string(source).map(|t| text = t)
    };
    read.map(|()| text)
        .map_err(|e| Refusal::unkeyed(format!("cannot read spec {source}: {e}")))
}

/// Validates spec text against the schema, then `check()`s and `resolve()`s it.
fn validate_text(text: &str, policy_path: &Path) -> Result<policy::ResolvedRun, Refusal> {
    let instance: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| Refusal::unkeyed(format!("spec is not valid JSON: {e}")))?;
    let errors = schema_errors(&schema_of(Document::RunSpec), &instance);
    if !errors.is_empty() {
        return Err(Refusal::unkeyed(format!(
            "spec does not match the schema: {}",
            errors.join("; ")
        )));
    }
    let spec: RunSpec = serde_json::from_value(instance)
        .map_err(|e| Refusal::unkeyed(format!("spec cannot be read: {e}")))?;
    spec.check()?;
    let policy = Policy::load(policy_path)?;
    resolve(&spec, &policy)
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Schema { document } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&schema_of(document)).expect("schema serializes")
            );
            ExitCode::SUCCESS
        }
        Command::Validate { spec, policy } => {
            let policy_path = policy.unwrap_or_else(default_policy_path);
            let result = read_spec(&spec).and_then(|t| validate_text(&t, &policy_path));
            let (out, code) = match result {
                Ok(resolved) => (
                    serde_json::json!({ "ok": true, "resolved": resolved }),
                    ExitCode::SUCCESS,
                ),
                Err(refusal) => (
                    serde_json::json!({ "ok": false, "refusal": refusal }),
                    ExitCode::FAILURE,
                ),
            };
            println!("{out}");
            code
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Serialize;
    use serde::de::DeserializeOwned;

    use super::*;
    use crate::spec::{BackendId, Limits, NetworkProfile};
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
        let v = Verdict {
            verdict: VerdictKind::ExitNonzero,
            exit_code: Some(2),
            signal: None,
            peak_mib: Some(12),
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
            refusal: Some(Refusal::keyed("memoryMiB.max", "too much")),
            backend: Some(BackendId::MacosNative),
            enforced: Some(Enforced {
                memory: Strength::Soft,
                network: NetworkEnforcement::Blocked,
                filesystem: FilesystemEnforcement::Clone,
                pids: Strength::None,
                tree: TreeEnforcement::BestEffort,
            }),
        };
        let json = round_trip(Document::Verdict, &v);
        assert_eq!(json["verdict"], "exit_nonzero");
        assert_eq!(json["enforced"]["tree"], "best-effort");
        assert_eq!(json["peakMiB"], 12);
        assert_rejects_unknown_field::<Verdict>(Document::Verdict, json);
    }
}
