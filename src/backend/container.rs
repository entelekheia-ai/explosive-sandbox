// SPDX-License-Identifier: Apache-2.0
//! The apple-container backend's argument builder: a pure function from a resolved run to the ordered
//! `container` invocations that carry it out. It starts nothing; the runner executes the invocations.
//!
//! The arrangement (Plan-001 Track 4, proved on `container` 1.7.1): one detached root supervisor
//! container holds the run's clone read-write; a root `exec` splits the guest cgroup tree into `sup`
//! (everything already running, and later the reader) and `work` (the workload, bounded by `pids.max`
//! and `memory.max` it cannot rewrite); the workload starts as uid 1000 behind a FIFO gate that fails
//! closed unless the process is in `work`; a root `exec` moves it there and opens the gate; after it
//! ends, a root `exec` in `sup` reads the counters of `work`. Each assumption names the line of
//! `scripts/probe-container.sh` that proves it, as `probe: <id>`.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Component, Path};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use super::openfiles::{ProcError, VmProcess, is_held_by_a_vm, kill_vm};
use super::{Backend, Caller, RunReport, Stop, USED_EVERY, Used};
use crate::capture::{capped_reader, collect};
use crate::context::{RunContext, container_name};
use crate::journal::tell;
use crate::policy::{ContainerService, Refusal, ResolvedRun};
use crate::program::{self, Container};
use crate::spec::{BackendId, DiskMode, NetworkProfile};
use crate::stage::{Stage, image};
use crate::state::{ImageUsed, Provenance};
use crate::verdict::{
    Cut, Enforced, FilesystemEnforcement, NetworkEnforcement, Observations, RunOutcome, Strength,
    TreeEnforcement,
};

/// Index of the invocation that starts the supervisor container.
pub const START: usize = 0;
/// Index of the invocation that builds the cgroups and the gate.
pub const SETUP: usize = 1;
/// Index of the workload's invocation; it blocks at the gate until [`RELEASE`] runs.
pub const WORKLOAD: usize = 2;
/// Index of the invocation that moves the workload into `work` and opens the gate.
pub const RELEASE: usize = 3;
/// Index of the invocation that prints the counters.
pub const COUNTERS: usize = 4;

/// What the labels of our own that a run's container carries start with: `project`, or `unnamed` for a run with
/// no project name, and `memory-mib`.
const LABEL_PREFIX: &str = "local.explosive-sandbox.";

/// The label that says which project `run` is of. A run with no project name has another key, since its
/// case could be the name of a project.
fn project_label(run: &RunContext) -> String {
    match (run.project(), run.unnamed) {
        (Some(project), _) => format!("{LABEL_PREFIX}project={project}"),
        (None, Some(case)) => format!("{LABEL_PREFIX}unnamed={}", case.as_str()),
        // `mint` gives every run one of the two.
        (None, None) => format!("{LABEL_PREFIX}unnamed=unknown"),
    }
}

/// Where the clone is mounted in the guest; the spec's `cwd` is relative to it.
pub const GUEST_ROOT: &str = "/work";
/// The unprivileged uid and gid the workload runs as.
pub const WORKLOAD_USER: &str = "1000:1000";
/// MiB added to `--memory` beyond the ceiling, so the reader in `sup` survives an OOM in `work`.
pub const MEMORY_HEADROOM_MIB: u64 = crate::admission::HEADROOM_MIB;
/// Process cap of the supervisor cgroup `sup`, which holds the reader.
const SUP_PIDS: u32 = 64;
/// Seconds the supervisor outlives the timeout, as a backstop if the host never stops it.
const SUPERVISOR_SLACK_SECS: u64 = 60;
/// Seconds the release waits for the workload's uid-1000 process to exist.
const RELEASE_WAIT_SECS: u32 = 5;
/// The release script's exit code when it gave up before opening the gate, because no process of the
/// workload appeared: the command then never ran. No other path of the script ends with it, and it is
/// none of the codes a shell gives to a failure of its own (1, 2, 126, 127, 128 and a signal).
const NO_PROCESS_EXIT: i32 = 97;
/// Seconds the counters read waits for `work` to empty after `cgroup.kill`.
const EMPTY_WAIT_SECS: u32 = 5;
/// The directory of the gate, a tmpfs because the rootfs is read-only.
const GATE_DIR: &str = "/run/es";
/// The FIFO the workload waits on.
const GATE: &str = "/run/es/gate";
/// The delimiter of each counters section in the counters invocation's output.
pub const COUNTER_MARK: &str = "== ";
/// The section, with nothing in it, that says processes were left in `work` when the counters were read.
const POPULATED_SECTION: &str = "populated";
/// The files of `work` the counters invocation prints, in order, each after a `== <name>` line.
pub const COUNTER_FILES: [&str; 4] = ["memory.peak", "memory.events", "pids.peak", "pids.events"];

/// The ordered `container` command lines for `run`, each starting with `container`, indexed by
/// [`START`], [`SETUP`], [`WORKLOAD`], [`RELEASE`] and [`COUNTERS`].
///
/// `project` is the `key=value` label that says which project the run is of, when there is one to give.
///
/// `name` is the container's id, `clone` the host directory the run works in (`Stage::dir()`),
/// mounted read-write at [`GUEST_ROOT`]; for a `hard` disk run it is the project directory inside the
/// mounted disk image, bound exactly as a clone is. The workload invocation must be started before
/// [`RELEASE`] runs, and the supervisor is stopped by the host, never by the guest.
///
/// Refuses, with `key: None`, a run this backend cannot enforce: another backend, a network profile
/// other than `offline` (probe: net-none proves only that one), no image, a `name` outside
/// `[A-Za-z0-9_.-]` or empty, a `clone` path holding a comma (it would end the `--mount` value and
/// add options), an `env` name that is empty or has `=`, or a `cwd` that is absolute or leaves the
/// root.
pub fn invocations(
    run: &ResolvedRun,
    name: &str,
    clone: &Path,
    project: Option<&str>,
) -> Result<Vec<Vec<String>>, Refusal> {
    if run.backend != BackendId::AppleContainer {
        return Err(Refusal::unkeyed(
            "the container builder runs only the apple-container backend",
        ));
    }
    if run.network != NetworkProfile::Offline {
        return Err(Refusal::unkeyed(format!(
            "the apple-container backend runs only the offline profile; {} requested",
            run.network.as_str()
        )));
    }
    let image = run
        .image
        .as_deref()
        .ok_or_else(|| Refusal::unkeyed("the apple-container backend needs an image"))?;
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return Err(Refusal::unkeyed(format!(
            "container name {name:?} must be non-empty and use only letters, digits, `_`, `.` and `-`"
        )));
    }
    let clone = clone.to_str().filter(|p| !p.contains(',')).ok_or_else(|| {
        Refusal::unkeyed(format!(
            "clone path {} is not UTF-8 or holds a comma, which `--mount` cannot carry",
            clone.display()
        ))
    })?;
    let workdir = workdir(run.cwd.as_deref())?;
    let env = environment(&run.env)?;

    let ceiling = run.limits.memory_mib;
    let sleep_secs = run.limits.timeout_ms.div_ceil(1000) + SUPERVISOR_SLACK_SECS;
    let s = |v: &str| v.to_owned();
    let exec = |user: Option<&str>| {
        let mut v = vec![s("container"), s("exec")];
        if let Some(u) = user {
            v.extend([s("--user"), s(u)]);
        }
        v
    };

    // probe: net-none (--network none), cgroup-root (--memory becomes the guest root's memory.max),
    // mount-dir-only (the source is the clone directory; no `readonly`, the clone is the run's own).
    // -d --rm --init (without --init the fork bomb's zombies stay counted).
    let mut start = vec![
        s("container"),
        s("run"),
        s("-d"),
        s("--rm"),
        s("--init"),
        // probe: rootfs-readonly. The guest's own disk takes no writes (a sparse host file of up to
        // 504 GB otherwise); `/tmp` is memory, charged to `work`'s memory.max.
        s("--read-only"),
        s("--tmpfs"),
        s("/tmp"),
        // The gate's directory: root owns it and sets it 755, so uid 1000 can open the FIFO but not
        // replace it.
        s("--tmpfs"),
        s(GATE_DIR),
        s("--name"),
        s(name),
        s("--network"),
        s("none"),
        // Orchard, a container manager for Apple's container system, shows a container carrying
        // these labels as a sandbox, with its owner and network. Host-side metadata: the guest can
        // neither read nor change them. It knows three network values, `nat`, `host-only` and
        // `allowlist`, and reads any other as open egress; `host-only`, which it shows as isolated, is
        // the one that claims no egress.
        s("--label"),
        s("com.orchard.sandbox=true"),
        s("--label"),
        s("com.orchard.sandbox.owner=explosive-sandbox"),
        s("--label"),
        s("com.orchard.sandbox.network=host-only"),
        // The run's own ceiling: `--memory` below is the VM's, which is larger.
        s("--label"),
        format!("{LABEL_PREFIX}memory-mib={ceiling}"),
        s("--memory"),
        format!("{}M", ceiling + MEMORY_HEADROOM_MIB),
        s("--cpus"),
        run.limits.cpus.to_string(),
        s("--mount"),
        format!("type=bind,source={clone},target={GUEST_ROOT}"),
    ];
    if let Some(project) = project {
        start.extend([s("--label"), s(project)]);
    }
    start.extend([s(image), s("sleep"), sleep_secs.to_string()]);

    // probe: cgroup-child-pids (a child cgroup's pids.max holds; the cgroup that delegates must hold
    // no process, so every pid of `/` moves to `sup` first), cgroup-root (memory.max in bytes).
    let mut setup = exec(None);
    setup.extend([s(name), s("sh"), s("-c"), setup_script(run)]);

    // The workload: uid 1000 cannot rewrite work/pids.max, work/cgroup.procs or sup/cgroup.procs.
    // Exit 124: the gate never opened; 125: not in `work`, so it never runs unconfined.
    let mut workload = exec(Some(WORKLOAD_USER));
    workload.extend(["--cwd".to_owned(), workdir]);
    workload.extend(env);
    workload.extend([s(name), s("sh"), s("-c"), workload_script(), s("sh")]);
    workload.extend(run.argv.iter().cloned());

    let mut release = exec(None);
    release.extend([s(name), s("sh"), s("-c"), release_script()]);

    let mut counters = exec(None);
    counters.extend([s(name), s("sh"), s("-c"), counters_script()]);

    Ok(vec![start, setup, workload, release, counters])
}

/// The guest working directory for `cwd`, relative to [`GUEST_ROOT`].
fn workdir(cwd: Option<&str>) -> Result<String, Refusal> {
    let Some(cwd) = cwd else {
        return Ok(GUEST_ROOT.to_owned());
    };
    let mut out = GUEST_ROOT.to_owned();
    for c in Path::new(cwd).components() {
        match c {
            Component::Normal(n) => {
                out.push('/');
                out.push_str(&n.to_string_lossy());
            }
            Component::CurDir => {}
            _ => {
                return Err(Refusal::unkeyed(format!(
                    "cwd {cwd:?} must stay inside the project root"
                )));
            }
        }
    }
    Ok(out)
}

/// The `--env` arguments: `HOME` and `TMPDIR` default to `/tmp` (uid 1000 owns no home in the image),
/// and the spec's own variables override them.
fn environment(env: &BTreeMap<String, String>) -> Result<Vec<String>, Refusal> {
    let mut merged = BTreeMap::from([
        ("HOME".to_owned(), "/tmp".to_owned()),
        ("TMPDIR".to_owned(), "/tmp".to_owned()),
    ]);
    for (k, v) in env {
        if k.is_empty() || k.contains('=') {
            return Err(Refusal::unkeyed(format!(
                "environment name {k:?} is empty or contains `=`"
            )));
        }
        merged.insert(k.clone(), v.clone());
    }
    Ok(merged
        .into_iter()
        .flat_map(|(k, v)| ["--env".to_owned(), format!("{k}={v}")])
        .collect())
}

/// Root, once: split the cgroup tree and create the gate. `set -e` makes any failing step fatal, so
/// a half-built arrangement never reaches the workload.
fn setup_script(run: &ResolvedRun) -> String {
    format!(
        "set -e; cd /sys/fs/cgroup; mkdir sup work; \
for p in $(cat cgroup.procs); do echo $p > sup/cgroup.procs 2>/dev/null || true; done; \
echo '+pids +memory' > cgroup.subtree_control; \
echo {SUP_PIDS} > sup/pids.max; echo {} > work/pids.max; echo {} > work/memory.max; \
chmod 755 {GATE_DIR}; mkfifo -m 666 {GATE}",
        run.limits.pids,
        run.limits.memory_mib * 1024 * 1024,
    )
}

/// The workload's wrapper; `"$@"` is the command, passed as arguments so no shell parses it.
/// A name that starts with `-` ends as not found: a shell's `exec` would read it as an option, and
/// `exec --` is no way out, since dash (the `sh` of Debian images) looks for a command of that name.
fn workload_script() -> String {
    format!(
        "read _ < {GATE} || exit 124; \
[ \"$(cat /proc/self/cgroup)\" = \"0::/work\" ] || exit 125; \
case \"$1\" in -*) echo \"sh: exec: $1: not found\" >&2; exit 127;; esac; exec \"$@\""
    )
}

/// Root, after the workload's process exists: every uid-1000 process into `work`, then the gate opens.
/// It retries for up to [`RELEASE_WAIT_SECS`] until it has moved at least one process and exits with
/// [`NO_PROCESS_EXIT`], without opening the gate, when none ever appears; no other failure ends so. A
/// move that fails on a vanished pid does not count; the workload's own check refuses to run outside
/// `work`.
fn release_script() -> String {
    format!(
        "cd /sys/fs/cgroup; n=0; i=0; while [ $i -lt {} ]; do \
for d in /proc/[0-9]*; do \
[ \"$(stat -c %u $d 2>/dev/null)\" = 1000 ] && echo ${{d#/proc/}} > work/cgroup.procs 2>/dev/null && n=$((n+1)); \
done; [ $n -gt 0 ] && break; i=$((i+1)); sleep 0.1; done; \
[ $n -gt 0 ] || {{ echo 'no workload process appeared' >&2; exit {NO_PROCESS_EXIT}; }}; echo go > {GATE}",
        RELEASE_WAIT_SECS * 10
    )
}

/// Root, in `sup`, after the workload ended: first every process still in `work` is killed
/// (`cgroup.kill`) and the script waits, for up to [`EMPTY_WAIT_SECS`], until `cgroup.events` says
/// `populated 0`. A `work` that has not emptied by then is announced by a [`POPULATED_SECTION`] line, and
/// the counters are read all the same: they only grow, so a limit already counted is known.
/// Then each counter file of `work` under a `== <name>` line.
fn counters_script() -> String {
    format!(
        "cd /sys/fs/cgroup/work; echo 1 > cgroup.kill; i=0; \
until grep -q 'populated 0' cgroup.events; do i=$((i+1)); \
[ $i -le {} ] || {{ echo '{COUNTER_MARK}{POPULATED_SECTION}'; break; }}; sleep 0.1; done; \
for f in {}; do echo \"{COUNTER_MARK}$f\"; cat /sys/fs/cgroup/work/$f; done",
        EMPTY_WAIT_SECS * 10,
        COUNTER_FILES.join(" ")
    )
}

/// The root `exec` that kills every process of `work` at once (`cgroup.kill`, which also reaps the
/// workload's descendants), for the container named `name`.
pub fn kill_invocation(name: &str) -> Vec<String> {
    [
        "container",
        "exec",
        name,
        "sh",
        "-c",
        "echo 1 > /sys/fs/cgroup/work/cgroup.kill",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// The command that stops, and with `--rm` removes, the container named `name`.
pub fn stop_invocation(name: &str) -> Vec<String> {
    ["container", "stop", "--time", "2", name]
        .map(str::to_owned)
        .to_vec()
}

/// What the guest's `work` cgroup counted, read after the workload ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    /// `memory.peak`, in bytes.
    pub memory_peak: u64,
    /// `memory.events` `oom_kill`: processes the memory ceiling killed.
    pub oom_kill: u64,
    /// `pids.events` `max`: forks refused by the process cap.
    pub pids_max: u64,
    /// Processes were still in `work` when the counters were read, although all had been killed: the
    /// counts are true, and may not be the last.
    pub populated: bool,
}

/// Parses the output of the counters invocation. Refuses, naming the first gap, when a file's
/// section or the value the verdict reads from it is missing: a verdict never guesses a counter.
pub fn parse_counters(out: &str) -> Result<Counters, String> {
    let mut sections: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut current = None;
    for line in out.lines() {
        if let Some(name) = line.strip_prefix(COUNTER_MARK) {
            current = Some(name.trim());
            sections.entry(name.trim()).or_default();
        } else if let Some(name) = current {
            sections.entry(name).or_default().push(line);
        }
    }
    let value = |file: &str, key: Option<&str>| -> Result<u64, String> {
        let lines = sections
            .get(file)
            .ok_or_else(|| format!("the counters have no {file} section"))?;
        let text = match key {
            None => lines.first().copied(),
            Some(k) => lines
                .iter()
                .find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix(' '))),
        };
        text.and_then(|t| t.trim().parse().ok())
            .ok_or_else(|| format!("{file} has no readable {}", key.unwrap_or("value")))
    };
    Ok(Counters {
        memory_peak: value("memory.peak", None)?,
        oom_kill: value("memory.events", Some("oom_kill"))?,
        pids_max: value("pids.events", Some("max"))?,
        populated: sections.contains_key(POPULATED_SECTION),
    })
}

fn setup_refusal(reason: impl Into<String>) -> Refusal {
    Refusal::keyed("setup", reason)
}

/// How long the control commands (`start`, `setup`, `release`, `counters`) may take.
const CONTROL_DEADLINE: Duration = Duration::from_secs(60);
/// How long the workload exec gets to end after `cgroup.kill` before the host abandons it.
const KILL_GRACE: Duration = Duration::from_secs(2);
/// How often the host looks at the workload and the clock.
const POLL: Duration = Duration::from_millis(10);
/// The most a control command's output is kept, to bound the host's memory.
const CONTROL_OUTPUT_CAP: u64 = 64 * 1024;

/// A finished control command.
#[derive(Debug)]
struct Done {
    status: ExitStatus,
    stdout: String,
    stderr: String,
}

/// What a test process starts in place of `container`, for all of its threads, once it is set.
#[cfg(test)]
pub(crate) static STAND_IN: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// The `container` this process starts. `Err` is the reason of the refusal of [`program::container`].
pub fn installed_container() -> Result<Container, String> {
    #[cfg(test)]
    if let Some(stand_in) = STAND_IN.get() {
        // A test makes this file to have the check refuse from then on.
        if stand_in.with_file_name("refused").exists() {
            return Err("the signature of the stand-in is not valid".into());
        }
        return Ok(Container {
            path: stand_in.clone(),
            signed_by_apple: false,
        });
    }
    // Only a debug build takes the word of a test about where it is: a shipped one looks in two fixed places.
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("EXPLOSIVE_SANDBOX_TEST_CONTAINER") {
        return Ok(Container {
            path: path.into(),
            signed_by_apple: false,
        });
    }
    program::container().map_err(|r| r.reason)
}

/// `container`, to be given its arguments; every start of it on the host is one of these. It inherits this process's
/// environment without what would change which system it talks to or what it loads ([`is_kept_from_container`]). `Err`
/// as in [`installed_container`].
pub fn container_command() -> Result<Command, String> {
    let mut command = clean_command()?;
    // A key in the terminal ends the run, which then ends these: it is not for them, or the run would lose what it still asks.
    command.process_group(0);
    Ok(command)
}

/// Becomes `container system start`, with a Linux kernel or without, and so returns only when it cannot, with why.
pub fn become_start(with_kernel: bool) -> String {
    let kernel = match with_kernel {
        true => "--enable-kernel-install",
        false => "--disable-kernel-install",
    };
    match clean_command() {
        Ok(mut command) => command.args(["system", "start", kernel]).exec().to_string(),
        Err(why) => why,
    }
}

/// [`container_command`] in this process's own group.
fn clean_command() -> Result<Command, String> {
    let mut command = Command::new(installed_container()?.path);
    // The name a person sees in a list of processes, whatever the place it was found in.
    command.arg0("container");
    for (name, _) in std::env::vars_os().filter(|(n, _)| is_kept_from_container(n)) {
        command.env_remove(name);
    }
    Ok(command)
}

/// Whether the variable `name` is one of `container`'s own settings or of the system's loader.
fn is_kept_from_container(name: &std::ffi::OsStr) -> bool {
    let name = name.as_encoded_bytes();
    name.starts_with(b"CONTAINER_") || name.starts_with(b"DYLD_")
}

/// The command of `invocation`, whose first word is `container`.
fn command_of(invocation: &[String]) -> Result<Command, String> {
    // A test can put a shell in the place of one step of a run.
    #[cfg(test)]
    if invocation[0] != "container" {
        let mut command = Command::new(&invocation[0]);
        command.args(&invocation[1..]);
        return Ok(command);
    }
    let mut command = container_command()?;
    command.args(&invocation[1..]);
    Ok(command)
}

/// Runs `args`, an invocation of `container`, to completion, killing it at `deadline`. `Err` says what stopped it
/// from running.
fn ctl(args: &[String], deadline: Duration) -> Result<Done, String> {
    ctl_capped(args, deadline, CONTROL_OUTPUT_CAP)
}

/// [`ctl`] that keeps up to `cap` bytes of each of the two streams.
fn ctl_capped(args: &[String], deadline: Duration, cap: u64) -> Result<Done, String> {
    let mut child = command_of(args)?
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!(
                "could not run `{}`: {e}",
                args[..2.min(args.len())].join(" ")
            )
        })?;
    let out = capped_reader(child.stdout.take().expect("piped"), cap);
    let err = capped_reader(child.stderr.take().expect("piped"), cap);
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < deadline => std::thread::sleep(POLL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "`{}` did not finish in {deadline:?}",
                    args[..2.min(args.len())].join(" ")
                ));
            }
            Err(e) => return Err(format!("waiting for `{}`: {e}", args[0])),
        }
    };
    let text = |rx| String::from_utf8_lossy(&collect(&rx).0).into_owned();
    Ok(Done {
        status,
        stdout: text(out),
        stderr: text(err),
    })
}

/// How long a container that does not stop is asked to before the host ends its VM.
fn stop_deadline() -> Duration {
    #[cfg(test)]
    if STAND_IN.get().is_some() {
        return Duration::from_secs(3);
    }
    Duration::from_secs(20)
}

/// How long the containers that dead hosts left are asked to stop, all of them together, before their VMs are ended.
pub const ORPHANS_DEADLINE: Duration = Duration::from_secs(5);

/// The least one `container stop` is given: it leaves the container 2 s of its own.
const STOP_LEAST: Duration = Duration::from_secs(3);

/// How a container that `container` could not stop ended.
struct Outlived {
    /// A sentence for a person.
    why: String,
    /// The VM may still run.
    up: bool,
}

/// Ends with `kill` the VM of a container that did not stop for the reason `refused`; `is_up` says whether it is there.
fn end_by_host(
    refused: &str,
    is_up: &dyn Fn() -> bool,
    kill: &dyn Fn() -> Result<(), String>,
) -> Outlived {
    let killed = kill();
    let up = killed.is_err() && is_up();
    let end = match &killed {
        Ok(()) => "and was ended by the host",
        Err(_) if !up => "and is gone all the same",
        Err(_) => "nor ended by the host, and may still run",
    };
    let mut why = format!("the container could not be stopped by `container` {end}: {refused}");
    if up && let Err(e) = killed {
        why = format!("{why}; {e}");
    }
    Outlived { why, up }
}

/// Ends a container: calls `stop`, with the time it may take, until it succeeds or `is_up` says the VM is gone, and
/// after `first` ends the VM with `kill`. `None` when that was not needed.
fn end_container(
    first: Duration,
    stop: &dyn Fn(Duration) -> Result<(), String>,
    is_up: &dyn Fn() -> bool,
    kill: &dyn Fn() -> Result<(), String>,
) -> Option<Outlived> {
    let end = Instant::now() + first;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let refused = match stop(left.max(STOP_LEAST)) {
            Ok(()) => return None,
            Err(e) => e,
        };
        let again = Instant::now() + Duration::from_millis(500);
        loop {
            if !is_up() {
                return None;
            }
            if Instant::now() >= end {
                return Some(end_by_host(&refused, is_up, kill));
            }
            if Instant::now() >= again {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Asks `container` once to stop the container `name`, for `deadline` at most. `Err` says why it did not.
fn ask_to_stop(name: &str, deadline: Duration) -> Result<(), String> {
    must_succeed(
        "stopping the container",
        ctl(&stop_invocation(name), deadline),
    )
    .map(drop)
    .map_err(|r| r.reason)
}

/// Ends the container of the run `run_id`, `es-<run_id>`, whatever state it is in, and says whether it is gone; one that
/// does not exist is. `dir` is the run's directory. For a run whose host died: nothing else enforces its timeout any
/// more. It is asked to stop once, until `by`, and not at all after that; then its VM is ended, which standard error
/// says.
pub fn stop_run_container(run_id: &str, dir: &Path, by: Instant) -> bool {
    let name = container_name(run_id);
    let left = by.saturating_duration_since(Instant::now());
    let asked = if left.is_zero() {
        Err("no time was left to ask it".to_owned())
    } else {
        ask_to_stop(&name, left)
    };
    let Err(refused) = asked else { return true };
    let is_up = || is_held_by_a_vm(dir);
    if !is_up() {
        return true;
    }
    let shares = [
        dir.join("project"),
        dir.join(image::MOUNT_DIR).join("project"),
    ];
    let end = end_by_host(&refused, &is_up, &|| kill_vm(&shares));
    tell(format!("{name}: {}", end.why));
    !end.up
}

/// Stops the run's container when it goes out of scope, on every path out of the run, a panic
/// included. Stopping a container that is already gone is harmless.
struct Stopper<'a> {
    name: String,
    /// The stage whose clone the container's VM holds.
    stage: &'a Stage,
    stopped: bool,
}

impl Stopper<'_> {
    fn new<'a>(name: &str, stage: &'a Stage) -> Stopper<'a> {
        Stopper {
            name: name.to_owned(),
            stage,
            stopped: false,
        }
    }

    /// Stops it, the first time; the run keeps its slot meanwhile, since the VM keeps its memory. Gives why `container`
    /// could not, when it could not, and says it on standard error. The stage of a VM that may still run is kept.
    fn stop(&mut self) -> Option<String> {
        if std::mem::replace(&mut self.stopped, true) {
            return None;
        }
        let dir = self.stage.dir();
        let end = end_container(
            stop_deadline(),
            &|left| ask_to_stop(&self.name, left),
            &|| is_held_by_a_vm(dir),
            &|| kill_vm(&[dir.to_owned()]),
        )?;
        tell(format!("{}: {}", self.name, end.why));
        if end.up {
            self.stage.keep();
        }
        Some(end.why)
    }
}

impl Drop for Stopper<'_> {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Whether what `container image ls -q` printed has `image` (`name[:tag]`, tag `latest` by default; a digest
/// reference is never found).
fn image_listed(listing: &str, image: &str) -> bool {
    let image = image
        .strip_prefix("docker.io/library/")
        .or_else(|| image.strip_prefix("docker.io/"))
        .unwrap_or(image);
    let (name, tag) = match image.rsplit_once(':') {
        Some((n, t)) if !t.contains('/') => (n, t),
        _ => (image, "latest"),
    };
    let full = format!("{name}:{tag}");
    listing.lines().any(|line| line.trim() == full)
}

/// Whether `image` is present locally. `Err` when `container` could not say.
fn has_image(image: &str) -> Result<bool, Refusal> {
    let args = ["container", "image", "ls", "-q"].map(String::from);
    let images = ctl(&args, Duration::from_secs(20))
        .map_err(|e| setup_refusal(format!("listing images: {e}")))?;
    Ok(images.status.success() && image_listed(&images.stdout, image))
}

/// How long one question for the digest of an image may take.
const DIGEST_DEADLINE: Duration = Duration::from_secs(3);
/// The most bytes read of what `container` says of an image: it has the configuration and history of every platform.
const DIGEST_OUTPUT_CAP: u64 = 4 << 20;

/// The digest `container` has for the image `image` now; `None` when it does not say one.
fn image_digest(image: &str) -> Option<String> {
    let args = ["container", "image", "inspect", image].map(str::to_owned);
    let done = ctl_capped(&args, DIGEST_DEADLINE, DIGEST_OUTPUT_CAP).ok()?;
    done.status.success().then(|| digest_in(&done.stdout))?
}

/// `before` when `now` gives the same digest; it is not asked without one.
fn unchanged(before: Option<String>, now: impl FnOnce() -> Option<String>) -> Option<String> {
    before.filter(|before| now().as_ref() == Some(before))
}

/// The digest in what `container image inspect` printed for one name, as `sha256:` and 64 digits.
fn digest_in(printed: &str) -> Option<String> {
    let listing: serde_json::Value = serde_json::from_str(printed).ok()?;
    let digest = listing
        .pointer("/0/configuration/descriptor/digest")?
        .as_str()?;
    let digits = digest.strip_prefix("sha256:")?;
    let is_digit = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    (digits.len() == 64 && digits.bytes().all(is_digit)).then(|| digest.to_owned())
}

/// The apple-container backend: one Linux VM per run, memory and processes bounded by cgroup v2
/// limits the workload cannot rewrite, and no network.
#[derive(Debug, Clone)]
pub struct ContainerBackend {
    image: String,
    service: ContainerService,
    /// The label that names the run's project, as [`invocations`] takes it.
    project: Option<String>,
    /// Whether Apple signed the `container` that started a run; not set before one was.
    signed_by_apple: std::sync::OnceLock<bool>,
    /// The image's digest as the stage was made; not set when it was not asked.
    digest: std::sync::OnceLock<Option<String>>,
}

/// How long after one look at the clone the host asks whether another is due (see [`Pace`]). The
/// overshoot of a soft bound is what a workload writes in one interval, plus one walk, plus the kill's
/// latency.
const DISK_POLL: Duration = Duration::from_millis(100);

/// What one walk of a directory may cost before it is abandoned: a workload that makes millions of
/// tiny files, or a tree too deep to follow with one descriptor per level, must not stall the host.
#[derive(Debug, Clone, Copy)]
struct WalkBudget {
    /// Directory entries visited.
    entries: u64,
    /// Wall-clock time of one walk.
    time: Duration,
    /// Directory levels below the root; one descriptor is held per level.
    depth: usize,
}

/// The budget of every walk of a run's clone.
const WALK_BUDGET: WalkBudget = WalkBudget {
    entries: 1_000_000,
    time: Duration::from_secs(2),
    depth: 64,
};

/// What one walk measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Usage {
    /// Allocated bytes (`st_blocks` * 512) of every entry seen, sparse holes excluded.
    bytes: u64,
    /// The walk saw everything. `false` when the budget ran out or an entry could not be read: the
    /// size is then a lower bound and the caller fails closed.
    complete: bool,
}

/// Measures the allocated size of the tree under `dir`, following no symlink.
///
/// Every directory is opened with `O_NOFOLLOW | O_DIRECTORY` relative to its parent's descriptor and
/// every entry is read with `fstatat(AT_SYMLINK_NOFOLLOW)`, so a link counts as itself (zero blocks)
/// and a directory swapped for a link mid-walk is not entered. Hard-linked files count once. An entry
/// that vanishes mid-walk is skipped; any other read failure (a directory the workload made
/// unreadable, for one) or a spent budget makes the result incomplete.
fn measure(dir: &Path, budget: WalkBudget) -> Usage {
    measure_files(dir, budget).0
}

/// As [`measure`], and the `(device, inode)` of every regular file the walk counted or recognised, for
/// de-duplicating against the files the VM holds open.
fn measure_files(dir: &Path, budget: WalkBudget) -> (Usage, std::collections::HashSet<(u32, u64)>) {
    let Ok(root) = crate::stage::open_dir(dir) else {
        let none = Usage {
            bytes: 0,
            complete: false,
        };
        return (none, Default::default());
    };
    let mut walk = Walk {
        bytes: 0,
        complete: true,
        entries: 0,
        deadline: Instant::now() + budget.time,
        budget,
        files: std::collections::HashSet::new(),
    };
    walk.dir(root, 0);
    let usage = Usage {
        bytes: walk.bytes,
        complete: walk.complete,
    };
    (usage, walk.files)
}

struct Walk {
    bytes: u64,
    complete: bool,
    entries: u64,
    deadline: Instant,
    budget: WalkBudget,
    /// Every regular file seen, by `(st_dev, st_ino)`: hard links count once, and the VM's open
    /// descriptors are matched against it.
    files: std::collections::HashSet<(u32, u64)>,
}

impl Walk {
    /// Walks one directory, consuming its descriptor.
    fn dir(&mut self, fd: std::os::fd::OwnedFd, depth: usize) {
        use std::os::fd::IntoRawFd;
        let raw = fd.into_raw_fd();
        // SAFETY: `raw` is an open directory descriptor this function owns; `fdopendir` takes it over
        // on success, and on failure it is closed here.
        let dirp = unsafe { libc::fdopendir(raw) };
        if dirp.is_null() {
            unsafe { libc::close(raw) };
            self.complete = false;
            return;
        }
        // SAFETY: `dirp` is a live stream until `closedir` below.
        let dfd = unsafe { libc::dirfd(dirp) };
        loop {
            // SAFETY: errno is thread-local; it separates the end of the stream from an error.
            unsafe { *libc::__error() = 0 };
            // SAFETY: `dirp` is live; the entry is read before the next `readdir` on it.
            let ent = unsafe { libc::readdir(dirp) };
            if ent.is_null() {
                if unsafe { *libc::__error() } != 0 {
                    self.complete = false;
                }
                break;
            }
            // SAFETY: `d_name` is a NUL-terminated array inside the live entry.
            let name = unsafe { std::ffi::CStr::from_ptr((*ent).d_name.as_ptr()) }.to_owned();
            if name.to_bytes() == b"." || name.to_bytes() == b".." {
                continue;
            }
            self.entries += 1;
            if self.entries > self.budget.entries || Instant::now() > self.deadline {
                self.complete = false;
                break;
            }
            self.entry(dfd, &name, depth);
        }
        // SAFETY: closes the stream and the descriptor it owns.
        unsafe { libc::closedir(dirp) };
    }

    fn entry(&mut self, parent: libc::c_int, name: &std::ffi::CStr, depth: usize) {
        // SAFETY: an all-zero `stat` is a valid out-parameter.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `parent` is a live directory descriptor, `name` a NUL-terminated entry name.
        let rc =
            unsafe { libc::fstatat(parent, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) };
        if rc != 0 {
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOENT) {
                self.complete = false;
            }
            return;
        }
        let is_dir = st.st_mode & libc::S_IFMT == libc::S_IFDIR;
        let first = st.st_mode & libc::S_IFMT != libc::S_IFREG
            || self.files.insert((st.st_dev as u32, st.st_ino));
        let counted = first || st.st_nlink <= 1;
        if counted {
            self.bytes = self
                .bytes
                .saturating_add((st.st_blocks as u64).saturating_mul(512));
        }
        if !is_dir {
            return;
        }
        if depth + 1 > self.budget.depth {
            self.complete = false;
            return;
        }
        // SAFETY: as for `fstatat`; `O_NOFOLLOW | O_DIRECTORY` refuse a link or a swapped-in file.
        let child = unsafe {
            libc::openat(
                parent,
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if child < 0 {
            // A swap for a link or a file (ELOOP, ENOTDIR) or a removal is the workload racing the
            // walk; the next walk sees what replaced it. Anything else, EACCES included, hides
            // content the host cannot count.
            match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP) => {}
                _ => self.complete = false,
            }
            return;
        }
        // SAFETY: `child` is a fresh descriptor nothing else owns.
        let child = unsafe { std::os::fd::OwnedFd::from_raw_fd(child) };
        self.dir(child, depth + 1);
    }
}

/// The longest the clone goes without a walk while nothing calls for one, unless one walk takes so long
/// that [`REST_WALKS`] of them are more.
const DISK_REST: Duration = Duration::from_secs(10);

/// How many times the last walk's duration that same wait is at the least: walks of a run in which
/// nothing happens take a twentieth of one processor at the most.
const REST_WALKS: u32 = 20;

/// What the kernel says in one poll, without a walk.
#[derive(Debug, Clone, Copy)]
struct Reading {
    /// What the VM's process wrote so far ([`VmProcess::written`]).
    written: u64,
    /// The free bytes of the volume that holds the clone.
    free: u64,
}

/// When the clone is walked again.
///
/// A walk is due when the VM's process wrote since the last one began. How much it wrote is not used:
/// space can be taken with next to nothing written, by reserving it or by writing single bytes far
/// apart, so a small step of the count does not mean that little was taken. A reservation can leave the
/// count still, and mostly does on a volume whose free space is contiguous. So a walk is also due when the
/// volume's free space moved, since the last walk, by more than what the run had left under its ceiling:
/// for reservations there, that is the main guard. In any case one is due after [`DISK_REST`], or after
/// [`REST_WALKS`] times the last walk when that is longer: 40 s for the longest walk there is.
/// Free space moves for other programs too: that costs a walk, and never saves one. What they give back
/// can hide what the run takes, so a move counts the same in both directions.
///
/// A poll that the kernel does not answer makes a walk due, and so does the next one it answers.
struct Pace {
    limit: u64,
    /// The reading of the last poll; `None` before the first and when the kernel did not answer.
    last: Option<Reading>,
    /// How far free space moved since the last walk began, every step added up.
    moved: u64,
    /// What the last walk measured.
    measured: u64,
    /// When the wait since the last walk is over.
    rested: Option<Instant>,
}

impl Pace {
    /// The pace of a run with a ceiling of `limit` bytes, whose first walk is due.
    fn new(limit: u64) -> Pace {
        Pace {
            limit,
            last: None,
            moved: 0,
            measured: 0,
            rested: None,
        }
    }

    /// Whether a walk is due at `now`, given what was just read. A caller told `true` walks at once and
    /// then calls [`walked`](Self::walked): what is taken during that walk is found by the next poll.
    /// A count that went backwards moved like any other. An error makes a walk due, a VM that is gone
    /// included, since the walk is what tells it.
    fn due(&mut self, now: Instant, reading: Result<Reading, ProcError>) -> bool {
        let Ok(r) = reading else {
            // Compared with the reading before, moves of free space that cancel out would not be seen.
            self.last = None;
            return true;
        };
        let wrote = self.last.is_none_or(|l| l.written != r.written);
        let step = self.last.map_or(0, |l| l.free.abs_diff(r.free));
        self.moved = self.moved.saturating_add(step);
        self.last = Some(r);
        let due = wrote
            || self.measured.saturating_add(self.moved) > self.limit
            || self.rested.is_some_and(|at| now >= at);
        if due {
            self.moved = 0;
        }
        due
    }

    /// Notes a walk that ended at `now`, took `took` and measured `bytes`.
    fn walked(&mut self, now: Instant, took: Duration, bytes: u64) {
        self.measured = bytes;
        self.rested = Some(now + DISK_REST.max(took.saturating_mul(REST_WALKS)));
    }
}

/// One poll's [`Reading`] for the clone at `dir`, served by `vm`.
fn read_kernel(dir: &Path, vm: &VmProcess) -> Result<Reading, ProcError> {
    let written = vm.written()?;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes())
        .map_err(|e| ProcError::Failed(format!("the clone's path: {e}")))?;
    // SAFETY: an all-zero struct is a valid out-parameter.
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is NUL-terminated and `fs` is a live `statfs`.
    if unsafe { libc::statfs(path.as_ptr(), &mut fs) } != 0 {
        let e = std::io::Error::last_os_error();
        return Err(ProcError::Failed(format!("statfs of the clone: {e}")));
    }
    Ok(Reading {
        written,
        free: fs.f_bfree.saturating_mul(u64::from(fs.f_bsize)),
    })
}

/// What the watcher thread shares with the run loop.
struct DiskShared {
    /// Largest allocated size seen, in bytes.
    peak: std::sync::atomic::AtomicU64,
    /// A walk saw more than the ceiling, or could not finish.
    over: std::sync::atomic::AtomicBool,
    /// The VM process was gone at a poll, before the host stopped it.
    vm_gone: std::sync::atomic::AtomicBool,
    /// The run is over; the thread leaves.
    stop: std::sync::atomic::AtomicBool,
}

/// Polls the allocated size of a run's clone on its own thread, so a slow walk never delays the
/// host's timeout check, and reports when it passes the ceiling or when the VM that serves the clone is
/// gone.
struct DiskWatch {
    shared: std::sync::Arc<DiskShared>,
    vm: VmProcess,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for DiskWatch {
    /// Tells the thread to leave when the run ends by any path, an early error included.
    fn drop(&mut self) {
        self.shared
            .stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl DiskWatch {
    /// Starts watching `dir` against `limit_bytes`, with `baseline` already seen. Every [`DISK_POLL`]
    /// it asks [`Pace`] whether to measure `dir` again; what `vm` holds open under it counts too (see
    /// [`look`]).
    fn start(dir: &Path, limit_bytes: u64, baseline: Usage, vm: VmProcess) -> DiskWatch {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        let shared = std::sync::Arc::new(DiskShared {
            peak: AtomicU64::new(baseline.bytes),
            over: AtomicBool::new(false),
            vm_gone: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        let (s, dir, watched) = (shared.clone(), dir.to_owned(), vm.clone());
        let handle = std::thread::spawn(move || {
            let mut pace = Pace::new(limit_bytes);
            while !s.stop.load(Ordering::Relaxed) {
                let began = Instant::now();
                if pace.due(began, read_kernel(&dir, &watched)) {
                    let measured = look(&s, &dir, &watched, limit_bytes);
                    pace.walked(Instant::now(), began.elapsed(), measured.bytes);
                }
                if s.over.load(Ordering::Relaxed) || s.vm_gone.load(Ordering::Relaxed) {
                    return;
                }
                let until = Instant::now() + DISK_POLL;
                while Instant::now() < until && !s.stop.load(Ordering::Relaxed) {
                    std::thread::sleep(POLL);
                }
            }
        });
        DiskWatch {
            shared,
            vm,
            handle: Some(handle),
        }
    }

    /// Whether a walk has seen the ceiling passed.
    fn exceeded(&self) -> bool {
        self.shared.over.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether a poll found the VM process gone.
    fn vm_gone(&self) -> bool {
        self.shared
            .vm_gone
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Stops the thread and measures once more, files held open included, while the VM is still
    /// alive: call it before the host stops the container, so that a VM found gone here
    /// ([`vm_gone`](Self::vm_gone)) was not ended by the host.
    fn settle(&mut self, dir: &Path, limit_bytes: u64) {
        self.shared
            .stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        look(&self.shared, dir, &self.vm, limit_bytes);
    }

    /// Stops the thread (when [`settle`](Self::settle) has not), measures the tree once more (a
    /// workload that wrote and exited inside one interval is still counted) and returns the peak in
    /// bytes and whether the ceiling was passed.
    fn finish(mut self, dir: &Path, limit_bytes: u64) -> (u64, bool) {
        use std::sync::atomic::Ordering;
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        record(&self.shared, measure(dir, WALK_BUDGET), limit_bytes);
        (
            self.shared.peak.load(Ordering::Relaxed),
            self.shared.over.load(Ordering::Relaxed),
        )
    }
}

/// One poll: the walk of `dir` plus the allocation of the files `vm` holds open under it that the
/// walk did not see (a file unlinked while open has no name to walk). A VM that cannot be listed makes
/// the sample incomplete, so the run fails closed as `disk_limit`. One that is gone holds no file and
/// writes no more, so the walk is the whole measure, and `vm_gone` ends the run, never as `ok`. Returns
/// what it recorded.
fn look(s: &DiskShared, dir: &Path, vm: &VmProcess, limit_bytes: u64) -> Usage {
    let (walk, seen) = measure_files(dir, WALK_BUDGET);
    let usage = match vm.open_bytes(&seen) {
        Ok(open) => Usage {
            bytes: walk.bytes.saturating_add(open),
            complete: walk.complete,
        },
        Err(ProcError::Gone) => {
            s.vm_gone.store(true, std::sync::atomic::Ordering::Relaxed);
            walk
        }
        Err(ProcError::Failed(_)) => Usage {
            bytes: walk.bytes,
            complete: false,
        },
    };
    record(s, usage, limit_bytes);
    usage
}

/// Folds one walk into the shared state: the peak rises, and the run is over the ceiling when the
/// walk saw more than it or did not finish (fail closed: unmeasured is not within budget).
fn record(s: &DiskShared, usage: Usage, limit_bytes: u64) {
    use std::sync::atomic::Ordering;
    s.peak.fetch_max(usage.bytes, Ordering::Relaxed);
    if !usage.complete || usage.bytes > limit_bytes {
        s.over.store(true, Ordering::Relaxed);
    }
}

/// The refusal for a clone that already holds more than `diskMiB` (or cannot be measured) before
/// the workload starts. The clone's own size counts: an APFS clone reports every shared block, and
/// a workload rewriting a cloned file costs real space `st_blocks` would not show.
fn disk_baseline_refusal(usage: Usage, limit_mib: u64) -> Refusal {
    let reason = if usage.complete {
        format!(
            "the run directory already holds {} MiB, above diskMiB of {limit_mib}",
            usage.bytes.div_ceil(1 << 20)
        )
    } else {
        format!(
            "the run directory could not be measured within its budget (at least {} MiB seen) \
             and diskMiB of {limit_mib} cannot be enforced on a tree that cannot be measured",
            usage.bytes.div_ceil(1 << 20)
        )
    };
    Refusal::keyed("diskMiB", reason)
}

impl ContainerBackend {
    /// A backend whose `probe` expects `image` to be present locally. `run` looks for the run's own
    /// image again: it may be another of the policy's allowed images, or gone by then. A stopped container system is
    /// refused; see [`ContainerBackend::with_service`].
    pub fn new(image: impl Into<String>) -> ContainerBackend {
        ContainerBackend {
            image: image.into(),
            service: ContainerService::Refuse,
            project: None,
            signed_by_apple: std::sync::OnceLock::new(),
            digest: std::sync::OnceLock::new(),
        }
    }

    /// Asks `container` for the digest of the image and keeps it for the run's [provenance](Backend::provenance), which
    /// asks again. For a stage that is being made. Takes a few seconds at most, and never fails.
    pub fn note_image(&self) {
        let _ = self.digest.set(image_digest(&self.image));
    }

    /// The same backend, labelling the container with the project of `run`.
    pub fn with_project_of(mut self, run: &RunContext) -> ContainerBackend {
        self.project = Some(project_label(run));
        self
    }

    /// The same backend, starting a stopped container system when `service` is `Start`. The caller
    /// passes the resolved value (policy and environment); the backend never reads either.
    pub fn with_service(mut self, service: ContainerService) -> ContainerBackend {
        self.service = service;
        self
    }

    /// Refuses, naming `setup`, unless the container system runs and `image` is present locally.
    /// A stopped system is refused naming `containerService` unless `service` is `Start`, with which
    /// it is started once (never installing the kernel) and checked again. Never pulls: a pull is a
    /// network fetch the user did not ask for.
    fn check(image: &str, service: ContainerService) -> Result<(), Refusal> {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        if !system_running()? {
            if service != ContainerService::Start {
                return Err(stopped_refusal());
            }
            let started = start_outcome(ctl(
                &args(&["container", "system", "start", "--disable-kernel-install"]),
                CONTROL_DEADLINE,
            ))?;
            if !system_running()? {
                return Err(Refusal::unkeyed(format!(
                    "`container system start` returned but the container system is still not \
                     running: {}",
                    command_words(&started)
                )));
            }
            // `--disable-kernel-install` makes the start succeed without a kernel; the run would
            // fail later, so the refusal comes here, naming `setup`.
            if !default_kernel_installed() {
                return Err(missing_kernel_refusal());
            }
        }
        if !has_image(image)? {
            return Err(setup_refusal(format!(
                "image {image} is not present locally: pull it with `container image pull {image}`"
            )));
        }
        Ok(())
    }
}

/// Whether `container system status` reports the system running. `Err` when the tool cannot run.
fn system_running() -> Result<bool, Refusal> {
    let status = ctl(
        &["container", "system", "status"].map(String::from),
        Duration::from_secs(20),
    )
    .map_err(|e| setup_refusal(format!("apple `container` is not usable: {e}")))?;
    Ok(status.status.success()
        && status
            .stdout
            .lines()
            .any(|l| l.split_whitespace().collect::<Vec<_>>() == ["status", "running"]))
}

/// The refusal for a stopped system that the policy does not let a run start; it names the key that allows
/// starting it.
fn stopped_refusal() -> Refusal {
    Refusal::keyed(
        "containerService",
        "the container system is not running (it stops at every logout and restart): start it with \
         `container system start`, or set `containerService` to `start` in the policy \
         to let a run start it",
    )
}

/// Turns the result of `container system start --disable-kernel-install` into its output, or an
/// unkeyed refusal carrying the command's own message.
fn start_outcome(done: Result<Done, String>) -> Result<Done, Refusal> {
    let done = done.map_err(|e| Refusal::unkeyed(format!("`container system start`: {e}")))?;
    if done.status.success() {
        return Ok(done);
    }
    Err(Refusal::unkeyed(format!(
        "`container system start` failed ({}): {}",
        done.status,
        command_words(&done)
    )))
}

/// What a command printed, stderr then stdout, for a refusal's reason.
fn command_words(done: &Done) -> String {
    let words = format!("{} {}", done.stderr.trim(), done.stdout.trim());
    match words.trim() {
        "" => "no output".to_string(),
        w => w.to_string(),
    }
}

/// The text `container run` fails with when no default kernel is configured.
const KERNEL_NOT_CONFIGURED: &str = "default kernel not configured";

/// Where the container system keeps its default kernel for this machine's architecture, under the
/// home of the password database (never `$HOME`). `None` when that home cannot be found.
fn default_kernel_path() -> Option<std::path::PathBuf> {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        other => other,
    };
    Some(super::native::user_home()?.join(format!(
        "Library/Application Support/com.apple.container/kernels/default.kernel-{arch}"
    )))
}

/// Whether the default kernel is installed. An unknown home counts as not installed.
fn default_kernel_installed() -> bool {
    default_kernel_path().is_some_and(|p| p.exists())
}

/// The refusal for a container system without a kernel. `start` never installs one; running
/// `container system start` once by hand asks to, and the download is about 680 MB.
fn missing_kernel_refusal() -> Refusal {
    setup_refusal(
        "no default kernel is installed, and `containerService: start` never downloads one: run \
         `container system start` once by hand and accept the kernel install (about 680 MB)",
    )
}

/// [`must_succeed`] for the run's start invocation, where a failure saying no default kernel is
/// configured is the missing-kernel refusal naming `setup`.
fn start_run_container(done: Result<Done, String>) -> Result<Done, Refusal> {
    if let Ok(d) = &done
        && !d.status.success()
        && d.stderr.contains(KERNEL_NOT_CONFIGURED)
    {
        return Err(missing_kernel_refusal());
    }
    must_succeed("starting the container", done)
}

/// Fails the run, with the command's own words, when `done` did not succeed.
fn must_succeed(what: &str, done: Result<Done, String>) -> Result<Done, Refusal> {
    let done = done.map_err(|e| Refusal::unkeyed(format!("{what}: {e}")))?;
    if done.status.success() {
        Ok(done)
    } else {
        Err(Refusal::unkeyed(format!(
            "{what} failed ({}): {}",
            done.status,
            done.stderr.trim()
        )))
    }
}

/// Ends the workload's `container exec` client when the host gives up on it.
fn reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// The `exec` that prints what the workload uses every [`USED_EVERY`], in the cgroup whose peak the verdict reports. It is root's, and in
/// `sup` as every `exec`, so the workload cannot end it and it counts in none of the workload's limits.
fn memory_invocation(name: &str) -> Vec<String> {
    let script = format!(
        "cd /sys/fs/cgroup/work; while read v < memory.current; do echo $v; sleep {}; done",
        USED_EVERY.as_secs()
    );
    ["container", "exec", name, "sh", "-c", &script]
        .map(str::to_owned)
        .into()
}

/// One client of [`memory_invocation`], for as long as this lives. One for each number would write in the virtual machine each time, which
/// has the whole clone walked ([`Pace`]). Nothing here waits for it: a client that hangs, ends or prints something else costs the number alone.
struct WorkloadMemory {
    client: Child,
    told: Receiver<u64>,
    last: Option<(Instant, u64)>,
}

impl WorkloadMemory {
    fn ask(name: &str) -> Option<WorkloadMemory> {
        let mut client = command_of(&memory_invocation(name))
            .ok()?
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let printed = client.stdout.take().expect("piped");
        let (tell, told) = channel();
        std::thread::spawn(move || {
            let mut printed = BufReader::new(printed);
            while let Some(number) = next_number(&mut printed) {
                if tell.send(number).is_err() {
                    return;
                }
                // Half the time between two numbers: one that floods waits for its pipe, and keeps no processor here.
                std::thread::sleep(USED_EVERY / 2);
            }
        });
        Some(WorkloadMemory {
            client,
            told,
            last: None,
        })
    }

    /// What it said last, in bytes; `None` when that is over two turns ago.
    fn now(&mut self) -> Option<u64> {
        if let Some(number) = self.told.try_iter().last() {
            self.last = Some((Instant::now(), number));
        }
        let (at, number) = self.last?;
        (at.elapsed() <= 2 * USED_EVERY).then_some(number)
    }
}

impl Drop for WorkloadMemory {
    fn drop(&mut self) {
        reap(&mut self.client);
    }
}

/// The number that is the next line of `printed`; `None` at its end and for a line that is anything else, of which no more is read than a
/// number can have.
fn next_number(printed: &mut impl BufRead) -> Option<u64> {
    let mut line = Vec::new();
    printed.take(21).read_until(b'\n', &mut line).ok()?;
    let digits = line.strip_suffix(b"\n")?;
    let is_number = !digits.is_empty() && digits.iter().all(u8::is_ascii_digit);
    is_number
        .then(|| std::str::from_utf8(digits).ok()?.parse().ok())
        .flatten()
}

/// How the workload's `container exec` client ended, as far as the host saw it.
#[derive(Debug, Default)]
struct Watched {
    /// The client's status, when it could be read.
    status: Option<ExitStatus>,
    /// The host ended the run for its timeout.
    timed_out: bool,
    /// Who made the host end the run, when someone did.
    stopped: Option<Stop>,
    /// Why the client's end does not say how the command ended, when it does not.
    lost: Option<String>,
}

/// Waits for the workload's client, enforcing the timeout and the disk ceiling: past either the guest's
/// `work` is killed, and a client that does not end within [`KILL_GRACE`] of that, or of the VM being
/// gone, is abandoned. `started` is called once, first. Always returns, within the timeout plus the kill's
/// deadline and the grace.
fn watch(
    child: &mut Child,
    name: &str,
    timeout: Duration,
    disk: &DiskWatch,
    caller: &dyn Caller,
) -> Watched {
    // Read before the call, whose time counts against the timeout and does not extend it.
    let released = Instant::now();
    let mut told = caller.started();
    let mut timed_out = false;
    let mut stopped = None;
    let mut ending: Option<Instant> = None;
    // A run shorter than this asks for nothing.
    let mut say_at = released + USED_EVERY;
    let mut memory: Option<WorkloadMemory> = None;
    let mut asked = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                // The command's own death by a signal arrives as an exit code: a client that dies by
                // one was killed on the host.
                let lost = status
                    .signal()
                    .map(|n| format!("the workload's `container exec` was ended by signal {n}"));
                return Watched {
                    status: Some(status),
                    timed_out,
                    stopped,
                    lost,
                };
            }
            Ok(None) => {}
            Err(e) => {
                reap(child);
                return Watched {
                    status: None,
                    timed_out,
                    stopped,
                    lost: Some(format!("waiting for the workload: {e}")),
                };
            }
        }
        told = told || caller.started();
        if Instant::now() >= say_at {
            say_at = Instant::now() + USED_EVERY;
            if !std::mem::replace(&mut asked, true) {
                memory = WorkloadMemory::ask(name);
            }
            if let Ok(host) = disk.vm.footprint() {
                let memory = memory.as_mut().and_then(WorkloadMemory::now);
                caller.uses(Used { memory, host });
            }
        }
        if ending.is_none() {
            stopped = caller.stop();
        }
        match ending {
            // The clock is read before the VM: a deadline that has passed is a timeout, whatever else
            // went away by the time the host looked.
            None if released.elapsed() >= timeout
                || (disk.exceeded() && !disk.vm_gone())
                || stopped.is_some() =>
            {
                timed_out = released.elapsed() >= timeout;
                // A failed kill is not fatal here: the exec stays unfinished, the grace below
                // abandons it, and the stop, which is asked for again, ends the guest.
                let _ = ctl(&kill_invocation(name), Duration::from_secs(10));
                ending = Some(Instant::now());
            }
            None if disk.vm_gone() => ending = Some(Instant::now()),
            Some(at) if at.elapsed() >= KILL_GRACE => {
                reap(child);
                return Watched {
                    status: child.wait().ok(),
                    timed_out,
                    stopped,
                    lost: None,
                };
            }
            _ => {}
        }
        std::thread::sleep(POLL);
    }
}

/// The sentence for a run the host did not see to its end; `None` when it saw all of it. `lost` is what
/// went wrong while the command ran, `vm_gone` whether the VM ended before the host stopped it, and
/// `counters` why they could not be read, or not to the end. The run's `oom` and `pid_limit` come from the
/// counters alone, so without them the sentence says neither is excluded.
fn interruption(lost: Option<String>, vm_gone: bool, counters: Option<&str>) -> Option<String> {
    let mut why: Vec<String> = Vec::new();
    why.extend(lost);
    if vm_gone {
        why.push("the container's VM was gone before the host stopped it".to_owned());
    }
    if let Some(e) = counters {
        why.push(format!(
            "{e}, so an `oom` or a `pid_limit` could not be ruled out"
        ));
    }
    (!why.is_empty()).then(|| why.join("; "))
}

/// A container that is up, with the workload waiting at the gate: everything needed to let it go and to
/// see it to its end.
struct Gated<'a, 's> {
    run: &'a ResolvedRun,
    stage: &'a Stage,
    inv: &'a [Vec<String>],
    name: &'a str,
    /// When the container was started; the run's duration counts from here.
    started: Instant,
    /// The workload's `container exec` client.
    child: Child,
    vm: VmProcess,
    /// The clone's size before the workload.
    baseline: Usage,
    stopper: &'a mut Stopper<'s>,
}

impl Gated<'_, '_> {
    /// Opens the gate, follows the workload to its end, reads what it left and stops the container.
    ///
    /// Refuses only when the release says it never opened the gate, having found no process of the
    /// workload: the command then provably never ran. After any other end of the release it may have, so
    /// a step that fails becomes the report's `interruption`, and every later step still runs, each
    /// within its own deadline. A limit the host had observed by then stays in the report beside it.
    /// `caller` is told of the start once a release succeeded, and not when the command only may have started.
    fn release(mut self, caller: &dyn Caller) -> Result<RunReport, Refusal> {
        let cap = self.run.limits.output_bytes;
        let disk_limit = self.run.limits.disk_mib.saturating_mul(1 << 20);
        let dir = self.stage.dir();
        let out = capped_reader(self.child.stdout.take().expect("piped"), cap);
        let err = capped_reader(self.child.stderr.take().expect("piped"), cap);

        // The last moment at which nothing has run.
        if let Some(who) = caller.stop() {
            reap(&mut self.child);
            return Err(who.refusal());
        }
        let released = ctl(&self.inv[RELEASE], CONTROL_DEADLINE);
        let never_ran = released
            .as_ref()
            .is_ok_and(|d| d.status.code() == Some(NO_PROCESS_EXIT));
        let released = must_succeed("releasing the workload", released);
        if never_ran && let Err(r) = released {
            reap(&mut self.child);
            return Err(r);
        }
        let mut disk = DiskWatch::start(dir, disk_limit, self.baseline, self.vm);
        let watched = match released {
            // The host's clock starts when the workload may run, not when the VM booted.
            Ok(_) => watch(
                &mut self.child,
                self.name,
                Duration::from_millis(self.run.limits.timeout_ms),
                &disk,
                caller,
            ),
            // The gate may have opened all the same. Nothing watched the command, so it is not waited
            // for: the counters step kills whatever is in `work`.
            Err(r) => {
                reap(&mut self.child);
                Watched {
                    lost: Some(format!("{}; the command may have run", r.reason)),
                    ..Watched::default()
                }
            }
        };

        let counters = must_succeed(
            "reading the counters",
            ctl(&self.inv[COUNTERS], CONTROL_DEADLINE),
        )
        .map_err(|r| r.reason)
        .and_then(|d| parse_counters(&d.stdout));
        disk.settle(dir, disk_limit);
        let vm_gone = disk.vm_gone();
        let outlived = self.stopper.stop();
        let lost = match watched.stopped {
            // The end of its client is part of the stop, and says nothing more.
            Some(who) => Some(who.interruption()),
            None => watched.lost,
        };
        let (disk_peak, disk_limit_hit) = disk.finish(dir, disk_limit);
        let (stdout, out_cut) = collect(&out);
        let (stderr, err_cut) = collect(&err);
        let duration_ms = self.started.elapsed().as_millis() as u64;
        let (changed_files, files_cut) = self.stage.changed_files(cap);
        let read = counters.as_ref().ok();
        let unread = match &counters {
            Err(e) => Some(e.as_str()),
            Ok(c) if c.populated => Some(
                "processes of the run were left when the counters were read, although all had been killed",
            ),
            Ok(_) => None,
        };
        Ok(RunReport {
            observations: Observations {
                refused: false,
                timed_out: watched.timed_out,
                oom_killed: read.is_some_and(|c| c.oom_kill > 0),
                disk_limit_hit,
                pid_limit_hit: read.is_some_and(|c| c.pids_max > 0),
                interruption: interruption(lost, vm_gone, unread),
                outlived,
                exit_code: watched.status.and_then(|s| s.code()),
                signal: watched.status.and_then(|s| s.signal()),
            },
            outcome: RunOutcome {
                peak_mib: read.map(|c| c.memory_peak.div_ceil(1024 * 1024)),
                disk_peak_mib: Some(disk_peak.div_ceil(1 << 20)),
                duration_ms,
                queued_ms: 0,
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
                cut: Cut::of(out_cut, err_cut, files_cut),
                changed_files,
            },
        })
    }
}

impl Backend for ContainerBackend {
    type Stage = Stage;

    fn provenance(&self, stage: &Stage) -> Option<Provenance> {
        let found = stage.provenance()?;
        // Asked again after the run: a tag that now names another image says nothing of the one that ran.
        let before = self.digest.get().cloned().flatten();
        let digest = unchanged(before, || image_digest(&self.image));
        Some(Provenance {
            container_signed_by_apple: self.signed_by_apple.get().copied(),
            image: Some(ImageUsed {
                name: self.image.clone(),
                digest,
            }),
            ..found
        })
    }

    fn id(&self) -> BackendId {
        BackendId::AppleContainer
    }

    fn probe(&self) -> Result<(), Refusal> {
        ContainerBackend::check(&self.image, self.service)
    }

    fn enforced(&self, run: &ResolvedRun) -> Enforced {
        Enforced {
            memory: Strength::Hard,
            network: match run.network {
                NetworkProfile::Offline => NetworkEnforcement::Blocked,
                _ => NetworkEnforcement::Open,
            },
            filesystem: FilesystemEnforcement::Clone,
            pids: Strength::Hard,
            disk: match run.limits.disk {
                DiskMode::Hard => Strength::Hard,
                DiskMode::Soft => Strength::Soft,
            },
            tree: TreeEnforcement::Contained,
        }
    }

    fn run(
        &self,
        run: &ResolvedRun,
        stage: &Stage,
        caller: &dyn Caller,
    ) -> Result<RunReport, Refusal> {
        // `enforced` claims `disk: hard` from the spec; only an image-backed stage makes it true.
        if run.limits.disk == DiskMode::Hard && !stage.on_image() {
            return Err(Refusal::unkeyed(
                "a hard disk run needs a stage on a disk image, and this one is a plain directory"
                    .to_string(),
            ));
        }
        let id = stage
            .root()
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = container_name(&id);
        let inv = invocations(run, &name, stage.dir(), self.project.as_deref())?;
        self.run_invocations(run, stage, &name, &inv, caller)
    }
}

impl ContainerBackend {
    /// Carries out `inv`, the invocations of `run` in the container `name`. Every refusal comes before
    /// the gate opens, the one [`Gated::release`] can give included.
    fn run_invocations(
        &self,
        run: &ResolvedRun,
        stage: &Stage,
        name: &str,
        inv: &[Vec<String>],
        caller: &dyn Caller,
    ) -> Result<RunReport, Refusal> {
        // `container run` fetches an image that is not there, so it is looked for again; the rest is asked when it is gone, for why.
        if let Some(image) = &run.image
            && !has_image(image)?
        {
            ContainerBackend::check(image, self.service)?;
        }
        let disk_limit = run.limits.disk_mib.saturating_mul(1 << 20);
        let baseline = measure(stage.dir(), WALK_BUDGET);
        if !baseline.complete || baseline.bytes > disk_limit {
            return Err(disk_baseline_refusal(baseline, run.limits.disk_mib));
        }
        if let Some(who) = caller.stop() {
            return Err(who.refusal());
        }
        let container = installed_container().map_err(setup_refusal)?;
        self.signed_by_apple
            .get_or_init(|| container.signed_by_apple);
        let mut stopper = Stopper::new(name, stage);
        let ran = start_and_release(run, stage, name, inv, caller, baseline, &mut stopper);
        match (ran, stopper.stop()) {
            (Err(mut refusal), Some(why)) => {
                refusal.reason = format!("{}; {why}", refusal.reason);
                Err(refusal)
            }
            (ran, _) => ran,
        }
    }
}

/// Starts the container `name` for `run` and sees the run to its end.
fn start_and_release(
    run: &ResolvedRun,
    stage: &Stage,
    name: &str,
    inv: &[Vec<String>],
    caller: &dyn Caller,
    baseline: Usage,
    stopper: &mut Stopper,
) -> Result<RunReport, Refusal> {
    let started = Instant::now();
    start_run_container(ctl(&inv[START], CONTROL_DEADLINE))?;
    // Before anything runs: the process that holds the share is what counts the files the guest
    // unlinks while open. Not finding exactly one leaves the ceiling unenforceable: refuse.
    let vm = VmProcess::find(stage.dir()).map_err(|e| {
        Refusal::unkeyed(format!(
            "cannot identify the VM process that serves the run directory, so diskMiB cannot be \
                 enforced: {e}"
        ))
    })?;
    must_succeed("preparing the cgroups", ctl(&inv[SETUP], CONTROL_DEADLINE))?;

    let child = command_of(&inv[WORKLOAD])
        .map_err(setup_refusal)?
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Refusal::unkeyed(format!("could not start the workload: {e}")))?;
    let gated = Gated {
        run,
        stage,
        inv,
        name,
        started,
        child,
        vm,
        baseline,
        stopper,
    };
    gated.release(caller)
}

#[cfg(test)]
mod tests {
    fn failed(stderr: &str) -> Result<Done, String> {
        use std::os::unix::process::ExitStatusExt;
        Ok(Done {
            status: ExitStatus::from_raw(1 << 8),
            stdout: String::new(),
            stderr: stderr.to_string(),
        })
    }

    #[test]
    fn container_image_digest_is_kept_only_when_both_answers_are_the_same() {
        let one = || Some("one".to_owned());
        assert_eq!(unchanged(one(), one), one());
        assert_eq!(unchanged(one(), || Some("another".to_owned())), None);
        assert_eq!(unchanged(one(), || None), None);
        assert_eq!(unchanged(None, || panic!("nothing to compare with")), None);
    }

    #[test]
    fn container_image_digest_is_read_from_what_inspect_prints_and_nothing_else_is_taken_for_one() {
        let digest = format!("sha256:{}", "0a".repeat(32));
        let printed = |digest: &str| {
            serde_json::json!([{"configuration": {"descriptor": {"digest": digest}, "name": "x"}}])
                .to_string()
        };
        assert_eq!(digest_in(&printed(&digest)), Some(digest.clone()));
        for other in [
            String::new(),
            "not JSON".to_owned(),
            "[]".to_owned(),
            r#"[{"configuration":{}}]"#.to_owned(),
            printed("sha256:0a"),
            printed(&digest.to_uppercase()),
            printed(&format!("{digest} ")),
            printed(&digest)[..40].to_owned(),
        ] {
            assert_eq!(digest_in(&other), None, "{other}");
        }
    }

    #[test]
    fn container_does_not_inherit_its_own_settings_or_the_loaders() {
        for (name, kept_from) in [
            ("CONTAINER_HOST", true),
            ("DYLD_INSERT_LIBRARIES", true),
            ("HOME", false),
            ("HTTPS_PROXY", false),
            ("EXPLOSIVE_SANDBOX_CONTAINER_SERVICE", false),
        ] {
            assert_eq!(is_kept_from_container(name.as_ref()), kept_from, "{name}");
        }
    }

    /// Class: a container by whether it stops, for how many milliseconds it lives, and whether the host can end it.
    #[test]
    fn a_container_that_cannot_be_stopped_is_ended_by_the_host_after_the_deadline() {
        let ms = Duration::from_millis;
        let end = |stops: bool, up: u64, dies: bool| {
            let start = Instant::now();
            let killed = std::cell::Cell::new(false);
            let stop = |_| match stops {
                true => Ok(()),
                false => Err("why".to_owned()),
            };
            let is_up = || start.elapsed() < ms(up) && !(killed.get() && dies);
            let kill = || {
                assert!(start.elapsed() >= ms(300), "the VM was ended at once");
                killed.set(true);
                match dies {
                    true => Ok(()),
                    false => Err("not this one".to_owned()),
                }
            };
            let end = end_container(ms(300), &stop, &is_up, &kill);
            assert!(start.elapsed() < ms(3_000));
            (end.map(|e| (e.why, e.up)), killed.get())
        };
        assert_eq!(end(true, 60_000, true), (None, false));
        // Gone, or going in time: nothing to say.
        assert_eq!(end(false, 0, true), (None, false));
        assert_eq!(end(false, 150, true), (None, false));
        let (ended, _) = end(false, 60_000, true);
        let (why, up) = ended.unwrap();
        assert!(
            why.contains("ended by the host: why") && !up && !why.contains("may still run"),
            "{why}"
        );
        let (ended, _) = end(false, 60_000, false);
        let (why, up) = ended.unwrap();
        assert!(
            why.contains("may still run: why; not this one") && up,
            "{why}"
        );
    }

    /// The host ends no VM, and the container went on its own after the deadline: it is not said to run.
    #[test]
    fn a_vm_that_went_away_by_itself_is_not_said_to_run() {
        let end = end_by_host("why", &|| false, &|| Err("no VM".into()));
        assert!(!end.up);
        assert!(end.why.contains("gone all the same: why"), "{}", end.why);
    }

    #[test]
    fn a_stopped_system_under_refuse_names_the_key_that_allows_starting_it() {
        let r = stopped_refusal();
        assert_eq!(r.key.as_deref(), Some("containerService"), "{r:?}");
        assert!(r.reason.contains("containerService"), "{r:?}");
    }

    #[test]
    fn a_run_start_that_finds_no_default_kernel_names_setup() {
        let r = start_run_container(failed(
            "Error: default kernel not configured for architecture arm64",
        ))
        .unwrap_err();
        assert_eq!(r.key.as_deref(), Some("setup"), "{r:?}");
        assert!(!r.reason.contains("explosive-sandbox setup"), "{r:?}");
        let r = start_run_container(failed("something else")).unwrap_err();
        assert_eq!(r.key, None, "{r:?}");
    }

    #[test]
    fn any_other_failed_start_carries_the_commands_message() {
        let r = start_outcome(failed("apiserver did not answer")).unwrap_err();
        assert_eq!(r.key, None, "{r:?}");
        assert!(r.reason.contains("apiserver did not answer"), "{r:?}");
        let r = start_outcome(Err("no such file".into())).unwrap_err();
        assert!(r.reason.contains("no such file"), "{r:?}");
    }

    #[test]
    fn the_default_kernel_path_comes_from_the_password_database() {
        let p = default_kernel_path().expect("a home");
        let s = p.to_string_lossy();
        assert!(
            s.contains("com.apple.container/kernels/default.kernel-"),
            "{s}"
        );
    }

    use super::*;
    use crate::policy::ResolvedLimits;
    use std::path::PathBuf;

    fn run() -> ResolvedRun {
        ResolvedRun {
            argv: vec!["sh".into(), "-c".into(), "echo $A; exit 3".into()],
            project: None,
            files: BTreeMap::new(),
            cwd: None,
            env: BTreeMap::new(),
            backend: BackendId::AppleContainer,
            network: NetworkProfile::Offline,
            image: Some("alpine".into()),
            limits: ResolvedLimits {
                memory_mib: 256,
                timeout_ms: 3_000,
                output_bytes: 1 << 20,
                pids: 32,
                cpus: 2,
                disk_mib: 2048,
                disk: crate::spec::DiskMode::Soft,
            },
        }
    }

    fn build(r: &ResolvedRun) -> Vec<Vec<String>> {
        invocations(r, "es-run1", &PathBuf::from("/runs/run1/project"), None).unwrap()
    }

    fn refusal(r: &ResolvedRun, name: &str, clone: &str) -> String {
        invocations(r, name, Path::new(clone), None)
            .unwrap_err()
            .reason
    }

    fn has_pair(args: &[String], flag: &str, value: &str) -> bool {
        args.windows(2).any(|w| w[0] == flag && w[1] == value)
    }

    #[test]
    fn five_invocations_in_the_proved_order() {
        let v = build(&run());
        assert_eq!(v.len(), 5);
        for a in &v {
            assert_eq!(&a[..1], ["container"]);
        }
        assert_eq!(&v[START][1..3], ["run", "-d"]);
        assert_eq!(v[SETUP][1], "exec");
        assert_eq!(v[WORKLOAD][1], "exec");
        assert_eq!(v[RELEASE][1], "exec");
        assert_eq!(v[COUNTERS][1], "exec");
    }

    /// probe: net-none, cgroup-root; `run -d --rm --init … sleep`.
    #[test]
    fn start_is_a_detached_removable_init_container_with_no_network_and_headroom() {
        let start = &build(&run())[START];
        for flag in ["-d", "--rm", "--init"] {
            assert!(
                start.contains(&flag.to_string()),
                "{flag} missing: {start:?}"
            );
        }
        assert!(has_pair(start, "--network", "none"), "{start:?}");
        for label in [
            "com.orchard.sandbox=true",
            "com.orchard.sandbox.owner=explosive-sandbox",
            "com.orchard.sandbox.network=host-only",
        ] {
            assert!(has_pair(start, "--label", label), "{label}: {start:?}");
        }
        assert!(has_pair(start, "--memory", "384M"), "256 + 128: {start:?}");
        assert!(has_pair(start, "--name", "es-run1"));
        assert!(has_pair(start, "--cpus", "2"));
        assert_eq!(start[start.len() - 3..], ["alpine", "sleep", "63"]);
    }

    /// Class: a value the project wrote that reaches the host's `container` command line.
    #[test]
    fn the_projects_name_is_one_label_and_changes_no_other_argument() {
        let t = tempfile::tempdir().unwrap();
        let start = |name: &str| {
            let manifest = serde_json::json!({ "name": name }).to_string();
            std::fs::write(t.path().join("package.json"), manifest).unwrap();
            let spec = serde_json::json!({ "argv": ["true"], "project": t.path() });
            let spec = serde_json::from_value(spec).unwrap();
            let context = RunContext::mint(crate::state::Entry::Cli, Some(&spec), false);
            let label = project_label(&context);
            let clone = Path::new("/runs/run1/project");
            let inv = invocations(&run(), "es-run1", clone, Some(&label)).unwrap();
            inv[START].clone()
        };
        let named = start("my-project");
        assert!(has_pair(
            &named,
            "--label",
            "local.explosive-sandbox.project=my-project"
        ));
        assert!(has_pair(
            &named,
            "--label",
            "local.explosive-sandbox.memory-mib=256"
        ));
        let mut bare = named.clone();
        let at = bare
            .iter()
            .position(|a| a.ends_with("=my-project"))
            .unwrap();
        bare.drain(at - 1..=at);
        assert_eq!(bare, build(&run())[START]);
        for hostile in ["a=b", "a,b", "a b", "-a", "--volume", "a\n--rm"] {
            let mut got = start(hostile);
            assert_eq!(got[at], "local.explosive-sandbox.unnamed=unnamed-project");
            got.drain(at - 1..=at);
            assert_eq!(got, bare, "{hostile:?}");
        }
    }

    /// probe: mount-dir-only (a directory source), and the clone mounted read-write (Plan-001 Track 4).
    #[test]
    fn the_clone_is_mounted_read_write_at_work_and_nothing_else_is() {
        let start = &build(&run())[START];
        let mounts: Vec<_> = start.windows(2).filter(|w| w[0] == "--mount").collect();
        assert_eq!(mounts.len(), 1);
        assert_eq!(
            mounts[0][1],
            "type=bind,source=/runs/run1/project,target=/work"
        );
        assert!(!mounts[0][1].contains("readonly"));
    }

    /// probe: cgroup-child-pids — sup and work, the move out of `/` before `+memory +pids`, pids.max.
    #[test]
    fn setup_splits_the_cgroups_caps_work_and_makes_the_gate() {
        let setup = &build(&run())[SETUP];
        assert_eq!(setup[..4], ["container", "exec", "es-run1", "sh"]);
        assert!(!setup.contains(&"--user".to_string()), "setup runs as root");
        let script = &setup[setup.len() - 1];
        let order = [
            "mkdir sup work",
            "> sup/cgroup.procs",
            "echo '+pids +memory' > cgroup.subtree_control",
            "echo 64 > sup/pids.max",
            "echo 32 > work/pids.max",
            // probe: cgroup-root — memory.max is the byte count of the ceiling (256 MiB)
            "echo 268435456 > work/memory.max",
            "mkfifo -m 666 /run/es/gate",
        ];
        let mut at = 0;
        for piece in order {
            let found = script[at..]
                .find(piece)
                .unwrap_or_else(|| panic!("{piece:?} missing or out of order in {script}"));
            at += found + piece.len();
        }
        assert!(script.starts_with("set -e;"), "a failed step must be fatal");
    }

    #[test]
    fn work_gets_the_resolved_pid_and_memory_limits() {
        let mut r = run();
        r.limits.pids = 7;
        r.limits.memory_mib = 100;
        let setup = &build(&r)[SETUP];
        let script = &setup[setup.len() - 1];
        assert!(script.contains("echo 7 > work/pids.max"));
        assert!(script.contains(&format!("echo {} > work/memory.max", 100 * 1024 * 1024)));
        let start = &build(&r)[START];
        assert!(has_pair(start, "--memory", "228M"));
    }

    /// uid 1000, gated on the FIFO, refusing to run outside `work`.
    #[test]
    fn workload_runs_as_uid_1000_behind_a_gate_that_fails_closed() {
        let w = &build(&run())[WORKLOAD];
        assert!(has_pair(w, "--user", "1000:1000"), "{w:?}");
        assert!(has_pair(w, "--cwd", "/work"));
        let script_at = w.iter().position(|a| a == "-c").unwrap() + 1;
        let script = &w[script_at];
        assert!(script.starts_with("read _ < /run/es/gate || exit 124;"));
        assert!(script.contains("[ \"$(cat /proc/self/cgroup)\" = \"0::/work\" ] || exit 125;"));
        assert!(script.ends_with(" esac; exec \"$@\""), "{script}");
        // The command follows as arguments (`sh` is $0), never spliced into the script.
        assert_eq!(w[script_at + 1..], ["sh", "sh", "-c", "echo $A; exit 3"]);
        assert!(!script.contains("echo $A"));
    }

    /// The end of the wrapper, past the gate, under `shell` with `argv`: its exit code and stdout.
    fn hand_over(shell: &str, argv: &[&str]) -> (Option<i32>, String) {
        let script = workload_script();
        let end = &script[script.find("exit 125; ").unwrap() + "exit 125; ".len()..];
        let out = Command::new(shell)
            .args(["-c", end, "sh"])
            .args(argv)
            .output()
            .unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap())
    }

    /// The image's own `sh` runs the wrapper: dash in Debian images, whose `exec` takes no `--`.
    #[test]
    fn workload_command_runs_under_dash_and_bash() {
        for shell in ["/bin/dash", "/bin/bash"] {
            let got = hand_over(shell, &["echo", "a  b"]);
            assert_eq!(got, (Some(0), "a  b\n".into()), "{shell}");
        }
    }

    /// `exec` would take such a name as an option, and a run that executed nothing would read as `ok`.
    #[test]
    fn workload_command_named_like_an_option_is_not_found() {
        for shell in ["/bin/dash", "/bin/bash"] {
            for argv in [&["--"][..], &["-a", "x"], &["-c"], &["--", "echo", "hi"]] {
                let got = hand_over(shell, argv);
                assert_eq!(got, (Some(127), String::new()), "{shell} {argv:?}");
            }
        }
    }

    #[test]
    fn workload_cwd_is_under_work_and_env_overrides_the_home_defaults() {
        let mut r = run();
        r.cwd = Some("sub/dir".into());
        r.env = BTreeMap::from([("A".into(), "1".into()), ("HOME".into(), "/x".into())]);
        let w = &build(&r)[WORKLOAD];
        assert!(has_pair(w, "--cwd", "/work/sub/dir"));
        for e in ["A=1", "HOME=/x", "TMPDIR=/tmp"] {
            assert!(has_pair(w, "--env", e), "{e} missing: {w:?}");
        }
        assert!(
            !has_pair(w, "--env", "HOME=/tmp"),
            "the default was not replaced"
        );
    }

    /// Every uid-1000 pid into `work`, then the gate opens, in that order.
    #[test]
    fn release_moves_every_uid_1000_process_into_work_then_opens_the_gate() {
        let rel = &build(&run())[RELEASE];
        assert!(!rel.contains(&"--user".to_string()), "release runs as root");
        let script = &rel[rel.len() - 1];
        let moved = script
            .find("= 1000 ] && echo ${d#/proc/} > work/cgroup.procs")
            .unwrap();
        let opened = script.find("echo go > /run/es/gate").unwrap();
        assert!(moved < opened, "{script}");
    }

    /// probe: cgroup-root, oom-kill, cgroup-child-pids — the files the verdict reads.
    #[test]
    fn counters_print_each_work_file_under_a_marker_as_root() {
        let c = &build(&run())[COUNTERS];
        assert!(!c.contains(&"--user".to_string()), "the reader is root");
        let script = &c[c.len() - 1];
        for f in ["memory.peak", "memory.events", "pids.peak", "pids.events"] {
            assert!(script.contains(f), "{f} missing: {script}");
        }
        assert!(script.contains("/sys/fs/cgroup/work/$f"));
        assert!(script.contains("echo \"== $f\""));
    }

    /// Track 7 follow-up, finding 1: the kill and the wait for an empty cgroup come before any read.
    #[test]
    fn counters_kill_work_and_wait_for_it_to_empty_before_reading() {
        let c = &build(&run())[COUNTERS];
        let script = &c[c.len() - 1];
        let kill = script.find("echo 1 > cgroup.kill").expect("kills");
        let wait = script.find("populated 0").expect("waits");
        let read = script.find("cat /sys/fs/cgroup/work/$f").expect("reads");
        assert!(kill < wait && wait < read, "{script}");
        assert!(
            script.contains("echo '== populated'; break"),
            "a cgroup that never empties is announced, and read: {script}"
        );
    }

    /// Track 7 follow-up, finding 2a (probe: rootfs-readonly).
    #[test]
    fn the_guest_rootfs_is_read_only_with_a_tmpfs_tmp() {
        let start = &build(&run())[START];
        assert!(start.contains(&"--read-only".to_string()), "{start:?}");
        assert!(has_pair(start, "--tmpfs", "/tmp"), "{start:?}");
        assert!(has_pair(start, "--tmpfs", "/run/es"), "{start:?}");
    }

    #[test]
    fn a_run_the_backend_cannot_enforce_is_refused() {
        let mut r = run();
        r.network = NetworkProfile::NetClient;
        assert!(refusal(&r, "n", "/c").contains("offline"));

        let mut r = run();
        r.backend = BackendId::MacosNative;
        assert!(refusal(&r, "n", "/c").contains("apple-container"));

        let mut r = run();
        r.image = None;
        assert!(refusal(&r, "n", "/c").contains("image"));

        let mut r = run();
        r.cwd = Some("../up".into());
        assert!(refusal(&r, "n", "/c").contains("cwd"));
        r.cwd = Some("/abs".into());
        assert!(refusal(&r, "n", "/c").contains("cwd"));

        let mut r = run();
        r.env = BTreeMap::from([("A=B".into(), "x".into())]);
        assert!(refusal(&r, "n", "/c").contains("environment name"));
    }

    #[test]
    fn a_name_or_clone_path_that_could_inject_an_option_is_refused() {
        let r = run();
        for bad in ["", "a b", "a;b", "a/b", "a,b"] {
            assert!(refusal(&r, bad, "/c").contains("container name"), "{bad:?}");
        }
        assert!(refusal(&r, "n", "/runs/a,readonly/project").contains("comma"));
    }

    #[test]
    fn release_waits_for_a_workload_process_and_fails_closed_without_one() {
        let script = release_script();
        let wait = script.find("sleep 0.1").expect("retries");
        let fail = script.find("[ $n -gt 0 ] || {").expect("fails closed");
        let open = script.find("echo go > /run/es/gate").unwrap();
        assert!(wait < fail && fail < open, "{script}");
        assert!(script.contains("-lt 50"), "5 s of 0.1 s rounds: {script}");
    }

    /// The release script itself, under `sh`, in a guest made of a directory: `proc` lists the processes
    /// and `gate` stands for the FIFO. Returns its exit code and whether the gate was opened.
    fn release_in(processes: &[&str], gate: &str) -> (Option<i32>, bool) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().to_str().unwrap();
        std::fs::create_dir_all(t.path().join("cgroup/work")).unwrap();
        for p in processes {
            std::fs::create_dir_all(t.path().join("proc").join(p)).unwrap();
        }
        let script = release_script()
            .replace("/sys/fs/cgroup", &format!("{root}/cgroup"))
            .replace("/proc/", &format!("{root}/proc/"))
            .replace(GATE, &format!("{root}/{gate}"))
            .replace("-lt 50", "-lt 2");
        let out = Command::new("/bin/sh")
            .args([
                "-c",
                &format!("stat() {{ [ -e \"$3\" ] && echo 1000; }}; {script}"),
            ])
            .output()
            .unwrap();
        (out.status.code(), t.path().join(gate).exists())
    }

    /// The exit code that turns a run into `refused` comes only from the path that never opens the gate.
    #[test]
    fn only_a_release_that_found_no_process_ends_with_its_own_code() {
        assert_eq!(release_in(&[], "gate"), (Some(NO_PROCESS_EXIT), false));
        assert_eq!(release_in(&["12"], "gate"), (Some(0), true));
        // The gate cannot be written: any other failure keeps another code.
        let (code, opened) = release_in(&["12"], "missing/gate");
        assert!(!opened);
        assert!(
            !matches!(code, None | Some(0 | NO_PROCESS_EXIT)),
            "{code:?}"
        );
    }

    #[test]
    fn kill_and_stop_target_the_named_container() {
        let k = kill_invocation("es-x");
        assert_eq!(&k[..3], ["container", "exec", "es-x"]);
        assert!(k[5].contains("echo 1 > /sys/fs/cgroup/work/cgroup.kill"));
        assert_eq!(
            stop_invocation("es-x"),
            ["container", "stop", "--time", "2", "es-x"]
        );
    }

    #[test]
    fn counters_parse_the_values_the_verdict_reads() {
        let out = "== memory.peak\n536870912\n== memory.events\nlow 0\nhigh 0\nmax 9\noom 1\noom_kill 1\n\
== pids.peak\n32\n== pids.events\nmax 93\n";
        assert_eq!(
            parse_counters(out).unwrap(),
            Counters {
                memory_peak: 536_870_912,
                oom_kill: 1,
                pids_max: 93,
                populated: false,
            }
        );
        let quiet = "== memory.peak\n1\n== memory.events\noom_kill 0\n== pids.peak\n1\n== pids.events\nmax 0\n";
        let c = parse_counters(quiet).unwrap();
        assert_eq!((c.oom_kill, c.pids_max), (0, 0));
    }

    /// The counters script itself, under `sh`, over a directory that stands for `work`.
    fn counters_in(populated: u8) -> Done {
        let t = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "cgroup.events",
                format!("populated {populated}\nfrozen 0\n"),
            ),
            ("memory.peak", "1048576\n".into()),
            ("memory.events", "oom 1\noom_kill 1\n".into()),
            ("pids.peak", "3\n".into()),
            ("pids.events", "max 7\n".into()),
        ] {
            std::fs::write(t.path().join(file), text).unwrap();
        }
        let script = counters_script()
            .replace("/sys/fs/cgroup/work", t.path().to_str().unwrap())
            .replace("-le 50", "-le 2");
        ctl(
            &["/bin/sh".into(), "-c".into(), script],
            Duration::from_secs(10),
        )
        .unwrap()
    }

    /// The counts only grow, so what was counted before the wait ran out stands, and the output says
    /// that processes were left.
    #[test]
    fn the_counters_are_read_even_when_work_does_not_empty() {
        for (populated, left) in [(0, false), (1, true)] {
            let done = counters_in(populated);
            assert!(done.status.success(), "{done:?}");
            let c = parse_counters(&done.stdout).unwrap();
            assert_eq!((c.memory_peak, c.oom_kill, c.pids_max), (1 << 20, 1, 7));
            assert_eq!(c.populated, left, "{done:?}");
        }
    }

    /// The deadline had passed when the host next looked: the VM being gone as well does not hide it.
    #[test]
    fn a_deadline_already_passed_is_a_timeout_even_with_the_vm_gone() {
        let t = tempfile::tempdir().unwrap();
        let mut dead = Command::new("/usr/bin/true").spawn().unwrap();
        let pid = dead.id() as libc::c_int;
        dead.wait().unwrap();
        let disk = DiskWatch::start(
            t.path(),
            1 << 30,
            measure(t.path(), WALK_BUDGET),
            VmProcess::of_pid(pid, t.path()),
        );
        let since = Instant::now();
        while !disk.vm_gone() {
            assert!(since.elapsed() < Duration::from_secs(10));
            std::thread::sleep(POLL);
        }
        for (timeout, timed_out) in [(Duration::ZERO, true), (Duration::from_secs(60), false)] {
            let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
            let w = watch(&mut child, "es-no-such-container", timeout, &disk, &|| ());
            assert_eq!(w.timed_out, timed_out, "{w:?}");
        }
    }

    #[test]
    fn a_missing_counter_is_an_error_never_a_zero() {
        assert!(parse_counters("").unwrap_err().contains("memory.peak"));
        let no_oom =
            "== memory.peak\n1\n== memory.events\nlow 0\n== pids.peak\n1\n== pids.events\nmax 0\n";
        assert!(parse_counters(no_oom).unwrap_err().contains("oom_kill"));
        let junk = "== memory.peak\ncat: no such file\n";
        assert!(parse_counters(junk).is_err());
    }

    #[test]
    fn the_image_must_be_listed_by_name_and_tag() {
        let ls = "alpine:latest\nnode:alpine\n";
        assert!(image_listed(ls, "alpine"));
        assert!(image_listed(ls, "alpine:latest"));
        assert!(image_listed(ls, "docker.io/library/alpine"));
        assert!(image_listed(ls, "node:alpine"));
        assert!(!image_listed(ls, "alpine:3.20"));
        assert!(!image_listed(ls, "node"));
        assert!(!image_listed(ls, "alpine@sha256:abc"));
        assert!(!image_listed("", "alpine"));
    }

    #[test]
    fn the_verdict_claims_what_the_arrangement_enforces() {
        let e = ContainerBackend::new("alpine").enforced(&run());
        assert_eq!(e.memory, Strength::Hard);
        assert_eq!(e.pids, Strength::Hard);
        assert_eq!(e.disk, Strength::Soft);
        assert_eq!(e.network, NetworkEnforcement::Blocked);
        assert_eq!(e.filesystem, FilesystemEnforcement::Clone);
        assert_eq!(e.tree, TreeEnforcement::Contained);
    }

    const BIG: WalkBudget = WalkBudget {
        entries: 10_000,
        time: Duration::from_secs(5),
        depth: 64,
    };

    fn write_bytes(path: &Path, len: usize) {
        std::fs::write(path, vec![7u8; len]).unwrap();
    }

    #[test]
    fn the_walk_counts_allocated_size_not_apparent_size() {
        let d = tempfile::tempdir().unwrap();
        write_bytes(&d.path().join("real"), 1 << 20);
        let sparse = std::fs::File::create(d.path().join("sparse")).unwrap();
        sparse.set_len(10 << 30).unwrap();
        let u = measure(d.path(), BIG);
        assert!(u.complete);
        assert!(
            (1 << 20..4 << 20).contains(&u.bytes),
            "1 MiB real plus a 10 GiB hole measured {} bytes",
            u.bytes
        );
    }

    #[test]
    fn the_walk_follows_no_symlink() {
        let host = tempfile::tempdir().unwrap();
        write_bytes(&host.path().join("big"), 8 << 20);
        std::fs::create_dir(host.path().join("bigdir")).unwrap();
        write_bytes(&host.path().join("bigdir/f"), 8 << 20);
        let d = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(host.path().join("big"), d.path().join("file-link")).unwrap();
        std::os::unix::fs::symlink(host.path().join("bigdir"), d.path().join("dir-link")).unwrap();
        let u = measure(d.path(), BIG);
        assert!(u.complete);
        assert!(
            u.bytes < 1 << 20,
            "a followed link would add 16 MiB: {}",
            u.bytes
        );
    }

    #[test]
    fn a_hard_linked_file_counts_once() {
        let d = tempfile::tempdir().unwrap();
        write_bytes(&d.path().join("a"), 4 << 20);
        let one = measure(d.path(), BIG).bytes;
        std::fs::hard_link(d.path().join("a"), d.path().join("b")).unwrap();
        std::fs::hard_link(d.path().join("a"), d.path().join("c")).unwrap();
        assert_eq!(measure(d.path(), BIG).bytes, one);
    }

    #[test]
    fn an_unreadable_directory_makes_the_walk_incomplete() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let hidden = d.path().join("hidden");
        std::fs::create_dir(&hidden).unwrap();
        write_bytes(&hidden.join("f"), 1 << 20);
        std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o000)).unwrap();
        let u = measure(d.path(), BIG);
        std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!u.complete);
    }

    #[test]
    fn a_spent_budget_makes_the_walk_incomplete() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..50 {
            std::fs::write(d.path().join(format!("f{i}")), "x").unwrap();
        }
        let few = WalkBudget { entries: 10, ..BIG };
        assert!(!measure(d.path(), few).complete);
        let none = WalkBudget {
            time: Duration::ZERO,
            ..BIG
        };
        assert!(!measure(d.path(), none).complete);
        let mut deep = d.path().to_owned();
        for _ in 0..5 {
            deep = deep.join("d");
        }
        std::fs::create_dir_all(&deep).unwrap();
        assert!(!measure(d.path(), WalkBudget { depth: 3, ..BIG }).complete);
        assert!(measure(d.path(), BIG).complete);
    }

    #[test]
    fn a_missing_directory_is_incomplete_not_empty() {
        let d = tempfile::tempdir().unwrap();
        let u = measure(&d.path().join("gone"), BIG);
        assert!(!u.complete);
    }

    #[test]
    fn an_unmeasurable_or_oversized_baseline_is_refused_naming_disk_mib() {
        let big = Usage {
            bytes: 300 << 20,
            complete: true,
        };
        let r = disk_baseline_refusal(big, 128);
        assert_eq!(r.key.as_deref(), Some("diskMiB"));
        assert!(r.reason.contains("300 MiB"), "{}", r.reason);
        let part = Usage {
            bytes: 5 << 20,
            complete: false,
        };
        assert_eq!(
            disk_baseline_refusal(part, 128).key.as_deref(),
            Some("diskMiB")
        );
    }

    const MIB: u64 = 1 << 20;

    /// What a [`Pace`] with a ceiling of 100 MiB says at each poll. A poll is what the kernel answers,
    /// the count and the free MiB, 100 ms after the last one; each walk takes `took` and measures 60 MiB.
    fn polls(took: Duration, polls: &[Result<(u64, u64), ProcError>]) -> Vec<bool> {
        let mut pace = Pace::new(100 * MIB);
        let mut now = Instant::now();
        let mut said = Vec::new();
        for p in polls {
            let reading = p.clone().map(|(written, free)| Reading {
                written,
                free: free * MIB,
            });
            let due = pace.due(now, reading);
            if due {
                now += took;
                pace.walked(now, took, 60 * MIB);
            }
            said.push(due);
            now += DISK_POLL;
        }
        said
    }

    const QUICK: Duration = Duration::from_millis(1);

    #[test]
    fn a_count_that_stands_still_makes_no_walk_due() {
        assert_eq!(polls(QUICK, &vec![Ok((7, 500)); 3]), [true, false, false]);
        // A process that has written nothing yet is a count like another.
        assert_eq!(polls(QUICK, &vec![Ok((0, 500)); 2]), [true, false]);
    }

    /// One byte is enough: the count does not say how much space was taken. However long a walk takes,
    /// the next is not put off.
    #[test]
    fn a_count_that_moved_at_all_makes_a_walk_due_at_the_next_poll() {
        let counts = [7, 8, 8, 9, 10, 10].map(|n| Ok((n, 500)));
        for took in [QUICK, Duration::from_secs(2)] {
            assert_eq!(
                polls(took, &counts),
                [true, true, false, true, true, false],
                "{took:?}"
            );
        }
    }

    #[test]
    fn a_count_that_goes_backwards_or_is_the_largest_there_is_is_only_another_count() {
        let counts = [u64::MAX, u64::MAX, 3, 3, u64::MAX].map(|n| Ok((n, 500)));
        assert_eq!(polls(QUICK, &counts), [true, false, true, false, true]);
    }

    /// 60 of 100 MiB are used: the 40 left may go before the count says anything.
    #[test]
    fn free_space_that_fell_by_more_than_what_is_left_makes_a_walk_due() {
        let free = [500, 480, 460, 459, 459].map(|mib| Ok((7, mib)));
        assert_eq!(polls(QUICK, &free), [true, false, false, true, false]);
        // At once, when it goes at once.
        let free = [500, 100, 100].map(|mib| Ok((7, mib)));
        assert_eq!(polls(QUICK, &free), [true, true, false]);
    }

    /// Another program gives back what the run takes: the level hardly changes, and its moves add up.
    #[test]
    fn free_space_that_came_and_went_counts_every_move() {
        let free = [500, 515, 500, 515, 500].map(|mib| Ok((7, mib)));
        assert_eq!(polls(QUICK, &free), [true, false, false, true, false]);
    }

    /// The moves add up to more than a `u64` holds, and a run over its ceiling has nothing left.
    #[test]
    fn moves_of_free_space_do_not_overflow() {
        let mut pace = Pace::new(100);
        let now = Instant::now();
        let read = |free| Ok(Reading { written: 7, free });
        assert!(pace.due(now, read(0)));
        pace.walked(now, QUICK, u64::MAX);
        assert!(pace.due(now, read(u64::MAX)));
        assert!(pace.due(now, read(0)));
    }

    #[test]
    fn a_run_in_which_nothing_moves_and_a_walk_is_quick_is_walked_every_ten_seconds() {
        let said = polls(QUICK, &vec![Ok((7, 500)); 250]);
        let walks: Vec<_> = (0..250).filter(|i| said[*i]).collect();
        assert_eq!(walks, [0, 100, 200]);
    }

    /// Twenty times a walk of two seconds is more than ten seconds.
    #[test]
    fn the_wait_of_a_still_run_grows_with_the_walk() {
        let said = polls(Duration::from_secs(2), &vec![Ok((7, 500)); 450]);
        let walks: Vec<_> = (0..450).filter(|i| said[*i]).collect();
        assert_eq!(walks, [0, 400]);
    }

    /// The answer that comes back does not say what was missed: it walks once more, and the next need not.
    #[test]
    fn a_poll_without_an_answer_walks_and_so_does_the_next_answer() {
        let (ok, none) = (Ok((7, 500)), Err(ProcError::Failed("no answer".into())));
        assert_eq!(
            polls(
                QUICK,
                &[ok.clone(), ok.clone(), none.clone(), ok.clone(), ok.clone()]
            ),
            [true, false, true, true, false]
        );
        assert_eq!(
            polls(QUICK, &[none.clone(), ok.clone(), ok]),
            [true, true, false]
        );
        assert_eq!(polls(QUICK, &vec![none; 5]), [true; 5]);
    }

    #[test]
    fn a_vm_that_is_gone_makes_the_walk_due_that_tells_it() {
        let polled = [Ok((7, 500)), Ok((7, 500)), Err(ProcError::Gone)];
        assert_eq!(polls(QUICK, &polled), [true, false, true]);
    }

    #[test]
    fn an_incomplete_or_oversized_walk_marks_the_run_over() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        let shared = || DiskShared {
            peak: AtomicU64::new(0),
            over: AtomicBool::new(false),
            vm_gone: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        };
        let s = shared();
        record(
            &s,
            Usage {
                bytes: 100,
                complete: true,
            },
            100,
        );
        assert!(!s.over.load(Ordering::Relaxed));
        record(
            &s,
            Usage {
                bytes: 101,
                complete: true,
            },
            100,
        );
        assert!(s.over.load(Ordering::Relaxed));
        assert_eq!(s.peak.load(Ordering::Relaxed), 101);
        let s = shared();
        record(
            &s,
            Usage {
                bytes: 1,
                complete: false,
            },
            100,
        );
        assert!(s.over.load(Ordering::Relaxed));
    }
}

/// The container column of the acceptance table, against a real `container` and a local `alpine`
/// image. Skipped, not failed, when either is missing: `cargo test --features integration`, one
/// thread, because a run boots a VM and the memory bomb fills one.
#[cfg(all(test, feature = "integration"))]
mod acceptance {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::policy::ResolvedLimits;
    use crate::verdict::{Verdict, VerdictKind};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn available() -> bool {
        has_image("alpine")
    }

    fn has_image(image: &str) -> bool {
        let ok = ContainerBackend::check(image, ContainerService::Refuse).is_ok();
        if !ok {
            eprintln!("skipped: `container` is not running or has no local {image} image");
        }
        ok
    }

    fn spec(
        argv: &[&str],
        project: Option<PathBuf>,
        memory_mib: u64,
        timeout_ms: u64,
    ) -> ResolvedRun {
        ResolvedRun {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            project,
            files: BTreeMap::new(),
            cwd: None,
            env: BTreeMap::new(),
            backend: BackendId::AppleContainer,
            network: NetworkProfile::Offline,
            image: Some("alpine".into()),
            limits: ResolvedLimits {
                memory_mib,
                timeout_ms,
                output_bytes: 65536,
                pids: 32,
                cpus: 2,
                disk_mib: 2048,
                disk: crate::spec::DiskMode::Soft,
            },
        }
    }

    /// A unique run id per call, so no two runs share a container name.
    fn unique(label: &str) -> String {
        format!(
            "t{}-{}-{label}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        )
    }

    /// Held whole by a run that samples the free space of the volume, and shared by every other: these write too, some 300 MiB each.
    static VOLUME: std::sync::RwLock<()> = std::sync::RwLock::new(());

    /// Runs `run` in a fresh stage under `work`, masks applied, and builds its verdict.
    fn go(work: &Path, run: &ResolvedRun, label: &str, masks: &[String]) -> Verdict {
        let _shared = VOLUME.read().unwrap_or_else(|e| e.into_inner());
        go_unshared(work, run, label, masks)
    }

    /// [`go`] for who holds [`VOLUME`].
    fn go_unshared(work: &Path, run: &ResolvedRun, label: &str, masks: &[String]) -> Verdict {
        let id = unique(label);
        MINE.with(|m| m.borrow_mut().push(format!("es-{id}")));
        let stage = Stage::create_masked(
            work,
            &id,
            run.project.as_deref(),
            &run.files,
            run.cwd.as_deref(),
            masks,
        )
        .unwrap();
        let backend = ContainerBackend::new("alpine");
        let report = backend.run(run, &stage, &|| ()).unwrap();
        Verdict::finished(
            &report.observations,
            BackendId::AppleContainer,
            backend.enforced(run),
            report.outcome,
        )
    }

    fn digest(dir: &Path) -> String {
        let out = Command::new("sh")
            .arg("-c")
            .arg("find . -type f -print0 | sort -z | xargs -0 shasum -a 256")
            .current_dir(dir)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    }

    /// A canonical temp directory holding the work root and a `project` with two files.
    fn rig() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let p = root.join("project");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("input.txt"), "do not touch").unwrap();
        std::fs::write(p.join(".env"), "SECRET=hunter2").unwrap();
        // The strictest modes a host user's project can have: the clone keeps them, and uid 1000 in the
        // guest must still write it.
        use std::os::unix::fs::PermissionsExt;
        for f in [p.join("input.txt"), p.join(".env")] {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
        let work = root.join("work");
        (t, work, p)
    }

    thread_local! {
        /// The containers this test's runs created; each test runs on its own thread.
        static MINE: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// No container this test created is left behind, in any state. Other tests' containers are
    /// not this test's business, so the suite also runs in parallel. `container` lists one whose VM was just killed for a
    /// moment more, so it is asked again for some seconds.
    fn no_containers_left() {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let out = ctl(
                &["container", "ls", "--all", "--quiet"].map(str::to_owned),
                Duration::from_secs(20),
            )
            .unwrap();
            let left: Vec<String> = MINE.with(|m| {
                m.borrow()
                    .iter()
                    .filter(|n| out.stdout.lines().any(|l| l.trim() == n.as_str()))
                    .cloned()
                    .collect()
            });
            if left.is_empty() {
                return;
            }
            assert!(Instant::now() < deadline, "containers left: {left:?}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    #[test]
    fn container_memory_bomb_is_oom_with_a_hard_ceiling() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let before = digest(&p);
        let run = spec(
            &["awk", "BEGIN{s=\"x\"; while(1){ s=s s } }"],
            Some(p.clone()),
            512,
            60_000,
        );
        let v = go(&work, &run, "bomb", &[]);
        assert_eq!(v.verdict, VerdictKind::Oom, "{v:?}");
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        let peak = v.peak_mib.unwrap();
        assert!(
            (480..=512).contains(&peak),
            "peak {peak} MiB against a 512 ceiling"
        );
        assert_eq!(digest(&p), before);
        no_containers_left();
    }

    /// A Debian image's `sh` is dash, not the busybox shell every other test here runs under.
    #[test]
    fn container_runs_an_image_whose_sh_is_dash() {
        if !has_image("debian:trixie-slim") {
            return;
        }
        let (_t, work, p) = rig();
        let mut r = spec(&["cat", "input.txt"], Some(p), 256, 30_000);
        r.image = Some("debian:trixie-slim".into());
        let v = go(&work, &r, "dash", &[]);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert_eq!(v.stdout, "do not touch");
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        no_containers_left();
    }

    /// On alpine's shell `exec --` alone succeeds, so without the guard this run would be `ok`.
    #[test]
    fn container_a_command_named_like_an_option_is_never_ok() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        for argv in [&["--"][..], &["-a", "x"]] {
            let r = spec(argv, Some(p.clone()), 256, 30_000);
            let v = go(&work, &r, "dashed", &[]);
            assert_eq!(v.verdict, VerdictKind::ExitNonzero, "{argv:?} {v:?}");
            assert_eq!(v.exit_code, Some(127), "{argv:?}");
            assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        }
        no_containers_left();
    }

    #[test]
    fn container_infinite_loop_times_out_from_the_host() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let before = digest(&p);
        let run = spec(
            &["sh", "-c", "while :; do :; done"],
            Some(p.clone()),
            512,
            3_000,
        );
        // The wait for a run that samples the volume is not of this one.
        let _shared = VOLUME.read().unwrap_or_else(|e| e.into_inner());
        let t0 = Instant::now();
        let v = go_unshared(&work, &run, "loop", &[]);
        assert_eq!(v.verdict, VerdictKind::Timeout, "{v:?}");
        // The wall bound covers VM start and stop as well as the 3 s timeout; a parallel suite boots
        // a dozen VMs at once and took 10.008 s here, so the bound is loose and the verdict is the proof.
        assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", t0.elapsed());
        assert!(v.duration_ms >= 3_000, "{v:?}");
        assert_eq!(digest(&p), before);
        no_containers_left();
    }

    #[test]
    fn container_fork_bomb_is_pid_limit_though_it_exits_zero() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let run = spec(&["sh", "-c", "f() { f | f & }; f"], Some(p), 512, 20_000);
        let v = go(&work, &run, "fork", &[]);
        assert_eq!(v.verdict, VerdictKind::PidLimit, "{v:?}");
        assert_eq!(
            v.exit_code,
            Some(0),
            "the bomb's shell exits cleanly: {v:?}"
        );
        let e = v.enforced.unwrap();
        assert_eq!(
            (e.pids, e.tree),
            (Strength::Hard, TreeEnforcement::Contained)
        );
        no_containers_left();
    }

    #[test]
    fn container_offline_reaches_nothing_outside() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let script = "wget -T 3 -q -O /dev/null http://1.1.1.1/; w=$?; \
nc -w 3 1.1.1.1 80 </dev/null; n=$?; echo wget=$w nc=$n; \
[ $w -ne 0 ] && [ $n -ne 0 ] && exit 7; exit 0";
        let run = spec(&["sh", "-c", script], Some(p), 512, 30_000);
        let v = go(&work, &run, "net", &[]);
        assert_eq!(v.verdict, VerdictKind::ExitNonzero, "{v:?}");
        assert_eq!(v.exit_code, Some(7), "{v:?}");
        assert_eq!(v.enforced.unwrap().network, NetworkEnforcement::Blocked);
        no_containers_left();
    }

    #[test]
    fn container_writes_land_in_the_clone_and_the_original_is_untouched() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let before = digest(&p);
        let run = spec(
            &[
                "sh",
                "-c",
                "echo changed > input.txt; echo new > made.txt; echo done",
            ],
            Some(p.clone()),
            512,
            30_000,
        );
        let v = go(&work, &run, "write", &[]);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert_eq!(v.stdout.trim(), "done");
        let paths: Vec<_> = v.changed_files.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["input.txt", "made.txt"], "stderr: {}", v.stderr);
        assert_eq!(digest(&p), before);
        no_containers_left();
    }

    /// The stage's own empty `project/` is created 0700 by the host user.
    #[test]
    fn container_writes_in_an_empty_stage_directory() {
        if !available() {
            return;
        }
        let (_t, work, _p) = rig();
        let run = spec(&["sh", "-c", "id -u; echo x > out.txt"], None, 512, 30_000);
        let v = go(&work, &run, "empty", &[]);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert_eq!(v.stdout.trim(), "1000");
        let paths: Vec<_> = v.changed_files.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["out.txt"], "stderr: {}", v.stderr);
        no_containers_left();
    }

    #[test]
    fn container_a_masked_file_is_absent_inside() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let run = spec(
            &["sh", "-c", "cat .env; echo rc=$?; ls -A"],
            Some(p.clone()),
            512,
            30_000,
        );
        let v = go(&work, &run, "mask", &[".env".to_owned()]);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert!(v.stdout.contains("rc=1"), "{v:?}");
        assert!(
            !v.stdout.contains("hunter2") && !v.stdout.contains(".env"),
            "{v:?}"
        );
        assert!(v.stderr.contains("No such file"), "{v:?}");
        assert_eq!(
            std::fs::read_to_string(p.join(".env")).unwrap(),
            "SECRET=hunter2"
        );
        no_containers_left();
    }

    /// Track 7 follow-up, finding 1: a process left behind that waits for the counters read and then
    /// forks past `pids.max` (the late-fork evasion of `watch.sh`). The kill before the read ends it
    /// at once; the forks it managed to make count, and none runs after the read.
    #[test]
    /// The review's `watch.sh` evasion: a process that waits for the counters read, then writes and
    /// forks. With `cgroup.kill` at the head of the counters exec it never gets to: the verdict may be
    /// `ok` or `pid_limit`, but `late` and `late-fork` must never appear in the run's changed files.
    fn container_a_process_waiting_for_the_counters_read_never_acts_after_it() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let watch = "trap '' TERM
seen=0
while :; do
  hit=0
  for c in /proc/[0-9]*/cmdline; do case \"$(tr '\\0' ' ' < $c 2>/dev/null)\" in *memory.peak*) hit=1;; esac; done
  if [ $hit = 1 ]; then seen=1; elif [ $seen = 1 ]; then break; fi
done
echo after-read > late
i=0; while [ $i -lt 100 ]; do sleep 100 & i=$((i+1)); done 2> late-fork
head -c 400m /dev/zero | tail > /dev/null; echo \"tail-exit=$?\" >> late
";
        std::fs::write(p.join("watch.sh"), watch).unwrap();
        let run = spec(
            &["sh", "-c", "sh ./watch.sh & exit 0"],
            Some(p),
            512,
            20_000,
        );
        let v = go(&work, &run, "watch", &[]);
        assert!(
            matches!(v.verdict, VerdictKind::Ok | VerdictKind::PidLimit),
            "{v:?}"
        );
        let paths: Vec<_> = v.changed_files.iter().map(|c| c.path.as_str()).collect();
        assert!(!paths.iter().any(|p| p.starts_with("late")), "{paths:?}");
        assert_eq!(v.enforced.unwrap().tree, TreeEnforcement::Contained);
        no_containers_left();
    }

    /// Track 7 follow-up, finding 2a: only `/work` and `/tmp` take writes, and `/tmp` is memory.
    #[test]
    fn container_the_guest_rootfs_is_read_only_and_tmp_counts_against_memory() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let script = "touch /etc/x 2>/dev/null && echo etc=written || echo etc=refused; \
touch /usr/x 2>/dev/null && echo usr=written || echo usr=refused; \
echo hi > /tmp/a && echo tmp=written; echo hi > made.txt && echo work=written";
        let run = spec(&["sh", "-c", script], Some(p.clone()), 512, 30_000);
        let v = go(&work, &run, "ro", &[]);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        let lines: Vec<_> = v.stdout.lines().collect();
        assert_eq!(
            lines,
            ["etc=refused", "usr=refused", "tmp=written", "work=written"],
            "{v:?}"
        );
        // 300 MiB into /tmp under a 128 MiB ceiling: tmpfs pages are charged to `work`.
        let run = spec(
            &["sh", "-c", "head -c 300m /dev/zero > /tmp/big; echo rc=$?"],
            Some(p),
            128,
            30_000,
        );
        let v = go(&work, &run, "tmpmem", &[]);
        assert_eq!(v.verdict, VerdictKind::Oom, "{v:?}");
        no_containers_left();
    }

    /// Track 7 follow-up, finding 3: `secrets/`, `./id_rsa` and `a//b` are normalised and effective.
    #[test]
    fn container_normalised_masks_remove_what_they_name() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        std::fs::create_dir_all(p.join("secrets")).unwrap();
        std::fs::write(p.join("secrets/key"), "k").unwrap();
        std::fs::write(p.join("id_rsa"), "k").unwrap();
        std::fs::create_dir_all(p.join("a")).unwrap();
        std::fs::write(p.join("a/b"), "k").unwrap();
        std::fs::write(p.join("a/keep"), "k").unwrap();
        let run = spec(&["sh", "-c", "find . -type f | sort"], Some(p), 512, 30_000);
        let masks = ["secrets/", "./id_rsa", "a//b"].map(str::to_owned);
        let v = go(&work, &run, "masks", &masks);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        let found: Vec<_> = v.stdout.lines().collect();
        assert_eq!(found, ["./.env", "./a/keep", "./input.txt"], "{v:?}");
        no_containers_left();
    }

    /// Free bytes on the volume holding `path`.
    fn free_bytes(path: &Path) -> u64 {
        let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        let mut sv: libc::statvfs = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { libc::statvfs(c.as_ptr(), &mut sv) }, 0);
        sv.f_bavail as u64 * sv.f_frsize as u64
    }

    /// Runs `run` while sampling the volume's free space every 20 ms; returns the verdict and the
    /// largest drop in MiB below the level at the start.
    fn go_sampling(work: &Path, run: &ResolvedRun, label: &str) -> (Verdict, u64) {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        // What another run writes meanwhile would be seen as free-space drop.
        let _alone = VOLUME.write().unwrap_or_else(|e| e.into_inner());
        let start = free_bytes(work.parent().unwrap());
        let drop_max = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (d, s, w) = (
            drop_max.clone(),
            stop.clone(),
            work.parent().unwrap().to_owned(),
        );
        let t = std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                d.fetch_max(start.saturating_sub(free_bytes(&w)), Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let v = go_unshared(work, run, label, &[]);
        stop.store(true, Ordering::Relaxed);
        t.join().unwrap();
        (v, drop_max.load(Ordering::Relaxed) >> 20)
    }

    fn with_disk(mut r: ResolvedRun, mib: u64) -> ResolvedRun {
        r.limits.disk_mib = mib;
        r
    }

    #[test]
    fn container_a_gigabyte_into_work_under_128_mib_is_disk_limit_and_bounded_on_the_host() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let before = digest(&p);
        let idle = with_disk(spec(&["true"], Some(p.clone()), 256, 60_000), 128);
        let (_, idle_drop) = go_sampling(&work, &idle, "idle");
        let run = with_disk(
            spec(
                &[
                    "sh",
                    "-c",
                    "dd if=/dev/zero of=/work/big bs=1M count=1024; sleep 20",
                ],
                Some(p.clone()),
                256,
                60_000,
            ),
            128,
        );
        let (v, drop) = go_sampling(&work, &run, "diskbomb");
        assert_eq!(v.verdict, VerdictKind::DiskLimit, "{v:?}");
        assert_eq!(v.enforced.unwrap().disk, Strength::Soft);
        let peak = v.disk_peak_mib.unwrap();
        eprintln!(
            "disk_limit: peak {peak} MiB, free-space drop {drop} MiB, idle drop {idle_drop} MiB"
        );
        assert!(peak >= 128, "peak {peak}");
        // The ceiling plus one interval's overshoot, the walk and the kill; far under the 1024 MiB an
        // unbounded run writes.
        assert!(
            drop.saturating_sub(idle_drop) <= 128 + 512,
            "free space fell {drop} MiB (idle run: {idle_drop}) against a 128 MiB ceiling"
        );
        assert!(
            v.duration_ms < 20_000,
            "the host killed it, not the sleep: {v:?}"
        );
        assert_eq!(digest(&p), before);
        no_containers_left();
    }

    /// Round-2 security finding 1: a file opened, unlinked and then written leaves no name for the
    /// walk, yet the VM process holds it open under the clone path and its blocks stay allocated.
    #[test]
    fn container_a_deleted_but_open_file_still_counts_against_the_disk_limit() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let before = digest(&p);
        let idle = with_disk(spec(&["true"], Some(p.clone()), 256, 60_000), 128);
        let (_, idle_drop) = go_sampling(&work, &idle, "idle2");
        let run = with_disk(
            spec(
                &[
                    "sh",
                    "-c",
                    "exec 3>/work/big; rm /work/big; dd if=/dev/zero bs=1M count=1000 >&3; sleep 20",
                ],
                Some(p.clone()),
                256,
                60_000,
            ),
            128,
        );
        let (v, drop) = go_sampling(&work, &run, "deleted");
        assert_eq!(v.verdict, VerdictKind::DiskLimit, "{v:?}");
        assert_eq!(v.enforced.unwrap().disk, Strength::Soft);
        let peak = v.disk_peak_mib.unwrap();
        eprintln!(
            "deleted-open file: peak {peak} MiB, free-space drop {drop} MiB, idle drop {idle_drop} MiB"
        );
        assert!(peak >= 128, "peak {peak}");
        assert!(
            drop.saturating_sub(idle_drop) <= 128 + 512,
            "free space fell {drop} MiB (idle run: {idle_drop}) against a 128 MiB ceiling"
        );
        assert!(
            v.duration_ms < 20_000,
            "the host killed it, not the sleep: {v:?}"
        );
        assert_eq!(digest(&p), before);
        no_containers_left();
    }

    /// Runs `script` under a ceiling of 128 MiB and asserts that the host ended it for its disk, at most
    /// `over` MiB past the ceiling. The size is the run's own allocation, measured again after the kill,
    /// so what other programs write meanwhile does not count.
    fn is_stopped_near_128_mib(label: &str, script: &str, over: u64) {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let run = with_disk(spec(&["sh", "-c", script], Some(p), 256, 60_000), 128);
        let v = go(&work, &run, label, &[]);
        assert_eq!(v.verdict, VerdictKind::DiskLimit, "{v:?}");
        assert_eq!(v.enforced.unwrap().disk, Strength::Soft);
        let peak = v.disk_peak_mib.unwrap();
        eprintln!("{label}: peak {peak} MiB");
        assert!((128..=128 + over).contains(&peak), "peak {peak}: {v:?}");
        assert!(v.duration_ms < 20_000, "ended by the host: {v:?}");
        no_containers_left();
    }

    #[test]
    fn container_a_file_that_grows_while_open_is_stopped_near_the_disk_limit() {
        is_stopped_near_128_mib(
            "grows",
            "exec 3>big; i=0; while [ $i -lt 100 ]; do dd if=/dev/zero bs=1M count=10 >&3; \
             sleep 0.1; i=$((i+1)); done; sleep 20",
            256,
        );
    }

    /// Space reserved without writing: the kernel's count of what was written hardly moves.
    #[test]
    fn container_space_reserved_without_writing_is_stopped_near_the_disk_limit() {
        is_stopped_near_128_mib(
            "reserved",
            "i=0; while [ $i -lt 50 ]; do fallocate -o $((i*20))M -l 20M big; sleep 0.3; \
             i=$((i+1)); done; sleep 20",
            256,
        );
    }

    /// The file system fills the gap between two bytes written a mebibyte apart.
    #[test]
    fn container_single_bytes_far_apart_are_stopped_near_the_disk_limit() {
        is_stopped_near_128_mib(
            "apart",
            "i=0; while [ $i -lt 900 ]; do dd if=/dev/zero of=big bs=1 count=1 \
             seek=$((i*1048576)) conv=notrunc 2>/dev/null; sleep 0.01; i=$((i+1)); done; sleep 20",
            256,
        );
    }

    /// A named file that is also held open is one file: counting it through the walk and through the
    /// VM's descriptor would put 200 MiB against a 150 MiB ceiling.
    #[test]
    fn container_a_named_open_file_counts_once() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let run = with_disk(
            spec(
                &[
                    "sh",
                    "-c",
                    "exec 3>/work/named; dd if=/dev/zero bs=1M count=100 >&3; sleep 3",
                ],
                Some(p),
                256,
                60_000,
            ),
            150,
        );
        let v = go(&work, &run, "named", &[]);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert_eq!(v.enforced.unwrap().disk, Strength::Soft);
        let peak = v.disk_peak_mib.unwrap();
        assert!((100..150).contains(&peak), "peak {peak}");
        no_containers_left();
    }

    #[test]
    fn container_a_run_under_its_disk_limit_is_ok_and_reports_the_peak() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let run = with_disk(
            spec(
                &["dd", "if=/dev/zero", "of=/work/out", "bs=1M", "count=20"],
                Some(p),
                256,
                60_000,
            ),
            128,
        );
        let v = go(&work, &run, "underlimit", &[]);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert_eq!(v.enforced.unwrap().disk, Strength::Soft);
        let peak = v.disk_peak_mib.unwrap();
        assert!((20..128).contains(&peak), "peak {peak}");
        no_containers_left();
    }

    #[test]
    fn container_a_sparse_file_counts_its_allocated_size_only() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let run = with_disk(
            spec(
                &["truncate", "-s", "10G", "/work/sparse"],
                Some(p),
                256,
                60_000,
            ),
            128,
        );
        let v = go(&work, &run, "sparse", &[]);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert_eq!(v.enforced.unwrap().disk, Strength::Soft);
        assert!(v.disk_peak_mib.unwrap() < 128, "{v:?}");
        no_containers_left();
    }

    #[test]
    fn container_a_symlink_to_a_big_host_file_is_not_counted() {
        if !available() {
            return;
        }
        let (t, work, p) = rig();
        let big = t.path().join("hostbig");
        std::fs::write(&big, vec![1u8; 300 << 20]).unwrap();
        std::os::unix::fs::symlink(&big, p.join("link")).unwrap();
        let run = with_disk(spec(&["true"], Some(p), 256, 60_000), 128);
        let v = go(&work, &run, "symlink", &[]);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert_eq!(v.enforced.unwrap().disk, Strength::Soft);
        assert!(v.disk_peak_mib.unwrap() < 128, "{v:?}");
        no_containers_left();
    }

    #[test]
    fn container_a_directory_the_workload_hides_fails_closed_as_disk_limit() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let run = with_disk(
            spec(
                &[
                    "sh",
                    "-c",
                    "mkdir /work/d; echo x > /work/d/f; chmod 000 /work/d; sleep 20",
                ],
                Some(p),
                256,
                60_000,
            ),
            128,
        );
        let v = go(&work, &run, "hidden", &[]);
        assert_eq!(v.verdict, VerdictKind::DiskLimit, "{v:?}");
        assert_eq!(v.enforced.unwrap().disk, Strength::Soft);
        assert!(v.duration_ms < 20_000, "{v:?}");
        no_containers_left();
    }

    #[test]
    fn container_a_project_already_over_the_limit_is_refused_before_any_container() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        std::fs::write(p.join("big"), vec![1u8; 200 << 20]).unwrap();
        let run = with_disk(spec(&["true"], Some(p), 256, 60_000), 128);
        let id = unique("oversize");
        let stage = Stage::create_masked(&work, &id, run.project.as_deref(), &run.files, None, &[])
            .unwrap();
        let r = ContainerBackend::new("alpine")
            .run(&run, &stage, &|| ())
            .unwrap_err();
        assert_eq!(r.key.as_deref(), Some("diskMiB"), "{r:?}");
        no_containers_left();
    }

    /// Runs `run` in `stage` and stops its container, as somebody outside would, once the workload has
    /// made the file `marker` in `/work`. An `Err` becomes the `refused` verdict the caller would get.
    pub(super) fn stopped_from_outside(run: &ResolvedRun, stage: &Stage, marker: &str) -> Verdict {
        let id = stage.root().file_name().unwrap().to_string_lossy();
        let name = format!("es-{id}");
        MINE.with(|m| m.borrow_mut().push(name.clone()));
        let marker = stage.dir().join(marker);
        let stopper = std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(60);
            while !marker.exists() {
                assert!(Instant::now() < end, "the workload never wrote its marker");
                std::thread::sleep(POLL);
            }
            let stop = ["container", "stop", &name].map(str::to_owned);
            ctl(&stop, Duration::from_secs(30)).unwrap()
        });
        let backend = ContainerBackend::new("alpine");
        let v = match backend.run(run, stage, &|| ()) {
            Ok(report) => Verdict::finished(
                &report.observations,
                BackendId::AppleContainer,
                backend.enforced(run),
                report.outcome,
            ),
            Err(r) => Verdict::refused(
                r,
                Some(BackendId::AppleContainer),
                Some(backend.enforced(run)),
            ),
        };
        let stop = stopper.join().unwrap();
        assert!(
            stop.status.success(),
            "the test's own stop failed: {stop:?}"
        );
        v
    }

    /// What every run stopped from outside keeps: the kind, a reason, what was measured, and nothing
    /// that could be the exec client's instead of the command's.
    pub(super) fn assert_interrupted_with_partial_work(v: &Verdict) {
        let json = serde_json::to_value(v).unwrap();
        assert_eq!(json["verdict"], "interrupted", "{v:?}");
        let why = json["interruption"].as_str().expect("a reason");
        assert!(why.contains("could not be ruled out"), "{why}");
        assert_eq!(v.refusal, None);
        assert_eq!((v.exit_code, v.signal), (None, None), "{v:?}");
        assert_eq!(v.peak_mib, None, "nobody read the counters: {v:?}");
        assert!(v.disk_peak_mib.is_some(), "{v:?}");
        assert!(v.duration_ms >= 1_000, "{v:?}");
        assert_eq!(v.stdout, "partial\n", "{v:?}");
        let paths: Vec<_> = v.changed_files.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["made.txt"], "{v:?}");
    }

    pub(super) const WORKS_UNTIL_STOPPED: [&str; 3] = [
        "sh",
        "-c",
        "echo partial; sleep 1; echo work > /work/made.txt; sleep 50",
    ];

    /// A run somebody stopped with `container stop` did run: it is never `refused`.
    #[test]
    fn container_stopped_from_outside_while_it_works_is_interrupted() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let before = digest(&p);
        let run = spec(&WORKS_UNTIL_STOPPED, Some(p.clone()), 256, 60_000);
        let stage = Stage::create_masked(
            &work,
            &unique("outside"),
            run.project.as_deref(),
            &run.files,
            None,
            &[],
        )
        .unwrap();
        let t0 = Instant::now();
        let v = stopped_from_outside(&run, &stage, "made.txt");
        assert_interrupted_with_partial_work(&v);
        assert_eq!(
            v.enforced,
            Some(ContainerBackend::new("alpine").enforced(&run))
        );
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        assert!(t0.elapsed() < Duration::from_secs(30), "{:?}", t0.elapsed());
        assert_eq!(digest(&p), before);
        no_containers_left();
    }

    /// Runs `argv` with the invocations `change` made of the real ones, so that one step fails at a
    /// known point.
    fn go_changing(
        argv: &[&str],
        timeout_ms: u64,
        disk_mib: u64,
        change: impl FnOnce(&mut [Vec<String>], &str),
    ) -> Verdict {
        let (_t, work, p) = rig();
        let run = with_disk(spec(argv, Some(p), 256, timeout_ms), disk_mib);
        let id = unique("changed");
        let name = format!("es-{id}");
        MINE.with(|m| m.borrow_mut().push(name.clone()));
        let stage = Stage::create_masked(&work, &id, run.project.as_deref(), &run.files, None, &[])
            .unwrap();
        let mut inv = invocations(&run, &name, stage.dir(), None).unwrap();
        change(&mut inv, &name);
        let backend = ContainerBackend::new("alpine");
        let report = backend
            .run_invocations(&run, &stage, &name, &inv, &|| ())
            .unwrap();
        let v = Verdict::finished(
            &report.observations,
            BackendId::AppleContainer,
            backend.enforced(&run),
            report.outcome,
        );
        assert_eq!(v.enforced, Some(backend.enforced(&run)));
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        no_containers_left();
        v
    }

    fn lose_the_counters(inv: &mut [Vec<String>], _name: &str) {
        inv[COUNTERS] = vec!["/usr/bin/false".into()];
    }

    /// A limit the host had already seen is the verdict, whatever was lost after it: only the peak is
    /// missing. Without such a limit the same loss is an interruption, even after exit 0.
    #[test]
    fn container_lost_counters_never_hide_a_limit_the_host_saw() {
        if !available() {
            return;
        }
        let v = go_changing(
            &["sh", "-c", "echo hi; while :; do :; done"],
            2_000,
            2048,
            lose_the_counters,
        );
        assert_eq!(v.verdict, VerdictKind::Timeout, "{v:?}");
        assert_eq!((v.peak_mib, v.interruption), (None, None));
        assert_eq!(v.stdout, "hi\n");

        let v = go_changing(
            &[
                "sh",
                "-c",
                "dd if=/dev/zero of=/work/big bs=1M count=300; sleep 20",
            ],
            60_000,
            64,
            lose_the_counters,
        );
        assert_eq!(v.verdict, VerdictKind::DiskLimit, "{v:?}");
        assert_eq!((v.peak_mib, v.interruption), (None, None));

        let v = go_changing(&["echo", "hi"], 60_000, 2048, lose_the_counters);
        assert_eq!(v.verdict, VerdictKind::Interrupted, "{v:?}");
        assert_eq!((v.exit_code, v.peak_mib), (None, None));
        assert_eq!(v.stdout, "hi\n");
        let why = v.interruption.unwrap();
        assert!(why.contains("could not be ruled out"), "{why}");
    }

    /// The release opens the gate and only then fails: the command ran, so the run is not `refused`.
    #[test]
    fn container_a_release_that_fails_is_interrupted_because_the_command_may_have_run() {
        if !available() {
            return;
        }
        let v = go_changing(
            &["sh", "-c", "echo ran > /work/ran.txt; sleep 30"],
            60_000,
            2048,
            |inv, _| {
                inv[RELEASE]
                    .last_mut()
                    .unwrap()
                    .push_str("; sleep 1; exit 1")
            },
        );
        assert_eq!(v.verdict, VerdictKind::Interrupted, "{v:?}");
        let why = v.interruption.unwrap();
        assert!(why.contains("the command may have run"), "{why}");
        assert_eq!(v.changed_files.len(), 1, "{:?}", v.changed_files);
        assert_eq!(v.changed_files[0].content.as_deref(), Some("ran\n"));
        assert!(v.peak_mib.is_some(), "the counters were still read");
        assert!(v.duration_ms < 30_000);
    }

    /// The VM ends after the counters were read and before the host's last look at the disk: the peak is
    /// kept, and the run is not `ok`, because that look was lost.
    #[test]
    fn container_a_vm_gone_after_the_counters_is_interrupted_with_its_peak() {
        if !available() {
            return;
        }
        let v = go_changing(&["echo", "hi"], 60_000, 2048, |inv, name| {
            let read: Vec<String> = inv[COUNTERS].clone();
            inv[COUNTERS] = [
                "sh",
                "-c",
                "n=$1; shift; \"$@\"; container stop $n >/dev/null",
                "sh",
            ]
            .map(str::to_owned)
            .into_iter()
            .chain([name.to_owned()])
            .chain(read)
            .collect();
        });
        assert_eq!(v.verdict, VerdictKind::Interrupted, "{v:?}");
        assert!(v.peak_mib.is_some(), "{v:?}");
        assert_eq!((v.exit_code, v.stdout.as_str()), (None, "hi\n"));
        let why = v.interruption.unwrap();
        assert!(why.contains("VM was gone"), "{why}");
        assert!(!why.contains("ruled out"), "the counters were read: {why}");
    }

    /// The host's `container exec` client is killed while the container goes on: nobody saw the command
    /// end, so its exit is not the client's.
    #[test]
    fn container_a_killed_exec_client_is_interrupted() {
        if !available() {
            return;
        }
        let v = go_changing(
            &["sh", "-c", "echo up; sleep 47"],
            60_000,
            2048,
            |inv, _| {
                // The release returns, and a moment later the client this run started is killed; its
                // arguments name this run's container, so it can be no other.
                let client = format!("^container exec --user .* {} sh -c read", inv[SETUP][2]);
                let release = inv[RELEASE].clone();
                inv[RELEASE] = [
                "sh",
                "-c",
                "p=$1; shift; \"$@\" || exit 1; (sleep 1; pkill -9 -f \"$p\") >/dev/null 2>&1 &",
                "sh",
            ]
            .map(str::to_owned)
            .into_iter()
            .chain([client])
            .chain(release)
            .collect();
            },
        );
        assert_eq!(v.verdict, VerdictKind::Interrupted, "{v:?}");
        assert_eq!((v.exit_code, v.signal), (None, None));
        let why = v.interruption.unwrap();
        assert!(why.contains("ended by signal 9"), "{why}");
        assert!(v.peak_mib.is_some());
        assert!(v.duration_ms < 30_000);
    }

    /// What a workload can try to end the VM or make the counters unreadable, each printing `tried`.
    const ATTEMPTS: [(&str, &str); 8] = [
        ("kill -9 1", "kill -9 1; echo tried $?"),
        ("kill -9 -1", "kill -9 -1; echo tried $?"),
        (
            "reboot, poweroff, halt",
            "reboot -f; echo tried $?; poweroff -f; echo tried $?; halt -f; echo tried $?",
        ),
        (
            "sysrq-trigger",
            "for k in b c o; do echo $k > /proc/sysrq-trigger; echo tried $?; done",
        ),
        (
            "write to the cgroups",
            "cd /sys/fs/cgroup; for f in cgroup.kill sup/cgroup.kill; do echo 1 > $f; echo tried $?; done; \
for f in work/memory.max work/pids.max sup/pids.max sup/memory.max; do echo 0 > $f; echo tried $?; done; \
echo $$ > sup/cgroup.procs; echo tried $?; rmdir sup work; echo tried $?",
        ),
        (
            "unmount or cover the cgroups",
            "umount /sys/fs/cgroup; echo tried $?; umount -l /sys/fs/cgroup; echo tried $?; \
mount -t tmpfs none /sys/fs/cgroup; echo tried $?; \
unshare -Urm sh -c 'umount -l /sys/fs/cgroup; mount -t tmpfs none /sys/fs/cgroup'; echo tried $?",
        ),
        (
            "fill the pid limit and leave",
            "(while :; do sleep 100 & done) 2>/dev/null; echo tried $?",
        ),
        (
            "open every descriptor it can",
            "ulimit -n $(ulimit -Hn); for p in 1 2 3 4 5 6 7 8; do \
(i=10; while [ $i -lt 60000 ]; do eval \"exec $i</dev/null\" || break; i=$((i+1)); done; sleep 100) 2>/dev/null & \
done; sleep 4; echo tried $?",
        ),
    ];

    /// Leaves the shell alive after one of its children was killed for memory.
    const AFTER_OOM: &str = "awk 'BEGIN{s=\"x\"; while(1) s=s s}'; echo bomb $?; ";
    /// Leaves the shell alive with the process limit reached and one or two places free.
    const AFTER_PIDS: &str = "(while :; do sleep 100 & done) 2>/dev/null; echo full $?; ";

    /// A workload cannot turn a limit it hit into `interrupted`, nor end the VM: every attempt, alone,
    /// after an `oom` and with the process limit reached, leaves the verdict the counters give. Left out
    /// because its result hangs on the speed of the host's disk: processes that cannot die for longer than
    /// [`EMPTY_WAIT_SECS`] because their writes are in flight.
    #[test]
    fn container_a_workload_cannot_hide_a_limit_by_ending_the_vm() {
        if !available() {
            return;
        }
        let (_t, work, p) = rig();
        let before = digest(&p);
        let mut wrong = Vec::new();
        for (what, attempt) in ATTEMPTS {
            for (when, first, expected) in [
                ("alone", "", None),
                ("after an oom", AFTER_OOM, Some(VerdictKind::Oom)),
                ("at the pid limit", AFTER_PIDS, Some(VerdictKind::PidLimit)),
            ] {
                // This one is made of background processes, and at the limit the shell dies at the first.
                if what.starts_with("open every") && first == AFTER_PIDS {
                    continue;
                }
                let script = format!("{first}{attempt}");
                let run = spec(&["sh", "-c", &script], Some(p.clone()), 256, 30_000);
                let v = go(&work, &run, "hostile", &[]);
                eprintln!(
                    "HOSTILE | {what} | {when} | {:?} | exit {:?} | peak {:?} | {} ms | {:?} | {:?} | {:?}",
                    v.verdict,
                    v.exit_code,
                    v.peak_mib,
                    v.duration_ms,
                    v.stdout,
                    v.interruption,
                    v.stderr.chars().take(700).collect::<String>()
                );
                assert_eq!(
                    v.enforced,
                    Some(ContainerBackend::new("alpine").enforced(&run))
                );
                assert_eq!(v.enforced.unwrap().pids, Strength::Hard);
                let hidden = match expected {
                    Some(kind) => v.verdict != kind,
                    None => v.verdict == VerdictKind::Interrupted,
                };
                if hidden || !v.stdout.contains("tried") {
                    wrong.push(format!("{what}, {when}: {v:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert_eq!(digest(&p), before);
        no_containers_left();
    }

    /// A real container behind a `container` whose `stop` always fails. It runs in a process of its own, where
    /// the stand-in is `container` for everything.
    #[test]
    fn container_whose_stop_fails_is_ended_by_the_host() {
        const RIG: &str = "ES_STOP_FAILS_RIG";
        let run = spec(&["sh", "-c", "echo hi; sleep 50"], None, 256, 2_000);
        if let Some(rig) = std::env::var_os(RIG).map(PathBuf::from) {
            STAND_IN.set(rig.join("container")).unwrap();
            let v = go(&rig.join("work"), &run, "unstoppable", &[]);
            std::fs::write(rig.join("verdict"), serde_json::to_vec(&v).unwrap()).unwrap();
            let name = MINE.with(|m| m.borrow()[0].clone());
            std::fs::write(rig.join("name"), name).unwrap();
            return;
        }
        if !available() {
            return;
        }
        let (_t, work, _) = rig();
        let rig = work.parent().unwrap();
        let script = format!(
            "#!/bin/sh\n[ \"$1\" != stop ] || {{ echo 'no stop today' >&2; exit 1; }}\nexec '{}' \"$@\"\n",
            installed_container().unwrap().path.display()
        );
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(rig.join("container"), script).unwrap();
        std::fs::set_permissions(
            rig.join("container"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let module = module_path!().split_once("::").unwrap().1;
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg(format!(
                "{module}::container_whose_stop_fails_is_ended_by_the_host"
            ))
            .env(RIG, rig)
            .output()
            .unwrap();
        let told = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{told}");
        let name = std::fs::read_to_string(rig.join("name")).unwrap();
        MINE.with(|m| m.borrow_mut().push(name));
        let v: Verdict =
            serde_json::from_slice(&std::fs::read(rig.join("verdict")).unwrap()).unwrap();
        assert_eq!(v.verdict, VerdictKind::Timeout, "{v:?}");
        assert_eq!(v.stdout, "hi\n");
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        let why = v.interruption.unwrap();
        for said in [&why, &*told] {
            assert!(said.contains("ended by the host"), "{said}");
            assert!(said.contains("no stop today"), "{said}");
        }
        assert!(v.duration_ms < 30_000, "{} ms", v.duration_ms);
        assert_eq!(crate::stage::names_in(&work).unwrap(), [""; 0]);
        no_containers_left();
    }

    #[test]
    fn container_stopper_removes_the_container_when_dropped_by_a_panic() {
        if !available() {
            return;
        }
        let name = unique("guard");
        MINE.with(|m| m.borrow_mut().push(name.clone()));
        let start: Vec<String> = [
            "container",
            "run",
            "-d",
            "--rm",
            "--name",
            &name,
            "alpine",
            "sleep",
            "60",
        ]
        .map(str::to_owned)
        .to_vec();
        assert!(
            ctl(&start, Duration::from_secs(60))
                .unwrap()
                .status
                .success()
        );
        let n = name.clone();
        let panicked = std::panic::catch_unwind(move || {
            let t = tempfile::tempdir().unwrap();
            let stage = Stage::create(t.path(), "guard", None, &BTreeMap::new(), None).unwrap();
            let _guard = Stopper::new(&n, &stage);
            panic!("the run panics");
        });
        assert!(panicked.is_err());
        no_containers_left();
    }
}

#[cfg(test)]
mod fake_run_tests;
#[cfg(test)]
mod hard_disk_tests;
