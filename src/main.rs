// SPDX-License-Identifier: Apache-2.0
//! explosive-sandbox: run a command in a disposable, memory-capped sandbox and get a typed verdict.

mod backend;
mod context;
mod data;
mod journal;
mod mcp;
mod policy;
mod project_name;
mod queue;
mod run;
mod setup;
mod spec;
mod stage;
mod state;
mod status;
#[cfg(all(test, feature = "integration"))]
mod testkit;
mod verdict;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use schemars::{JsonSchema, schema_for};

use crate::context::RunContext;
use crate::policy::{Policy, Refusal, resolve};
use crate::spec::{BackendId, RunSpec};
use crate::state::{Entry, JournalEntry, QueueEntry};
use crate::status::Status;
use crate::verdict::Verdict;

/// The command line.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// The data directory, in place of `EXPLOSIVE_SANDBOX_DATA`.
    #[arg(long, global = true, value_name = "DIR")]
    data: Option<std::ffi::OsString>,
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
    /// Prepare this machine: data directory, default policy, signed launchers, container image check.
    Setup {
        /// Directory of the unsigned launchers (`scripts/build-launchers.sh` output) to sign.
        #[arg(long)]
        launchers: Option<PathBuf>,
        /// Pull the policy's default image, and the init image `container` boots its VMs from when it
        /// is not present.
        #[arg(long)]
        pull: bool,
        /// A data directory used before: copy its `policy.json` when this one has none.
        #[arg(long, value_name = "DIR")]
        adopt_policy_from: Option<PathBuf>,
    },
    /// Run a spec in the sandbox and print the verdict; the exit code is 0 whatever the verdict says.
    Run {
        /// Path to the spec JSON, or `-` for standard input.
        #[arg(long)]
        spec: String,
        /// Policy file; default `$EXPLOSIVE_SANDBOX_DATA/policy.json`, else the Application Support one.
        #[arg(long)]
        policy: Option<PathBuf>,
        /// Keep no text of the run in the journal, only sizes; the printed verdict is complete.
        #[arg(long)]
        secure: bool,
    },
    /// Print the queue and the last ended runs as JSON; the exit code is 2 when they cannot be read.
    Status {
        /// How many ended runs to show, 100 at most.
        #[arg(long, default_value_t = status::DEFAULT_RECENT)]
        recent: usize,
    },
    /// Serve the `sandbox_run`, `sandbox_validate` and `sandbox_status` tools over MCP on standard input
    /// and output.
    Mcp {
        /// Keep no text of any run in the journal, only sizes; the verdicts sent are complete.
        #[arg(long)]
        secure: bool,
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
    QueueEntry,
    JournalEntry,
    Status,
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

fn default_policy_path() -> Result<PathBuf, Refusal> {
    data::policy_path_from_env()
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

/// Reads spec text, then `check()`s and `resolve()`s it against the policy; returns the policy too,
/// because a run needs its masks and queue budget.
///
/// The text is deserialized first, so serde rejects a repeated key; only when that fails is the
/// schema pass run, to name the instance paths of what is wrong.
fn validate_text(text: &str, policy_path: &Path) -> Result<(Policy, policy::ResolvedRun), Refusal> {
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
fn validate_output(result: Result<policy::ResolvedRun, Refusal>) -> (serde_json::Value, bool) {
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

/// Prints one line to standard output; `false` when it could not be written (a closed pipe).
fn print_line(line: &str) -> bool {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush()).is_ok()
}

/// How long the MCP server waits for its in-flight blocking work once the transport has ended. The
/// transport already spends up to 5 s answering what is in flight after the client closes the input,
/// so this adds a little to that rather than a second 5 s.
const MCP_SHUTDOWN: std::time::Duration = std::time::Duration::from_millis(500);

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(dir) = cli.data {
        // SAFETY: the first statement after parsing, before any thread is spawned, so nothing reads the
        // environment concurrently. Every reader of the data directory goes through `data::data_dir`,
        // which applies the same checks to this value as to one set by the caller.
        unsafe { std::env::set_var("EXPLOSIVE_SANDBOX_DATA", dir) };
    }
    match cli.command {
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
                validate_text(&t, &policy_path).map(|(_, resolved)| resolved)
            });
            let (out, ok) = validate_output(result);
            let code = if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
            if print_line(&out.to_string()) {
                code
            } else {
                ExitCode::FAILURE
            }
        }
        Command::Setup {
            launchers,
            pull,
            adopt_policy_from,
        } => {
            let steps = data::data_dir()
                .map(|d| setup::setup(&d, launchers.as_deref(), pull, adopt_policy_from.as_deref()))
                .unwrap_or_else(|r| vec![setup::Step::failed(r.reason)]);
            let mut all_ok = true;
            for step in &steps {
                all_ok &= step.ok;
                if !print_line(&step.line) {
                    return ExitCode::FAILURE;
                }
            }
            if all_ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Command::Run {
            spec,
            policy,
            secure,
        } => {
            let text = read_spec(&spec);
            let parsed: Option<RunSpec> = text
                .as_ref()
                .ok()
                .and_then(|t| serde_json::from_str(t).ok());
            let secure = secure
                || journal::secure_from_env()
                || parsed.is_none()
                    && text
                        .as_ref()
                        .is_ok_and(|t| journal::unreadable_asks_for_secure(t));
            let context = RunContext::mint(Entry::Cli, parsed.as_ref());
            let verdict = match text.and_then(|text| {
                let policy_path = match policy {
                    Some(p) => p,
                    None => default_policy_path()?,
                };
                Ok(run::run_text(&text, &policy_path, &context))
            }) {
                Ok(verdict) => verdict,
                Err(refusal) => Verdict::refused(refusal, None, None),
            };
            // Before printing, so a reader that has closed the pipe still leaves a line.
            journal::record_ended(&context, parsed.as_ref(), &verdict, secure);
            let text = serde_json::to_string(&verdict).expect("a verdict serializes");
            if print_line(&text) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Command::Status { recent } => {
            let (out, ok) = status::output(Some(recent));
            match (print_line(&out.to_string()), ok) {
                (true, true) => ExitCode::SUCCESS,
                (true, false) => ExitCode::from(2),
                (false, _) => ExitCode::FAILURE,
            }
        }
        Command::Mcp { secure } => {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("a tokio runtime starts");
            let result = runtime.block_on(mcp::serve(secure || journal::secure_from_env()));
            // A run blocked in a queue or a sandbox is not told to stop; dropping the runtime would
            // wait for it, so a client that left would keep the server alive for as long as it takes.
            runtime.shutdown_timeout(MCP_SHUTDOWN);
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("mcp: {e}");
                    ExitCode::FAILURE
                }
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
            let context = RunContext::mint(Entry::Cli, None);
            let entry = QueueEntry::waiting(&context, BackendId::AppleContainer, ceiling_mib);
            match queue.acquire(&entry, None) {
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
    use crate::spec::{Limits, NetworkProfile};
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
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-state");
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
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-state");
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
