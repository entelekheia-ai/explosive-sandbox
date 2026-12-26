// SPDX-License-Identifier: Apache-2.0
//! explosive-sandbox: run a command in a disposable, memory-capped sandbox and get a typed verdict.

mod backend;
mod certificate;
#[cfg(test)]
mod command_on_disk_tests;
mod compose;
mod mcp;
mod packages;
mod repo;
mod run;
mod setup;
mod signed;
mod stage;
#[cfg(all(test, feature = "integration"))]
mod testkit;
mod verify;

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
// At the root, so every module here names a core module as `crate::<module>`.
use explosive_sandbox_core::{
    capture, context, data, dirs, document, drive, journal, policy, program, project_name, queue,
    spec, state, status, verdict,
};

use crate::context::RunContext;
use crate::document::{schema_of, validate_output, validate_text};
use crate::policy::Refusal;
use crate::spec::{BackendId, RunSpec};
use crate::state::{Entry, QueueEntry};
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
        /// When the run has ended, compare what it started from with its own commit and with npm's signatures, print the answer as a second
        /// line, as `verify` does, and keep it. Neither the verdict nor the exit code changes.
        #[arg(long)]
        verify: bool,
        /// With `--verify`, ask no registry.
        #[arg(long, requires = "verify")]
        offline: bool,
    },
    /// Print the queue and the last ended runs as JSON; the exit code is 2 when they cannot be read.
    Status {
        /// How many ended runs to show, 100 at most.
        #[arg(long, default_value_t = status::DEFAULT_RECENT)]
        recent: usize,
    },
    /// Compare the files a recorded run started from with a git commit, running no git, and print a report as JSON. The
    /// exit code is 0 when it is verified, 1 when something differs, 2 when there is no answer, and 3 when nothing differs
    /// but something is not known to be the commit's or a published package's. Asks npm's public registry for the
    /// signatures and the archives that npm's cache does not have; the archives are read and thrown away.
    Verify {
        /// The run: its local name, as `status` shows it, or its identifier.
        #[arg(long)]
        run: String,
        /// The project's folder in a checkout that has the commit, and the one the run started from.
        #[arg(long)]
        repo: PathBuf,
        /// The commit: `HEAD`, a branch, a tag, or an object name of at least seven digits. Without it, the one the run started
        /// from.
        #[arg(long)]
        commit: Option<String>,
        /// Ask no registry: the names of the packages stay on this machine, and those whose signature and archive are not
        /// both in npm's cache are not verified.
        #[arg(long)]
        offline: bool,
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

/// The names `schema` takes.
#[derive(Clone, Copy, ValueEnum)]
enum Document {
    RunSpec,
    Verdict,
    Policy,
    QueueEntry,
    JournalEntry,
    Status,
    Declaration,
}

impl From<Document> for document::Document {
    fn from(name: Document) -> Self {
        match name {
            Document::RunSpec => Self::RunSpec,
            Document::Verdict => Self::Verdict,
            Document::Policy => Self::Policy,
            Document::QueueEntry => Self::QueueEntry,
            Document::JournalEntry => Self::JournalEntry,
            Document::Status => Self::Status,
            Document::Declaration => Self::Declaration,
        }
    }
}

/// The largest spec the CLI reads; a bigger one is refused, never truncated.
const MAX_SPEC_BYTES: u64 = 16 << 20;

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
    execute(Cli::parse())
}

/// Does what the command line `cli` asks. Called once, before the process has another thread that reads the
/// environment.
fn execute(cli: Cli) -> ExitCode {
    if let Some(dir) = cli.data {
        // SAFETY: the first statement after parsing, before any thread is spawned, so nothing reads the
        // environment concurrently. Every reader of the data directory goes through `data::data_dir`,
        // which applies the same checks to this value as to one set by the caller.
        unsafe { std::env::set_var("EXPLOSIVE_SANDBOX_DATA", dir) };
    }
    match cli.command {
        Command::Schema { document } => {
            let text = serde_json::to_string_pretty(&schema_of(document.into()))
                .expect("schema serializes");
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
            verify,
            offline,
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
            let context = RunContext::mint(Entry::Cli, parsed.as_ref(), secure);
            let asked_policy = policy.clone();
            let ended = match text.and_then(|text| {
                let policy_path = match policy {
                    Some(p) => p,
                    None => default_policy_path()?,
                };
                Ok(run::run_text(&text, &policy_path, &context))
            }) {
                Ok(ended) => ended,
                Err(refusal) => Verdict::refused(refusal, None, None).into(),
            };
            let verdict = ended.verdict;
            // Before printing, so a reader that has closed the pipe still leaves a line.
            journal::record_ended(&context, parsed.as_ref(), &verdict, ended.provenance);
            let text = serde_json::to_string(&verdict).expect("a verdict serializes");
            let printed = print_line(&text);
            if verify {
                // The run has ended, and let go of its slot. Its verdict and exit code stay as they are.
                let project = parsed.as_ref().and_then(|spec| spec.project.as_deref());
                // One with no project has no commit either, which the answer says.
                let project = project.unwrap_or(std::path::Path::new("/"));
                let (answer, _) =
                    verified(&context.local_name, project, None, offline, asked_policy);
                print_line(&answer.to_string());
            }
            if printed {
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
        Command::Verify {
            run,
            repo,
            commit,
            offline,
        } => {
            let (out, code) = verified(&run, &repo, commit.as_deref(), offline, None);
            if print_line(&out.to_string()) {
                ExitCode::from(code)
            } else {
                ExitCode::FAILURE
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
            let context = RunContext::mint(Entry::Cli, None, false);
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

/// Compares the run `name` and gives the answer to print, and its exit code. The policy at `policy` can keep it offline.
fn verified(
    name: &str,
    repo: &std::path::Path,
    commit: Option<&str>,
    offline: bool,
    policy: Option<PathBuf>,
) -> (serde_json::Value, u8) {
    let policy = policy.map_or_else(default_policy_path, Ok);
    let kept_offline = |path: PathBuf| verify::kept_offline(&path, verify::Asker::User);
    let offline = match offline {
        true => Some(verify::Offline::Requested),
        false => policy.map_or(Some(verify::Offline::Policy), kept_offline),
    };
    match verify::of_user(name, repo, commit, offline, &|| false).0 {
        Ok(report) => (
            serde_json::to_value(&report).expect("a report is always JSON"),
            match report.result {
                verify::Outcome::Verified => 0,
                verify::Outcome::Differs => 1,
                verify::Outcome::Unconfirmed => 3,
            },
        ),
        Err(refusal) => (status::refused(&refusal), 2),
    }
}
