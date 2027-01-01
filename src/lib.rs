// SPDX-License-Identifier: Apache-2.0
//! explosive-sandbox: run a command in a disposable, memory-capped sandbox and get a typed verdict.

mod backend;
mod certificate;
mod compose;
mod consent;
mod machine;
mod mcp;
mod output;
mod packages;
mod process;
mod repo;
mod request;
mod run;
mod setup;
mod signed;
mod stage;
mod stop;
#[cfg(all(test, feature = "integration"))]
mod testkit;
mod verify;

pub use machine::machine;

use std::io::Read;
use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
// At the root, so every module here names a core module as `crate::<module>`.
use explosive_sandbox_core::{
    admission, capture, context, data, dirs, document, drive, journal, policy, program,
    project_name, queue, spec, state, status, verdict,
};

use explosive_sandbox_core::certificate::Request;

use crate::context::RunContext;
use crate::document::{schema_of, validate_output, validate_text};
use crate::policy::Refusal;
use crate::spec::{BackendId, RunSpec};
use crate::state::{Entry, QueueEntry};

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
        /// What the run is for, in one plain sentence, shown beside its command; in place of the spec's own.
        #[arg(long, value_name = "TEXT")]
        description: Option<String>,
        /// Keep no text of the run in the journal, only sizes; the printed verdict is complete.
        #[arg(long)]
        secure: bool,
        /// When the run has ended, compare what it started from with its own commit, and its packages with npm's signatures,
        /// what crates.io and the hosts of Swift packages say, and the hashes and commits of the commit's
        /// lockfile, print the answer as a second line, as `verify` does, and keep it.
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
        /// With `--verify` or `--certificate`, ask no registry and no host.
        #[arg(long, requires = "asks")]
        offline: bool,
        /// End the run when the process that started this one ends.
        #[arg(long)]
        with_parent: bool,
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
        /// For a screen that a person looks at: with the start of the command of the runs that live, and what their callers say of them.
        #[arg(long, hide = true)]
        for_a_person: bool,
    },
    /// Compare the files a recorded run started from with a git commit, running no git, and print a report as JSON. The
    /// exit code is 0 when it is verified, 1 when something differs, 2 when there is no answer, and 3 when nothing differs
    /// but something is not known to be the commit's, or of a package that something vouches for. Asks npm's public registry,
    /// crates.io and the git host of each Swift package about the packages known to come from there, for signatures, hashes, commits
    /// and the archives that this machine does not have; no commit is fetched, and the archives are read and thrown away.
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
        /// Ask no registry and no host: the names of the packages stay on this machine. A package is then vouched for by a signature
        /// in npm's cache, or by the hash in the commit's lockfile when the cache of its package manager has the archive.
        #[arg(long)]
        offline: bool,
    },
    /// Write or check the declaration of a passed run.
    Certificate {
        #[command(subcommand)]
        action: CertificateAction,
    },
    /// Print what the tools are, for a plugin that registers them, and the folders whose files change when the queue or the
    /// journal does.
    #[command(hide = true)]
    Tools,
    /// Answer one call of the tool `name` for a model, whose arguments are the JSON on standard input. It ends when the process that
    /// started it does.
    #[command(hide = true)]
    Tool {
        /// The tool, as `tools` names it.
        name: String,
        /// Keep no text of a run in the journal, only sizes.
        #[arg(long)]
        secure: bool,
        /// The user was asked and said yes to this call asking the network about the packages of this folder, a canonical path, and of no
        /// other. It is the word of what starts this command, and counts only while the policy's
        /// `verifyNetwork` is `ask`.
        #[arg(long, value_name = "DIR")]
        network_approved: Option<PathBuf>,
        /// The user let this one run use this folder, a canonical path, and no other, though the policy does not admit it.
        #[arg(long, value_name = "DIR")]
        folder_approved: Option<PathBuf>,
        /// The user was shown the texts of the certificate and this folder, a canonical path, and let it be written there.
        #[arg(long, value_name = "DIR")]
        certificate_approved: Option<PathBuf>,
        /// The run that is asked about was started by the session that asks.
        #[arg(long)]
        own_run: bool,
    },
    /// Print what of one call of the tool `name`, whose arguments are the JSON on standard input, waits for the user's word, and what they are to be shown.
    #[command(hide = true)]
    Needs {
        /// The tool, as `tools` names it.
        name: String,
        /// The call keeps no text of a run, so there is no certificate to ask about.
        #[arg(long)]
        secure: bool,
    },
    /// Add a folder, a canonical path, to the policy's `projectPaths`, once the user was shown it and said yes.
    #[command(hide = true)]
    AllowFolder { folder: PathBuf },
    /// Serve the `sandbox_run`, `sandbox_validate`, `sandbox_status`, `sandbox_verify`, `sandbox_certificate_save` and
    /// `sandbox_certificate_check` tools over MCP on standard input and output.
    Mcp {
        /// Keep no text of any run in the journal, only sizes; the verdicts sent are complete.
        #[arg(long)]
        secure: bool,
    },
    /// Delete the stages that ended runs left in the trash, giving way to every other process; it ends at once while another one does.
    /// A run starts it once it has answered.
    #[command(hide = true)]
    EmptyTrash,
    /// Empty the containers of the native launchers that a team signed, for a run that is about to start. The program starts it itself, and it
    /// answers for itself to macOS, whoever started the run.
    #[command(hide = true)]
    EmptyContainers {
        team: String,
        #[arg(long, hide = true)]
        for_itself: bool,
    },
    /// Start Apple's container system, once the user was asked and said yes. It is the word of what starts this command, and the policy is not read.
    #[command(hide = true)]
    StartContainer {
        /// Download a Linux kernel too, when there is none.
        #[arg(long)]
        kernel: bool,
    },
    /// Print the entitlements that the build of the app signs one of its launchers with.
    #[command(hide = true)]
    LauncherEntitlements {
        /// `offline`, `net-client` or `net-server`.
        launcher: String,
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
        /// Another folder for the declaration than the repository's root. It gets the same `.explosive-sandbox/journal/` in it.
        #[arg(long, value_name = "DIR")]
        to: Option<PathBuf>,
        /// Ask no registry and no host.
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
/// The spec `text` with this description. A text that is refused as it is stays as it is, one with a name twice too: read into a map it would lose one.
fn with_description(text: String, description: &str) -> String {
    let once = explosive_sandbox_core::certificate::has_each_name_once(&text);
    match serde_json::from_str(&text) {
        Ok(serde_json::Value::Object(mut spec)) if once => {
            spec.insert("description".into(), description.into());
            serde_json::Value::from(spec).to_string()
        }
        _ => text,
    }
}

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
    // Before anything waits: the app can be moved or replaced meanwhile.
    backend::native::launchers::bundled();
    match cli.command {
        Command::Schema { document } => {
            let text = serde_json::to_string_pretty(&schema_of(document.into()))
                .expect("schema serializes");
            if print_line(&text) { 0 } else { 1 }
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
            say_age();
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
            description,
            secure,
            verify,
            certificate,
            reading,
            offline,
            with_parent,
        } => {
            let asked = request::Asked {
                entry: Entry::Cli,
                secure,
                verify,
                certificate: certificate
                    .zip(reading)
                    .map(|(about, reading)| Request { about, reading }),
                offline,
                asker: &|_| verify::Asker::User,
                folder: None,
                consent: certificate::Consent::Own,
                policy,
                with_parent,
            };
            let text = read_spec(&spec).map(|text| match &description {
                Some(description) => with_description(text, description),
                None => text,
            });
            let mut printed = true;
            let answers = request::carry_out(text, &asked, &mut |_, verdict| {
                let text = serde_json::to_string(verdict).expect("a verdict serializes");
                printed = print_line(&text);
            });
            if let Some((report, _)) = &answers.compared {
                let shown = print_line(&reported(report).0.to_string());
                // Without a certificate the exit code is the verdict line's alone.
                printed &= shown || answers.declared.is_none();
            }
            let mut code = 0;
            if let Some(declared) = &answers.declared {
                let line = serde_json::json!({"certificate": certificate::answer_of(declared)});
                printed &= print_line(&line.to_string());
                code = if declared.is_ok() { 0 } else { 4 };
            }
            if printed { code } else { 1 }
        }
        Command::Tool {
            name,
            secure,
            network_approved,
            folder_approved,
            certificate_approved,
            own_run,
        } => {
            let secure = secure || journal::secure_from_env();
            let word = consent::Word {
                folder: folder_approved,
                network: network_approved,
                certificate: certificate_approved,
                is_own_run: own_run,
            };
            let printed = mcp::answer(&name, read_spec("-"), secure, &word, &mut |answer| {
                print_line(&answer.to_string())
            });
            if printed { 0 } else { 1 }
        }
        Command::Needs { name, secure } => {
            let secure = secure || journal::secure_from_env();
            let needs = read_spec("-").map(|text| consent::needs(&name, &text, secure));
            let needs = needs.unwrap_or_else(|refusal| status::refused(&refusal));
            if print_line(&needs.to_string()) { 0 } else { 1 }
        }
        Command::AllowFolder { folder } => match consent::allow_always(&folder) {
            Ok(()) => 0,
            Err(refusal) => {
                eprintln!("{}", refusal.reason);
                2
            }
        },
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
        Command::Status {
            recent,
            for_a_person,
        } => {
            say_age();
            let reader = match for_a_person {
                true => status::Reader::Person,
                false => status::Reader::Any,
            };
            let (out, ok) = status::output(reader, Some(recent), machine);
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
            let compared = compared(&run, &repo, commit.as_deref(), offline, None);
            let (out, code) = reported(&compared.0);
            if print_line(&out.to_string()) {
                code
            } else {
                1
            }
        }
        Command::Certificate { action } => certificate_command(action),
        Command::Tools => {
            let watch = data::data_dir().map(|data| {
                let data = data::canonical(&data);
                let queue = data::queue_dir(&data);
                [queue::waiting_dir(&queue), queue, data::journal_dir(&data)]
            });
            let out = serde_json::json!({
                "tools": mcp::tools(),
                "watch": watch.unwrap_or_default(),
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
        Command::EmptyContainers { team, for_itself } => {
            match backend::native::emptying::run(&team, for_itself) {
                Ok(()) => 0,
                Err(refusal) => {
                    eprintln!("{}", refusal.reason);
                    2
                }
            }
        }
        Command::EmptyTrash => {
            stage::trash::close_inherited();
            let emptied = data::data_dir()
                .and_then(|data| stage::trash::empty_giving_way(&data::canonical(&data)));
            match emptied {
                Ok(()) => 0,
                Err(refusal) => {
                    eprintln!("empty-trash: {}", refusal.reason);
                    2
                }
            }
        }
        Command::StartContainer { kernel } => {
            eprintln!("{}", backend::container::become_start(kernel));
            2
        }
        Command::LauncherEntitlements { launcher } => {
            match backend::native::launchers::entitlements_in_app(&launcher) {
                Some(text) if print_line(&text) => 0,
                _ => 1,
            }
        }
        Command::QueueHold {
            dir,
            budget_mib,
            max_concurrent,
            ceiling_mib,
            hold_ms,
        } => {
            let policy = policy::QueuePolicy {
                memory_budget_mib: budget_mib,
                max_concurrent: Some(max_concurrent),
            };
            let queue = queue::Queue::new(dir, &policy, machine);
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

/// Says on standard error that this version is old, when it is.
fn say_age() {
    if let Some(why) = status::Program::this().old() {
        eprintln!("explosive-sandbox: {why}");
    }
}

/// Does what `certificate` asks, and prints its one line.
fn certificate_command(action: CertificateAction) -> u8 {
    let (out, code) = match action {
        CertificateAction::Save {
            run,
            repo,
            about,
            reading,
            spec,
            to,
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
            let once = data::data_dir()
                .ok()
                .and_then(|data| certificate::allowed_once(&data::canonical(&data), &run));
            let once = Vec::from_iter(once);
            let declared = spec.transpose().and_then(|spec| {
                certificate::save(
                    &run,
                    &repo,
                    &request,
                    spec.as_ref(),
                    journal::secure_from_env(),
                    policy.clone().map_or_else(default_policy_path, Ok),
                    to.as_deref().map(|folder| certificate::Destination {
                        folder,
                        by_policy: false,
                    }),
                    &once,
                    certificate::Consent::Own,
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
        code
    } else {
        1
    }
}

/// Compares the run `name` for the user. The policy at `policy`, theirs when `None`, can keep it offline.
fn compared(
    name: &str,
    repo: &std::path::Path,
    commit: Option<&str>,
    offline: bool,
    policy: Option<PathBuf>,
) -> certificate::Compared {
    let policy = policy.map_or_else(default_policy_path, Ok);
    let offline = request::kept_offline(offline, policy, verify::Asker::User);
    verify::of_user(name, repo, commit, offline, &|| false)
}

/// A comparison's answer to print, and its exit code.
fn reported(report: &Result<verify::Report, Refusal>) -> (serde_json::Value, u8) {
    match report {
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
