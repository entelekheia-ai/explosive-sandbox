// SPDX-License-Identifier: Apache-2.0
//! The whole of [`ContainerBackend::run`] against a fake `container`: what a run becomes when the
//! container, its counters or the host's client goes away under it.
//!
//! The fake stands in for `container` in a whole process, so each run happens in one of its own: this test
//! binary again, on [`the_run_itself`]. The VM is a copy of this
//! binary under the VM's name, holding the clone open, which is all `VmProcess::find` looks for: a
//! script would show its interpreter's path, and a copied system tool is killed at start.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use super::*;
use crate::policy::ResolvedLimits;
use crate::verdict::{Verdict, VerdictKind};

/// Names the rig's directory for the fake, the run's process and the VM's.
const RIG: &str = "ES_FAKE_RIG";

/// The fake: each invocation of the backend is told apart by the words of its script, and `$ES_FAKE_CASE`
/// says what goes wrong. The workload waits for `gate`, prints `partial` and changes a file. Clients end
/// as the real one's do: 137 when the guest's processes are killed, an error once the VM is gone.
const FAKE: &str = r#"#!/bin/sh
d=$ES_FAKE_RIG
up() { kill -0 "$(cat "$d/vm.pid")" 2>/dev/null; }
end_vm() { kill -9 "$(cat "$d/vm.pid")" 2>/dev/null; while up; do sleep 0.02; done; }
echo "$1 $2" >> "$d/calls"
[ -z "$CONTAINER_ES_FAKE" ] || echo inherited >> "$d/calls"
case "$*" in
"system status") echo "status running" ;;
"image ls -q") echo alpine:latest ;;
"run -d "*)
  for a; do case $a in type=bind,source=*) c=${a#type=bind,source=}; c=${c%,target=*} ;; esac; done
  echo "$c" > "$d/clone"
  "$d/com.apple.Virtualization.VirtualMachine" --exact "$ES_FAKE_VM_TEST" < "$c" > /dev/null 2>&1 &
  echo $! > "$d/vm.pid" ;;
"stop "*) [ "$ES_FAKE_CASE" != stop-hangs ] || exec sleep 60; end_vm ;;
*"mkdir sup work"*) ;;
"exec --user "*)
  until [ -e "$d/gate" ]; do up || exit 137; sleep 0.02; done
  echo partial
  echo ran > "$(cat "$d/clone")/ran.txt"
  case $ES_FAKE_CASE in
  vm-dies) end_vm; exit 137 ;;
  client-killed) kill -9 $$ ;;
  later-memory-hangs) sleep 3 ;;
  release-fails | timeout-*) until [ -e "$d/killed" ]; do up || exit 137; sleep 0.02; done; exit 137 ;;
  esac ;;
*"echo go > "*)
  case $ES_FAKE_CASE in
  no-process) echo 'no workload process appeared' >&2; exit "$ES_FAKE_NO_PROCESS" ;;
  release-fails) : > "$d/gate"; sleep 0.5; echo boom >&2; exit 1 ;;
  timeout-refused-a-while) : > "$d/refused"; (sleep 4; rm "$d/refused") > /dev/null 2>&1 & ;;
  timeout-refused) : > "$d/refused" ;;
  timeout-two-vms)
    : > "$d/refused"
    "$d/com.apple.Virtualization.VirtualMachine" --exact "$ES_FAKE_VM_TEST" < "$(cat "$d/clone")" > /dev/null 2>&1 &
    echo $! > "$d/vm2.pid" ;;
  esac
  : > "$d/gate" ;;
*"populated 0"*)
  : > "$d/killed"
  up || { echo 'container is not running' >&2; exit 1; }
  [ "$ES_FAKE_CASE" != timeout-counters-lost ] || exit 1
  oom=0
  case $ES_FAKE_CASE in still-populated*) echo '== populated' ;; esac
  [ "$ES_FAKE_CASE" != still-populated-oom ] || oom=1
  printf "== memory.peak\n10485760\n== memory.events\noom_kill $oom\n== pids.peak\n3\n== pids.events\nmax 0\n"
  [ "$ES_FAKE_CASE" != vm-gone-after-counters ] || end_vm ;;
*cgroup.kill*) : > "$d/killed" ;;
*"< memory.current"*)
  echo $$ >> "$d/memory.pid"
  case $ES_FAKE_CASE in
  *memory-hangs) exec sleep 60 ;;
  *memory-ends) echo 7000000000; exit ;;
  *memory-floods) exec yes 7000000000 ;;
  *memory-lies) echo 7000000000 of memory; exec sleep 60 ;;
  esac
  while [ -d "$d" ]; do echo 7000000000; sleep 1; done ;;
*) echo "the fake does not know: $*" >&2; exit 64 ;;
esac
"#;

/// The path of the test `name` of this file, as the test binary's filter takes it.
fn test_path(name: &str) -> String {
    let module = module_path!();
    format!("{}::{name}", module.split_once("::").unwrap().1)
}

fn spec(timeout_ms: u64) -> ResolvedRun {
    ResolvedRun {
        argv: vec!["work".into()],
        project: None,
        files: BTreeMap::new(),
        cwd: None,
        env: BTreeMap::new(),
        backend: BackendId::AppleContainer,
        network: NetworkProfile::Offline,
        image: Some("alpine".into()),
        limits: ResolvedLimits {
            memory_mib: 256,
            timeout_ms,
            output_bytes: 65536,
            pids: 32,
            cpus: 2,
            disk_mib: 64,
            disk: DiskMode::Soft,
        },
    }
}

/// Whether the process whose pid is in the file `name` of the rig is there.
fn is_up(rig: &Path, name: &str) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid_in(rig, name), 0) == 0 }
}

fn pid_in(rig: &Path, name: &str) -> libc::pid_t {
    let pid = std::fs::read_to_string(rig.join(name)).unwrap();
    pid.trim().parse().unwrap()
}

/// Keeps what the backend tells it.
struct Told<'a> {
    starts: &'a std::cell::Cell<u32>,
    uses: std::cell::RefCell<Vec<Used>>,
}

impl Caller for Told<'_> {
    fn started(&self) -> bool {
        self.starts.set(self.starts.get() + 1);
        true
    }

    fn uses(&self, used: Used) {
        self.uses.borrow_mut().push(used);
    }
}

/// Not a test of its own: the process [`run_case`] starts, which runs the backend and leaves the verdict
/// in the rig. Without the rig it does nothing.
#[test]
fn the_run_itself() {
    let Some(rig) = std::env::var_os(RIG).map(PathBuf::from) else {
        return;
    };
    STAND_IN.set(rig.join("container")).unwrap();
    let run = spec(
        std::env::var("ES_FAKE_TIMEOUT_MS")
            .unwrap()
            .parse()
            .unwrap(),
    );
    let backend = ContainerBackend::new("alpine");
    let enforced = backend.enforced(&run);
    let stage = Stage::create(&rig.join("work"), "fake", None, &run.files, None).unwrap();
    let starts = std::cell::Cell::new(0);
    let caller = Told {
        starts: &starts,
        uses: std::cell::RefCell::new(Vec::new()),
    };
    let verdict = match backend.run(&run, &stage, &caller) {
        Ok(r) => Verdict::finished(&r.observations, backend.id(), enforced, r.outcome),
        Err(r) => Verdict::refused(r, Some(backend.id()), Some(enforced)),
    };
    let uses = caller.uses.into_inner();
    std::fs::write(rig.join("uses"), format!("{uses:?}")).unwrap();
    if let Ok(clients) = std::fs::read_to_string(rig.join("memory.pid")) {
        assert_eq!(clients.lines().count(), 1, "one client for the whole run");
        assert!(!is_up(&rig, "memory.pid"), "the client outlived the run");
        // Of a guest that says a number that the host does not measure.
        let said = uses.iter().filter_map(|u| u.memory);
        assert!(said.clone().all(|m| m == 7_000_000_000), "{uses:?}");
        assert!(
            uses.iter().all(|u| u.host > 0 && u.host < 1 << 30),
            "{uses:?}"
        );
        let case = std::env::var("ES_FAKE_CASE").unwrap();
        let has_number = !case.ends_with("hangs") && !case.ends_with("lies");
        assert_eq!(said.count() > 0, has_number, "{case}: {uses:?}");
        assert!(!uses.is_empty(), "{case}");
    }
    // Asked here, where the slot of the queue would be let go.
    let kept = std::env::var("ES_FAKE_CASE").unwrap() == "timeout-two-vms";
    assert_eq!(is_up(&rig, "vm.pid"), kept, "the VM at the end");
    std::fs::write(rig.join("starts"), starts.get().to_string()).unwrap();
    std::fs::write(
        rig.join("verdict.json"),
        serde_json::to_vec(&verdict).unwrap(),
    )
    .unwrap();
}

/// Not a test of its own: the fake VM, holding the clone as its standard input until it is killed, or for
/// 30 s if nobody does. Without the rig it does nothing.
#[test]
fn the_vm_itself() {
    if std::env::var_os(RIG).is_some() {
        std::thread::sleep(Duration::from_secs(30));
    }
}

/// A directory with the fake and the VM's program in it.
fn rig() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let rig = std::fs::canonicalize(t.path()).unwrap();
    let fake = rig.join("container");
    std::fs::write(&fake, FAKE).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let me = std::env::current_exe().unwrap();
    std::fs::copy(&me, rig.join("com.apple.Virtualization.VirtualMachine")).unwrap();
    (t, rig)
}

/// Runs the test `name` of this file in a process of its own, on `rig`, with the fake misbehaving as `case`
/// says. Gives what it wrote to standard error.
fn in_a_process(name: &str, rig: &Path, case: &str, timeout_ms: u64) -> String {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test_path(name)])
        .env(RIG, rig)
        .env("ES_FAKE_CASE", case)
        .env("CONTAINER_ES_FAKE", "set")
        .env("ES_FAKE_TIMEOUT_MS", timeout_ms.to_string())
        .env("ES_FAKE_VM_TEST", test_path("the_vm_itself"))
        .env("ES_FAKE_NO_PROCESS", NO_PROCESS_EXIT.to_string())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{case}: {said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Runs the backend with the fake misbehaving as `case` says, and returns the verdict, whose `enforced`
/// it checks. The container was stopped exactly once, its VM is gone, and the start of the command was told
/// once, or never when the release did not say that it started. With two VMs on the clone neither is gone, and
/// the run's directory is kept; otherwise it is not.
fn run_case(case: &str, timeout_ms: u64) -> Verdict {
    let (_t, rig) = rig();
    let said = in_a_process("the_run_itself", &rig, case, timeout_ms);
    let calls = std::fs::read_to_string(rig.join("calls")).unwrap();
    let stops = calls.lines().filter(|l| l.starts_with("stop ")).count();
    assert!(!calls.contains("inherited"), "{case}: {calls}");
    let two = case == "timeout-two-vms";
    let refused = two || case == "timeout-refused";
    assert_eq!(stops, usize::from(!refused), "{case}: {calls}");
    assert_eq!(said.contains("could not be stopped"), refused, "{said}");
    assert_eq!(said.contains("may still run"), two, "{said}");
    assert_eq!(
        rig.join("work/fake/project/ran.txt").exists(),
        two,
        "{case}"
    );
    for vm in ["vm.pid", "vm2.pid"].iter().take(if two { 2 } else { 1 }) {
        assert_eq!(is_up(&rig, vm), two, "{case}: {vm}");
        if two {
            // SAFETY: a process of this test's own rig, seen up on the line before.
            unsafe { libc::kill(pid_in(&rig, vm), libc::SIGKILL) };
        }
    }

    let starts = std::fs::read_to_string(rig.join("starts")).unwrap();
    let unsure = ["release-fails", "no-process"].contains(&case);
    assert_eq!(starts, if unsure { "0" } else { "1" }, "{case}");

    let v: Verdict =
        serde_json::from_slice(&std::fs::read(rig.join("verdict.json")).unwrap()).unwrap();
    assert_eq!(
        v.enforced,
        Some(ContainerBackend::new("alpine").enforced(&spec(timeout_ms)))
    );
    v
}

/// The run was interrupted for a reason holding `why`, and kept what it had printed and changed.
fn assert_interrupted(v: &Verdict, why: &str) {
    assert_eq!(v.verdict, VerdictKind::Interrupted, "{v:?}");
    let said = v.interruption.as_deref().unwrap();
    assert!(said.contains(why), "{said}");
    assert_eq!((v.exit_code, v.signal), (None, None));
    assert_kept(v);
}

fn assert_kept(v: &Verdict) {
    assert_eq!(v.stdout, "partial\n", "{v:?}");
    assert_eq!(v.changed_files.len(), 1, "{v:?}");
    assert_eq!(v.changed_files[0].path, "ran.txt");
    assert!(v.duration_ms > 0);
}

/// The fake itself is sound: with nothing going wrong the run is `ok`, so the cases below fail for what
/// they name.
#[test]
fn a_run_with_nothing_wrong_is_ok() {
    let v = run_case("ok", 20_000);
    assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
    assert_eq!((v.exit_code, v.peak_mib), (Some(0), Some(10)));
    assert_kept(&v);
}

#[test]
fn a_release_that_fails_after_the_gate_opened_is_interrupted() {
    let v = run_case("release-fails", 20_000);
    assert_interrupted(&v, "the command may have run");
    assert!(v.interruption.as_deref().unwrap().contains("boom"), "{v:?}");
    assert_eq!(v.peak_mib, Some(10), "the counters were still read");
}

/// The release says it never opened the gate: nothing ran, and `refused` is the verdict that says so.
#[test]
fn a_release_that_found_no_workload_is_refused() {
    let v = run_case("no-process", 20_000);
    assert_eq!(v.verdict, VerdictKind::Refused, "{v:?}");
    let refusal = v.refusal.unwrap();
    assert_eq!(refusal.key, None);
    assert!(
        refusal.reason.contains("no workload process appeared"),
        "{refusal:?}"
    );
    assert_eq!((v.interruption, v.stdout.as_str()), (None, ""));
}

/// Never `disk_limit`: a VM that is gone is not one that hides its files.
#[test]
fn a_vm_that_goes_away_while_the_command_works_is_interrupted() {
    let v = run_case("vm-dies", 20_000);
    assert_interrupted(&v, "VM was gone");
    assert!(
        v.interruption.as_deref().unwrap().contains("ruled out"),
        "{v:?}"
    );
    assert_eq!(v.peak_mib, None);
}

#[test]
fn an_exec_client_ended_by_a_signal_is_interrupted() {
    let v = run_case("client-killed", 20_000);
    assert_interrupted(&v, "ended by signal 9");
    assert_eq!(v.peak_mib, Some(10));
}

/// Never `disk_limit`, and the peak that was read is kept.
#[test]
fn a_vm_gone_right_after_the_counters_is_interrupted_with_its_peak() {
    let v = run_case("vm-gone-after-counters", 20_000);
    assert_interrupted(&v, "VM was gone");
    assert!(
        !v.interruption.as_deref().unwrap().contains("ruled out"),
        "the counters were read: {v:?}"
    );
    assert_eq!(v.peak_mib, Some(10));
}

/// Processes were left when the counters were read: a limit already counted is the verdict, and without
/// one the run is `interrupted`, never the `ok` its exit code would give.
#[test]
fn processes_left_at_the_counters_hide_no_limit_and_never_pass_for_ok() {
    let v = run_case("still-populated-oom", 20_000);
    assert_eq!(v.verdict, VerdictKind::Oom, "{v:?}");
    assert_eq!((v.peak_mib, v.interruption.as_deref()), (Some(10), None));
    assert_kept(&v);
    let v = run_case("still-populated", 20_000);
    assert_interrupted(&v, "ruled out");
    assert_eq!(v.peak_mib, Some(10));
}

#[test]
fn a_timeout_stands_when_the_counters_are_lost() {
    let v = run_case("timeout-counters-lost", 700);
    assert_eq!(v.verdict, VerdictKind::Timeout, "{v:?}");
    assert_eq!((v.peak_mib, v.interruption.as_deref()), (None, None));
    assert_kept(&v);
}

/// Class: what the guest does to the one client that prints its memory. The run is as without it, and still says what the host measured;
/// [`the_run_itself`] looks at that, and that the client is gone.
#[test]
fn a_client_of_the_memory_costs_the_number_alone_and_ends_with_the_run() {
    std::thread::scope(|s| {
        for case in ["", "-hangs", "-ends", "-floods", "-lies"] {
            s.spawn(move || {
                let v = run_case(&format!("timeout-memory{case}"), 5000);
                assert_eq!(v.verdict, VerdictKind::Timeout, "{case}: {v:?}");
                assert!((5000..8000).contains(&v.duration_ms), "{case}: {v:?}");
                assert_kept(&v);
            });
        }
        let v = run_case("later-memory-hangs", 20_000);
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert!(v.duration_ms < 6000, "{v:?}");
    });
}

#[test]
fn only_a_line_that_is_a_number_is_read() {
    let mut printed = &b"0\n18446744073709551615\n+1\n"[..];
    assert_eq!(next_number(&mut printed), Some(0));
    assert_eq!(next_number(&mut printed), Some(u64::MAX));
    assert_eq!(next_number(&mut printed), None);
    let long = [b'1'; 100];
    let mut left = &long[..];
    assert_eq!(next_number(&mut left), None);
    assert_eq!(left.len(), 79, "no more than a number is read");
    for text in [
        "",
        "\n",
        "1",
        " 1\n",
        "1 2\n",
        "99999999999999999999\n",
        "\u{661}\n",
    ] {
        assert_eq!(next_number(&mut text.as_bytes()), None, "{text:?}");
    }
}

/// A `container` whose signature is no longer valid is not started, for a stop neither: it is asked for again until
/// it can be.
#[test]
fn a_stop_that_was_refused_for_a_while_is_asked_for_again() {
    let v = run_case("timeout-refused-a-while", 700);
    assert_eq!(v.verdict, VerdictKind::Timeout, "{v:?}");
    assert_eq!(v.interruption, None, "the VM was stopped");
}

/// The VM would go on for 30 s: the host ends it, and the verdict says so.
#[test]
fn a_run_whose_container_cannot_be_stopped_has_its_vm_ended_by_the_host() {
    let v = run_case("timeout-refused", 700);
    assert_eq!(v.verdict, VerdictKind::Timeout, "{v:?}");
    let said = v.interruption.as_deref().unwrap();
    assert!(said.contains("could not be stopped"), "{said}");
    assert!(said.contains("signature"), "{said}");
    assert!(said.contains("ended by the host"), "{said}");
    assert!(v.duration_ms < 20_000, "{v:?}");
}

/// The host does not guess which of two is the run's: neither gets a signal, and the run says what it leaves.
#[test]
fn with_two_vms_on_the_clone_neither_is_ended_and_the_directory_is_kept() {
    let v = run_case("timeout-two-vms", 700);
    assert_eq!(v.verdict, VerdictKind::Timeout, "{v:?}");
    let said = v.interruption.as_deref().unwrap();
    assert!(said.contains("may still run"), "{said}");
    assert!(v.duration_ms < 20_000, "{v:?}");
}

/// Not a test of its own: a run's sweep over what two dead hosts left, each with its VM up. Without the rig it
/// does nothing.
#[test]
fn the_sweep_itself() {
    let Some(rig) = std::env::var_os(RIG).map(PathBuf::from) else {
        return;
    };
    STAND_IN.set(rig.join("container")).unwrap();
    let mut dead = Command::new("/usr/bin/true").spawn().unwrap();
    dead.wait().unwrap();
    let root = rig.join("work");
    // Where the clone is, without a disk image and with one.
    let shares = [("1", "project"), ("2", "disk/project")].map(|(n, share)| {
        let share = root.join(format!("r{}-{n}-0", dead.id())).join(share);
        std::fs::create_dir_all(&share).unwrap();
        share
    });
    let mut vms = shares.map(|share| {
        Command::new(rig.join("com.apple.Virtualization.VirtualMachine"))
            .args(["--exact", &test_path("the_vm_itself")])
            .stdin(std::fs::File::open(&share).unwrap())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    });
    let started = Instant::now();
    crate::run::remove_orphan_stages(&root, &crate::run::stopping_orphans(root.clone()));
    let took = started.elapsed();
    let ended = vms.each_mut().map(|vm| vm.try_wait().unwrap().is_some());
    for vm in &mut vms {
        let _ = vm.kill();
        let _ = vm.wait();
    }
    assert_eq!(ended, [true, true], "after {took:?}");
    assert_eq!(crate::stage::names_in(&root).unwrap(), [""; 0]);
    // One deadline for both, and not one each.
    assert!(took < Duration::from_secs(9), "{took:?}");
}

/// Class: a `container` that hangs, by what it costs the next run.
#[test]
fn orphans_that_cannot_be_stopped_are_ended_within_one_deadline() {
    let (_t, rig) = rig();
    let said = in_a_process("the_sweep_itself", &rig, "stop-hangs", 700);
    assert_eq!(said.matches("ended by the host").count(), 2, "{said}");
}
