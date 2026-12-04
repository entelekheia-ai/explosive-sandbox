// SPDX-License-Identifier: Apache-2.0
//! explosive-sandbox: run a command in a disposable, memory-capped sandbox and get a typed verdict.

// The contract modules are consumed by tracks 3-6 (queue, backends, run); until they land, part of
// their API has no caller in this binary.
#![allow(dead_code)]

mod backend;
mod policy;
mod queue;
mod spec;
mod stage;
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
    /// Hold a queue slot for a while; used only by the two-process queue tests.
    #[command(hide = true)]
    QueueHold {
        /// Queue directory.
        #[arg(long)]
        dir: PathBuf,
        /// Memory budget of the queue, in MiB.
        #[arg(long)]
        budget_mib: u64,
        /// Cap on concurrent slots.
        #[arg(long)]
        max_concurrent: u32,
        /// Ceiling this holder reserves, in MiB.
        #[arg(long)]
        ceiling_mib: u64,
        /// How long to hold the slot, in milliseconds.
        #[arg(long)]
        hold_ms: u64,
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

/// The largest spec the CLI reads; a bigger one is refused, never truncated.
const MAX_SPEC_BYTES: u64 = 16 << 20;

/// The most schema errors a refusal lists.
const MAX_SCHEMA_ERRORS: usize = 10;

/// Where the policy lives when `--policy` is not given, from the two environment values.
///
/// Refuses with key `setup` when a value that is set is empty or not absolute, or when neither
/// `EXPLOSIVE_SANDBOX_DATA` nor `HOME` is set, so the path is never relative to the working
/// directory, where an attacker-planted policy could sit.
fn policy_path_from(
    data: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> Result<PathBuf, Refusal> {
    let absolute = |name: &str, v: &std::ffi::OsStr| -> Result<PathBuf, Refusal> {
        let p = PathBuf::from(v);
        if p.is_absolute() {
            Ok(p)
        } else {
            Err(Refusal::keyed(
                "setup",
                format!("{name} must be an absolute path; pass --policy or fix it"),
            ))
        }
    };
    if let Some(dir) = data {
        return Ok(absolute("EXPLOSIVE_SANDBOX_DATA", &dir)?.join("policy.json"));
    }
    match home {
        Some(h) => Ok(absolute("HOME", &h)?
            .join("Library/Application Support/explosive-sandbox")
            .join("policy.json")),
        None => Err(Refusal::keyed(
            "setup",
            "neither EXPLOSIVE_SANDBOX_DATA nor HOME is set; pass --policy",
        )),
    }
}

fn default_policy_path() -> Result<PathBuf, Refusal> {
    policy_path_from(
        std::env::var_os("EXPLOSIVE_SANDBOX_DATA"),
        std::env::var_os("HOME"),
    )
}

/// Reads the spec text from a file or, for `-`, standard input; refuses past [`MAX_SPEC_BYTES`].
fn read_spec(source: &str) -> Result<String, Refusal> {
    let fail = |e: std::io::Error| Refusal::unkeyed(format!("cannot read spec {source}: {e}"));
    let mut bytes = Vec::new();
    let read = if source == "-" {
        std::io::stdin()
            .take(MAX_SPEC_BYTES + 1)
            .read_to_end(&mut bytes)
    } else {
        std::fs::File::open(source).and_then(|f| f.take(MAX_SPEC_BYTES + 1).read_to_end(&mut bytes))
    };
    read.map_err(fail)?;
    if bytes.len() as u64 > MAX_SPEC_BYTES {
        return Err(Refusal::unkeyed(format!(
            "spec {source} is larger than the 16 MiB limit"
        )));
    }
    String::from_utf8(bytes)
        .map_err(|e| Refusal::unkeyed(format!("spec {source} is not valid UTF-8: {e}")))
}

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

/// Reads spec text, then `check()`s and `resolve()`s it against the policy.
///
/// The text is deserialized first, so serde rejects a repeated key; only when that fails is the
/// schema pass run, to name the instance paths of what is wrong.
fn validate_text(text: &str, policy_path: &Path) -> Result<policy::ResolvedRun, Refusal> {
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
    resolve(&spec, &policy)
}

/// Prints one line to standard output; `false` when it could not be written (a closed pipe).
fn print_line(line: &str) -> bool {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush()).is_ok()
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Schema { document } => {
            let text =
                serde_json::to_string_pretty(&schema_of(document)).expect("schema serializes");
            if print_line(&text) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Command::Validate { spec, policy } => {
            let result = read_spec(&spec).and_then(|t| {
                let policy_path = match policy {
                    Some(p) => p,
                    None => default_policy_path()?,
                };
                validate_text(&t, &policy_path)
            });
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
            if print_line(&out.to_string()) {
                code
            } else {
                ExitCode::FAILURE
            }
        }
        Command::QueueHold {
            dir,
            budget_mib,
            max_concurrent,
            ceiling_mib,
            hold_ms,
        } => {
            let queue = queue::Queue::new(dir, budget_mib, max_concurrent);
            match queue.acquire(ceiling_mib, None) {
                Ok((_slot, queued_ms)) => {
                    if !print_line(&format!("acquired queued_ms={queued_ms}")) {
                        return ExitCode::FAILURE;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(hold_ms));
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("queue-hold: {e}");
                    ExitCode::FAILURE
                }
            }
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
                tree: TreeEnforcement::BestEffort,
            },
            RunOutcome {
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
}
