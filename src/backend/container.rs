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
use std::path::{Component, Path};

use crate::policy::{Refusal, ResolvedRun};
use crate::spec::{BackendId, NetworkProfile};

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

/// Where the clone is mounted in the guest; the spec's `cwd` is relative to it.
pub const GUEST_ROOT: &str = "/work";
/// The unprivileged uid and gid the workload runs as.
pub const WORKLOAD_USER: &str = "1000:1000";
/// MiB added to `--memory` beyond the ceiling, so the reader in `sup` survives an OOM in `work`.
pub const MEMORY_HEADROOM_MIB: u64 = 128;
/// Process cap of the supervisor cgroup `sup`, which holds the reader.
const SUP_PIDS: u32 = 64;
/// Seconds the supervisor outlives the timeout, as a backstop if the host never stops it.
const SUPERVISOR_SLACK_SECS: u64 = 60;
/// The FIFO the workload waits on.
const GATE: &str = "/run/es/gate";
/// The delimiter of each counters section in the counters invocation's output.
pub const COUNTER_MARK: &str = "== ";
/// The files of `work` the counters invocation prints, in order, each after a `== <name>` line.
pub const COUNTER_FILES: [&str; 4] = ["memory.peak", "memory.events", "pids.peak", "pids.events"];

/// The ordered `container` command lines for `run`, each starting with `container`, indexed by
/// [`START`], [`SETUP`], [`WORKLOAD`], [`RELEASE`] and [`COUNTERS`].
///
/// `name` is the container's id, `clone` the host directory the run works in (`Stage::dir()`),
/// mounted read-write at [`GUEST_ROOT`]. The workload invocation must be started before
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
    // Plan-001 Track 4 notes: -d --rm --init (without --init the fork bomb's zombies stay counted).
    let start = vec![
        s("container"),
        s("run"),
        s("-d"),
        s("--rm"),
        s("--init"),
        s("--name"),
        s(name),
        s("--network"),
        s("none"),
        s("--memory"),
        format!("{}M", ceiling + MEMORY_HEADROOM_MIB),
        s("--cpus"),
        run.limits.cpus.to_string(),
        s("--mount"),
        format!("type=bind,source={clone},target={GUEST_ROOT}"),
        s(image),
        s("sleep"),
        sleep_secs.to_string(),
    ];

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
mkdir -p /run/es; mkfifo -m 666 {GATE}",
        run.limits.pids,
        run.limits.memory_mib * 1024 * 1024,
    )
}

/// The workload's wrapper; `"$@"` is the command, passed as arguments so no shell parses it.
fn workload_script() -> String {
    format!(
        "read _ < {GATE} || exit 124; \
[ \"$(cat /proc/self/cgroup)\" = \"0::/work\" ] || exit 125; exec \"$@\""
    )
}

/// Root, after the workload waits: every uid-1000 process into `work`, then the gate opens. A move
/// that fails on a vanished pid does not stop the release; the workload's own check refuses to run
/// outside `work`.
fn release_script() -> String {
    format!(
        "cd /sys/fs/cgroup; for d in /proc/[0-9]*; do \
[ \"$(stat -c %u $d 2>/dev/null)\" = 1000 ] && echo ${{d#/proc/}} > work/cgroup.procs 2>/dev/null; \
done; echo go > {GATE}"
    )
}

/// Root, in `sup`, after the workload ended: each counter file of `work` under a `== <name>` line.
fn counters_script() -> String {
    format!(
        "for f in {}; do echo \"{COUNTER_MARK}$f\"; cat /sys/fs/cgroup/work/$f; done",
        COUNTER_FILES.join(" ")
    )
}

#[cfg(test)]
mod tests {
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
            },
        }
    }

    fn build(r: &ResolvedRun) -> Vec<Vec<String>> {
        invocations(r, "es-run1", &PathBuf::from("/runs/run1/project")).unwrap()
    }

    fn refusal(r: &ResolvedRun, name: &str, clone: &str) -> String {
        invocations(r, name, Path::new(clone)).unwrap_err().reason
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

    /// probe: net-none, cgroup-root; Track 4 notes: `run -d --rm --init … sleep`.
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
        assert!(has_pair(start, "--memory", "384M"), "256 + 128: {start:?}");
        assert!(has_pair(start, "--name", "es-run1"));
        assert!(has_pair(start, "--cpus", "2"));
        assert_eq!(start[start.len() - 3..], ["alpine", "sleep", "63"]);
    }

    /// probe: mount-dir-only (a directory source), and the dossier's ruling: the clone, read-write.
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

    /// Track 4 discovery 1 and 3: uid 1000, gated on the FIFO, refusing to run outside `work`.
    #[test]
    fn workload_runs_as_uid_1000_behind_a_gate_that_fails_closed() {
        let w = &build(&run())[WORKLOAD];
        assert!(has_pair(w, "--user", "1000:1000"), "{w:?}");
        assert!(has_pair(w, "--cwd", "/work"));
        let script_at = w.iter().position(|a| a == "-c").unwrap() + 1;
        let script = &w[script_at];
        assert!(script.starts_with("read _ < /run/es/gate || exit 124;"));
        assert!(script.contains("[ \"$(cat /proc/self/cgroup)\" = \"0::/work\" ] || exit 125;"));
        assert!(script.ends_with("exec \"$@\""));
        // The command follows as arguments (`sh` is $0), never spliced into the script.
        assert_eq!(w[script_at + 1..], ["sh", "sh", "-c", "echo $A; exit 3"]);
        assert!(!script.contains("echo $A"));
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

    /// Track 4 discovery 3: every uid-1000 pid into `work`, then the gate opens, in that order.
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
}
