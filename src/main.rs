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

use explosive_sandbox_core::certificate::Request;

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
    /// Run a spec in the sandbox and print the verdict; the exit code is 0 whatever the verdict says, except with
    /// `--certificate`.
    #[command(group(clap::ArgGroup::new("asks").args(["verify", "certificate"]).multiple(true)))]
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
        /// When the run has ended, compare what it started from with its own commit, and its packages with npm's signatures,
        /// what crates.io says and the hashes of the commit's lockfile, print the answer as a second line, as `verify` does, and keep it.
        /// Neither the verdict nor the exit code changes.
        #[arg(long)]
        verify: bool,
        /// Ask for a declaration of the run in the tested repository, with this as what was tested; it is public, as is
        /// `--reading`. The run is compared as with `--verify`, and a last line names the file or says why there is none.
        /// The exit code is then 0 with a declaration and 4 without.
        #[arg(long, value_name = "ABOUT", requires = "reading")]
        certificate: Option<String>,
        /// With `--certificate`, what you conclude from the run, written before its result is known. It is public: leave
        /// out how the test was made and any flaw that is not mended.
        #[arg(long, requires = "certificate")]
        reading: Option<String>,
        /// With `--verify` or `--certificate`, ask no registry.
        #[arg(long, requires = "asks")]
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
    /// but something is not known to be the commit's, or of a package that something vouches for. Asks npm's public registry and
    /// crates.io about the packages known to come from there, for signatures, hashes and the archives that this machine does not have;
    /// the archives are read and thrown away.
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
        /// Ask no registry: the names of the packages stay on this machine. A package is then vouched for by a signature
        /// in npm's cache, or by the hash in the commit's lockfile when the cache of its package manager has the archive.
        #[arg(long)]
        offline: bool,
    },
    /// Write or check the declaration of a passed run.
    Certificate {
        #[command(subcommand)]
        action: CertificateAction,
    },
    /// Serve the `sandbox_run`, `sandbox_validate`, `sandbox_status`, `sandbox_verify`, `sandbox_certificate_save` and
    /// `sandbox_certificate_check` tools over MCP on standard input and output.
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

#[derive(Subcommand)]
enum CertificateAction {
    /// Write the declaration of a run already made in the repository of its project, and keep the full record. The exit
    /// code is 0 with a declaration and 4 without.
    Save {
        /// The run: its local name, as `status` shows it, or its identifier.
        #[arg(long)]
        run: String,
        /// The project's folder, the one the run started from.
        #[arg(long)]
        repo: PathBuf,
        /// What was tested. It is public, as is `--reading`.
        #[arg(long)]
        about: String,
        /// What you conclude from the run. It is public: leave out how the test was made and any flaw that is not mended.
        #[arg(long)]
        reading: String,
        /// The spec of that run, which the record then keeps with its test files; `-` for standard input.
        #[arg(long)]
        spec: Option<String>,
        /// Ask no registry.
        #[arg(long)]
        offline: bool,
        /// Policy file; default `$EXPLOSIVE_SANDBOX_DATA/policy.json`, else the Application Support one.
        #[arg(long)]
        policy: Option<PathBuf>,
    },
    /// Check a declaration against the repository and the record on this machine. The exit code is 0 when they agree, 1
    /// when the record says something else, 2 when the file is no declaration, and 3 when a part could not be checked.
    Check {
        /// The declaration's file.
        file: PathBuf,
        /// A checkout that has the declaration's commit.
        #[arg(long)]
        repo: PathBuf,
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
            certificate,
            reading,
            offline,
        } => {
            let request = certificate
                .zip(reading)
                .map(|(about, reading)| Request { about, reading });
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
            // What would leave the run without its declaration refuses it before it starts.
            let barred = match (&request, &parsed, &text) {
                (Some(request), Some(spec), Ok(text)) => {
                    let policy = policy.clone().map_or_else(default_policy_path, Ok);
                    certificate::before_run(text, spec, request, context.secure, policy).err()
                }
                _ => None,
            };
            let ended = match barred.clone().map_or(text, Err).and_then(|text| {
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
            let mut printed = print_line(&text);
            // The run has ended, and let go of its slot.
            let project = parsed.as_ref().and_then(|spec| spec.project.as_deref());
            // One with no project has no commit either, which the answer says.
            let project = project.unwrap_or(std::path::Path::new("/"));
            let for_certificate =
                request.is_some() && barred.is_none() && certificate::may_have(&context.local_name);
            let compared = (verify || for_certificate).then(|| {
                let policy = asked_policy.clone();
                let compared = compared(&context.local_name, project, None, offline, policy);
                let shown = print_line(&said(&compared.0).0.to_string());
                // Without a certificate the exit code is the verdict line's alone.
                printed &= shown || request.is_none();
                compared
            });
            let mut code = ExitCode::SUCCESS;
            if let Some(request) = &request {
                let declared = match (barred, &parsed) {
                    (Some(refusal), _) => Err(refusal),
                    (None, None) => Err(Refusal::unkeyed(
                        "there is no declaration: the spec could not be read",
                    )),
                    (None, Some(spec)) => certificate::save(
                        &context.local_name,
                        project,
                        request,
                        Some(spec),
                        context.secure,
                        asked_policy.map_or_else(default_policy_path, Ok),
                        &|| certificate::kept_of(compared.as_ref()),
                        &|| false,
                    ),
                };
                if declared.is_err() {
                    code = ExitCode::from(4);
                }
                let line = serde_json::json!({"certificate": certificate::answer_of(&declared)});
                printed &= print_line(&line.to_string());
            }
            if printed { code } else { ExitCode::FAILURE }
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
            let compared = compared(&run, &repo, commit.as_deref(), offline, None);
            let (out, code) = said(&compared.0);
            if print_line(&out.to_string()) {
                ExitCode::from(code)
            } else {
                ExitCode::FAILURE
            }
        }
        Command::Certificate { action } => certificate_command(action),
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

/// Does what `certificate` asks, and prints its one line.
fn certificate_command(action: CertificateAction) -> ExitCode {
    let (out, code) = match action {
        CertificateAction::Save {
            run,
            repo,
            about,
            reading,
            spec,
            offline,
            policy,
        } => {
            let request = Request { about, reading };
            let spec = spec.map(|source| {
                // What does not fit is not repeated: it can have the value of a variable.
                read_spec(&source).and_then(|text| {
                    serde_json::from_str::<RunSpec>(&text)
                        .map_err(|_| Refusal::unkeyed("the spec is not a run spec"))
                })
            });
            let declared = spec.transpose().and_then(|spec| {
                certificate::save(
                    &run,
                    &repo,
                    &request,
                    spec.as_ref(),
                    journal::secure_from_env(),
                    policy.clone().map_or_else(default_policy_path, Ok),
                    &|| {
                        let asked = compared(&run, &repo, None, offline, policy.clone());
                        certificate::kept_of(Some(&asked))
                    },
                    &|| false,
                )
            });
            let code = if declared.is_ok() { 0 } else { 4 };
            let line = serde_json::json!({"certificate": certificate::answer_of(&declared)});
            (line, code)
        }
        CertificateAction::Check { file, repo } => match data::data_dir() {
            Ok(data) => {
                let checked = certificate::check(&data, &file, &repo);
                (checked.to_json(), checked.exit_code())
            }
            Err(refusal) => (status::refused(&refusal), 2),
        },
    };
    if print_line(&out.to_string()) {
        ExitCode::from(code)
    } else {
        ExitCode::FAILURE
    }
}

/// Compares the run `name`. The policy at `policy` can keep it offline.
fn compared(
    name: &str,
    repo: &std::path::Path,
    commit: Option<&str>,
    offline: bool,
    policy: Option<PathBuf>,
) -> certificate::Compared {
    let policy = policy.map_or_else(default_policy_path, Ok);
    let kept_offline = |path: PathBuf| verify::kept_offline(&path, verify::Asker::User);
    let offline = match offline {
        true => Some(verify::Offline::Requested),
        false => policy.map_or(Some(verify::Offline::Policy), kept_offline),
    };
    verify::of_user(name, repo, commit, offline, &|| false)
}

/// The answer to print of a comparison, and the exit code of `verify` for it.
fn said(answer: &Result<verify::Report, Refusal>) -> (serde_json::Value, u8) {
    match answer {
        Ok(report) => (
            serde_json::to_value(report).expect("a report is always JSON"),
            match report.result {
                verify::Outcome::Verified => 0,
                verify::Outcome::Differs => 1,
                verify::Outcome::Unconfirmed => 3,
            },
        ),
        Err(refusal) => (status::refused(refusal), 2),
    }
}
