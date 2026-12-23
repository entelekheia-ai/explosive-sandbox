// SPDX-License-Identifier: Apache-2.0
//! The whole of [`ContainerBackend::run`] against a fake `container`: what a run becomes when the
//! container, its counters or the host's client goes away under it.
//!
//! The backend finds `container` through `PATH`, so each run happens in a process of its own: this test
//! binary again, on [`the_run_itself`], with a `PATH` whose first directory holds the fake and whose
//! others hold no `container` at all. No test changes its own environment. The VM is a copy of this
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
case "$*" in
"system status") echo "status running" ;;
"image ls") printf 'NAME TAG DIGEST\nalpine latest abc\n' ;;
"run -d "*)
  for a; do case $a in type=bind,source=*) c=${a#type=bind,source=}; c=${c%,target=*} ;; esac; done
  echo "$c" > "$d/clone"
  "$d/com.apple.Virtualization.VirtualMachine" --exact "$ES_FAKE_VM_TEST" < "$c" > /dev/null 2>&1 &
  echo $! > "$d/vm.pid" ;;
"stop "*) end_vm ;;
*"mkdir sup work"*) ;;
"exec --user "*)
  until [ -e "$d/gate" ]; do up || exit 137; sleep 0.02; done
  echo partial
  echo ran > "$(cat "$d/clone")/ran.txt"
  case $ES_FAKE_CASE in
  vm-dies) end_vm; exit 137 ;;
  client-killed) kill -9 $$ ;;
  release-fails | timeout-*) until [ -e "$d/killed" ]; do up || exit 137; sleep 0.02; done; exit 137 ;;
  esac ;;
*"echo go > "*)
  case $ES_FAKE_CASE in
  no-process) echo 'no workload process appeared' >&2; exit "$ES_FAKE_NO_PROCESS" ;;
  release-fails) : > "$d/gate"; sleep 0.5; echo boom >&2; exit 1 ;;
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

/// Not a test of its own: the process [`run_case`] starts, which runs the backend and leaves the verdict
/// in the rig. Without the rig it does nothing.
#[test]
fn the_run_itself() {
    let Some(rig) = std::env::var_os(RIG).map(PathBuf::from) else {
        return;
    };
    let run = spec(
        std::env::var("ES_FAKE_TIMEOUT_MS")
            .unwrap()
            .parse()
            .unwrap(),
    );
    let backend = ContainerBackend::new("alpine");
    let enforced = backend.enforced(&run);
    let stage = Stage::create(&rig.join("work"), "fake", None, &run.files, None, 65536).unwrap();
    let starts = std::cell::Cell::new(0);
    let verdict = match backend.run(&run, &stage, &|| starts.set(starts.get() + 1)) {
        Ok(r) => Verdict::finished(&r.observations, backend.id(), enforced, r.outcome),
        Err(r) => Verdict::refused(r, Some(backend.id()), Some(enforced)),
    };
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

/// Runs the backend with the fake misbehaving as `case` says, and returns the verdict, whose `enforced`
/// it checks. The container was stopped exactly once, its VM is gone, and the start of the command was told
/// once, or never when the release did not say that it started.
fn run_case(case: &str, timeout_ms: u64) -> Verdict {
    let t = tempfile::tempdir().unwrap();
    let rig = std::fs::canonicalize(t.path()).unwrap();
    let bin = rig.join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(bin.join("container"), FAKE).unwrap();
    std::fs::set_permissions(
        bin.join("container"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    for system in ["/usr/bin/container", "/bin/container"] {
        assert!(!Path::new(system).exists(), "{system} would be reachable");
    }
    let me = std::env::current_exe().unwrap();
    std::fs::copy(&me, rig.join("com.apple.Virtualization.VirtualMachine")).unwrap();

    let out = Command::new(&me)
        .args(["--exact", &test_path("the_run_itself")])
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env(RIG, &rig)
        .env("ES_FAKE_CASE", case)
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

    let calls = std::fs::read_to_string(rig.join("calls")).unwrap();
    let stops = calls.lines().filter(|l| l.starts_with("stop ")).count();
    assert_eq!(stops, 1, "{case}: {calls}");
    let vm: libc::pid_t = std::fs::read_to_string(rig.join("vm.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // SAFETY: signal 0 only asks whether the process exists.
    assert_eq!(unsafe { libc::kill(vm, 0) }, -1, "{case}: the VM is left");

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
