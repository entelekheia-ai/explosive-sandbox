// SPDX-License-Identifier: Apache-2.0
//! explosive-sandbox: run a command in a disposable, memory-capped sandbox and get a typed verdict.

mod backend;
mod compose;
mod mcp;
mod packages;
mod pnpm;
mod process;
mod repo;
mod run;
mod setup;
mod signed;
mod stage;
mod stop;
#[cfg(all(test, feature = "integration"))]
mod testkit;
mod verify;

use std::io::Read;
use std::path::PathBuf;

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
        /// The entrance recorded for the run; a tool that starts this command for a model says `mcp`.
        #[arg(long, value_enum, default_value_t = Entrance::Cli, hide = true)]
        entry: Entrance,
        /// End the run when the process that started this one ends.
        #[arg(long)]
        with_parent: bool,
        /// With `--entry mcp`, the user was asked and said yes to `--verify` using the network. It is the word of what starts this
        /// command, and counts only while the policy's `verifyNetwork` is `ask`.
        #[arg(long, requires = "verify", hide = true)]
        network_approved: bool,
    },
    /// Stop one run, waiting or at work, and wait until it has ended: its verdict is then `interrupted`, or `refused` when its
    /// command had not started. The exit code is 2 when it was not stopped, and why is printed.
    Stop {
        /// The run's local name, as `status` shows it.
        run: String,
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
    /// Print what the tools are, for a plugin that registers them, and the folders whose files change when the queue or the
    /// journal does.
    #[command(hide = true)]
    Tools,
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

/// The names `--entry` takes.
#[derive(Clone, Copy, ValueEnum)]
enum Entrance {
    Cli,
    Mcp,
}

impl From<Entrance> for Entry {
    fn from(name: Entrance) -> Entry {
        match name {
            Entrance::Cli => Entry::Cli,
            Entrance::Mcp => Entry::Mcp,
        }
    }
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

/// The command line: reads this process's arguments, does what they ask and returns the exit code. A bad argument, `--help` and
/// `--version` end the process here. Call it once, before the process has a second thread.
///
/// The binary is only this call, and so is the app's executable when it is started as `explosive-sandbox`.
pub fn command() -> u8 {
    // SAFETY: only sets how a signal is taken, before any thread is spawned. Rust does the same before its own `main`, which is not
    // there when Swift owns the process: a closed pipe would end a run in the middle of its cleaning.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let cli = Cli::parse();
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
            if print_line(&text) { 0 } else { 1 }
        }
        Command::Validate { spec, policy } => {
            let mut asks = Vec::new();
            let result = read_spec(&spec).and_then(|t| {
                let policy_path = match policy {
                    Some(p) => p,
                    None => default_policy_path()?,
                };
                validate_text(&t, &policy_path).map(|(policy, resolved)| {
                    asks = policy.asks();
                    resolved
                })
            });
            let (mut out, ok) = validate_output(result);
            if ok {
                // For what starts runs for a model and can ask the user: a tool's answer has no use for it.
                out["asks"] = asks.into();
            }
            let code = if ok { 0 } else { 1 };
            if print_line(&out.to_string()) {
                code
            } else {
                1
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
                    return 1;
                }
            }
            if all_ok { 0 } else { 1 }
        }
        Command::Run {
            spec,
            policy,
            secure,
            verify,
            offline,
            entry,
            with_parent,
            network_approved,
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
            let mut context = RunContext::mint(entry.into(), parsed.as_ref(), secure);
            // This process owns this run alone, so a signal to it is a request about this run.
            process::take_requests(with_parent);
            context.owner_start = process::start_of(std::process::id());
            let asked_policy = policy.clone();
            let ended = match text.and_then(|text| {
                let policy_path = match policy {
                    Some(p) => p,
                    None => default_policy_path()?,
                };
                Ok(run::run_text(
                    &text,
                    &policy_path,
                    &context,
                    &process::asked,
                ))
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
                let asker = match entry {
                    Entrance::Cli => verify::Asker::User,
                    // Then it is the user who asks.
                    Entrance::Mcp if network_approved => verify::Asker::User,
                    Entrance::Mcp => verify::Asker::Client,
                };
                let offline = kept_offline(offline, asked_policy, asker);
                let asked = || process::asked().is_some();
                let (report, kept) =
                    verify::of_user(&context.local_name, project, None, offline, &asked);
                let answer = match (entry, kept) {
                    // The short form: the lists of a report can have thousands of paths, and a tool's answer goes into a conversation.
                    (Entrance::Mcp, Some(kept)) => serde_json::to_value(kept).unwrap_or_default(),
                    _ => reported(report).0,
                };
                print_line(&answer.to_string());
            }
            if printed { 0 } else { 1 }
        }
        Command::Stop { run } => {
            let stopped =
                data::data_dir().and_then(|data| stop::stop(&data::canonical(&data), &run));
            let (out, code) = match stopped {
                Ok(()) => (serde_json::json!({ "ok": true, "run": run }), 0),
                Err(refusal) => (status::refused(&refusal), 2),
            };
            if print_line(&out.to_string()) {
                code
            } else {
                1
            }
        }
        Command::Status { recent } => {
            let (out, ok) = status::output(Some(recent));
            match (print_line(&out.to_string()), ok) {
                (true, true) => 0,
                (true, false) => 2,
                (false, _) => 1,
            }
        }
        Command::Verify {
            run,
            repo,
            commit,
            offline,
        } => {
            let (out, code) = verified(&run, &repo, commit.as_deref(), offline);
            if print_line(&out.to_string()) {
                code
            } else {
                1
            }
        }
        Command::Tools => {
            let watch = data::data_dir().map(|data| {
                let data = data::canonical(&data);
                let queue = data::queue_dir(&data);
                [queue::waiting_dir(&queue), queue, data::journal_dir(&data)]
            });
            let out = serde_json::json!({
                "tools": mcp::tools(),
                "watch": watch.unwrap_or_default(),
                // Only a path that is text: the plugin starts what this names.
                "container": program::container().and_then(|p| p.into_os_string().into_string().ok()),
            });
            if print_line(&out.to_string()) { 0 } else { 1 }
        }
        Command::Mcp { secure } => {
            // One thread: it reads the client and waits. What blocks has threads of its own, made when there is something to do.
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a tokio runtime starts");
            let result = runtime.block_on(mcp::serve(secure || journal::secure_from_env()));
            // Dropping the runtime would wait for the runs in progress, so a client that left would keep the server alive for as
            // long as they take. Their processes see that this one is gone, and end them.
            runtime.shutdown_timeout(MCP_SHUTDOWN);
            match result {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("mcp: {e}");
                    1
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
                        return 1;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(hold_ms));
                    0
                }
                Err(e) => {
                    eprintln!("queue-hold: {e}");
                    1
                }
            }
        }
    }
}

/// Compares the run `name` and gives the answer to print, and its exit code. The user's policy can keep it offline.
fn verified(
    name: &str,
    repo: &std::path::Path,
    commit: Option<&str>,
    offline: bool,
) -> (serde_json::Value, u8) {
    let offline = kept_offline(offline, None, verify::Asker::User);
    reported(verify::of_user(name, repo, commit, offline, &|| false).0)
}

/// Why a comparison asks no registry, if it does not: `offline` was asked for, or the policy at `policy`, the user's when `None`, says
/// so to `asker`.
fn kept_offline(
    offline: bool,
    policy: Option<PathBuf>,
    asker: verify::Asker,
) -> Option<verify::Offline> {
    if offline {
        return Some(verify::Offline::Requested);
    }
    let policy = policy.map_or_else(default_policy_path, Ok);
    policy.map_or(Some(verify::Offline::Policy), |path| {
        verify::kept_offline(&path, asker)
    })
}

/// A comparison's answer to print, and its exit code.
fn reported(report: Result<verify::Report, Refusal>) -> (serde_json::Value, u8) {
    match report {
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
