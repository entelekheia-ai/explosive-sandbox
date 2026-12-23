// SPDX-License-Identifier: Apache-2.0
//! The one function that takes a spec to a verdict. The CLI's `run` and the MCP server's `sandbox_run`
//! both call it, so a spec yields the same verdict whichever way it arrives.

use std::ops::Deref;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::backend::Backend;
use crate::backend::container::{self, ContainerBackend};
use crate::backend::native::NativeBackend;
use crate::context::RunContext;
use crate::data;
use crate::policy::{ContainerService, Policy, Refusal, ResolvedRun};
use crate::queue::{Queue, QueueError};
use crate::spec::{BackendId, DiskMode};
use crate::stage::Stage;
use crate::stage::image;
use crate::state::QueueEntry;
use crate::verdict::Verdict;

/// The shortest a run waits for a queue slot, whatever its own timeout: a short timeout bounds the
/// run, not the line it stands in.
const MIN_QUEUE_WAIT: Duration = Duration::from_secs(60);

/// The queue wait a run with `timeout_ms` is given: its timeout, and at least [`MIN_QUEUE_WAIT`].
fn queue_wait(timeout_ms: u64) -> Duration {
    Duration::from_millis(timeout_ms).max(MIN_QUEUE_WAIT)
}

/// Takes spec text to a verdict: reads it, checks it against the policy at `policy_path`, waits for a
/// queue slot, stages the run, probes the backend, runs it, and builds the verdict.
///
/// Never fails: every way a request can end without running is a `refused` verdict whose refusal
/// says why, with `backend` and `enforced` set once the backend was chosen. A policy or data directory
/// that does not exist is refused naming `setup`. `queuedMs` is the queue wait plus, for `macos-native`,
/// the wait for the per-user native lock. Blocks for as long as the run and its queue wait take; the
/// queue wait is bounded by the run's timeout (at least 60 s) and past it the run is refused naming the
/// queue. A data directory, `policy.json` or `launchers/` that another user owns or that group or
/// others can write to is refused naming the path. `context` names the run in the queue and names its stage.
pub fn run_text(text: &str, policy_path: &Path, context: &RunContext) -> Verdict {
    run_text_unless(text, policy_path, context, &|| false)
}

/// [`run_text`] that gives up when `cancelled()` is true: while waiting in the queue, before the
/// stage and before the run. A cancelled run is a `refused` verdict that no one reads, and it never
/// takes a slot it was still waiting for.
pub fn run_text_unless(
    text: &str,
    policy_path: &Path,
    context: &RunContext,
    cancelled: &dyn Fn() -> bool,
) -> Verdict {
    // Before the policy is parsed: a file another user can write is not read at all.
    if let Ok(d) = data::data_dir()
        && let Err(refusal) = data::check_private(&data::canonical(&d))
    {
        return Verdict::refused(refusal, None, None);
    }
    let (policy, run) = match crate::validate_text(text, policy_path) {
        Ok(ok) => ok,
        Err(refusal) => return Verdict::refused(refusal, None, None),
    };
    let wait = queue_wait(run.limits.timeout_ms);
    let data = match data::data_dir() {
        Ok(d) => data::canonical(&d),
        Err(refusal) => return Verdict::refused(refusal, None, None),
    };
    match run.backend {
        BackendId::MacosNative => {
            let backend = NativeBackend::new(data.clone());
            drive(
                &backend,
                &policy,
                &run,
                context,
                &data,
                wait,
                cancelled,
                |id| {
                    let started = Instant::now();
                    // The per-user native lock gets the same wait as the queue, and the same cancellation.
                    let stage = backend.stage_until(
                        id,
                        run.project.as_deref(),
                        &run.files,
                        run.cwd.as_deref(),
                        run.limits.output_bytes,
                        &policy.masks,
                        Some(started + wait),
                        cancelled,
                    )?;
                    Ok((stage, elapsed_ms(started)))
                },
            )
        }
        BackendId::AppleContainer => {
            let image = run
                .image
                .clone()
                .unwrap_or_else(|| policy.images.default.clone());
            // `validate_text` refused an unknown variable already; `Refuse` is the stricter value.
            let service = ContainerService::effective(&policy).unwrap_or(ContainerService::Refuse);
            let backend = ContainerBackend::new(image).with_service(service);
            drive(
                &backend,
                &policy,
                &run,
                context,
                &data,
                wait,
                cancelled,
                |id| {
                    let stage =
                        container_stage(&data, id, &run, &policy, &container::stop_run_container)?;
                    Ok((Box::new(stage), 0))
                },
            )
        }
    }
}

/// Builds the stage of a container run under `<data>/work/container/`, after removing the stages that
/// runs whose host died left there ([`remove_orphan_stages`], with `stop` for their containers).
fn container_stage(
    data: &Path,
    id: &str,
    run: &ResolvedRun,
    policy: &Policy,
    stop: &dyn Fn(&str),
) -> Result<Stage, Refusal> {
    let root = data::container_root(data);
    remove_orphan_stages(&root, stop);
    if run.limits.disk == DiskMode::Hard {
        return Stage::create_masked_on_image(
            &root,
            id,
            run.project.as_deref(),
            &run.files,
            run.cwd.as_deref(),
            run.limits.output_bytes,
            &policy.masks,
            run.limits.disk_mib,
        );
    }
    Stage::create_masked(
        &root,
        id,
        run.project.as_deref(),
        &run.files,
        run.cwd.as_deref(),
        run.limits.output_bytes,
        &policy.masks,
    )
}

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Whether the host that made the run directory or queue waiting file `name` (a run's
/// [`local_name`](RunContext::local_name)) may still run: its pid names a
/// live process. A pid reused since by another process keeps the stage until that process ends too —
/// a stage kept too long is a leak, and one removed under a live run breaks it. Neither the process's
/// start time nor the name's timestamp is compared: both are wall-clock, and a clock stepped back would
/// make a live host look like a reused pid. The form
/// `r<pid>-<nanos hex>-<counter>` is what versions up to 0.1.2 left behind. `None` for any other name:
/// such a directory is never touched.
pub(crate) fn owner_alive(name: &str) -> Option<bool> {
    let mut parts = name.strip_prefix('r')?.split('-');
    let pid: libc::pid_t = parts.next()?.parse().ok()?;
    let (second, third) = (parts.next()?, parts.next()?);
    let compact_when = |s: &str| {
        s.len() == 25
            && s.bytes().enumerate().all(|(i, b)| match i {
                8 => b == b'T',
                24 => b == b'Z',
                _ => b.is_ascii_digit(),
            })
    };
    let current = second.parse::<u64>().is_ok() && compact_when(third);
    let old = u128::from_str_radix(second, 16).is_ok() && third.parse::<u64>().is_ok();
    if !(current || old) || parts.next().is_some() || pid <= 0 {
        return None;
    }
    // SAFETY: signal 0 checks existence and permission only.
    let alive = unsafe { libc::kill(pid, 0) } == 0
        || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    Some(alive)
}

/// Removes every run directory under `root` whose host is gone ([`owner_alive`] is `Some(false)`):
/// a CLI or MCP process killed in the middle of a run leaves its stage behind. For each, `stop` is
/// called with the run id first, so a container the dead host started does not run on unwatched; then
/// the images a dead run left attached are detached ([`detach_orphan_images`]), so the
/// removal does not descend into a mounted volume. A directory whose host still runs, or whose name is
/// not a run id, is left alone. Best effort: a directory that cannot be removed now is tried again by
/// the next run, and a failed listing of the attached images skips the detaching.
fn remove_orphan_stages(root: &Path, stop: &dyn Fn(&str)) {
    let Ok(names) = crate::stage::names_in(root) else {
        return;
    };
    let dead: Vec<_> = names
        .into_iter()
        .filter(|n| owner_alive(n) == Some(false))
        .collect();
    for name in &dead {
        stop(name);
    }
    if !dead.is_empty()
        && let Ok(attached) = image::attached()
    {
        detach_orphan_images(root, &attached, &|target| {
            let _ = image::detach(target);
        });
    }
    for name in &dead {
        let _ = crate::stage::remove_in(root, name);
    }
}

/// Detaches, by calling `detach` once with a target, every image in `attached` (what `hdiutil info`
/// lists) that a dead run left under `root`: its backing file is exactly
/// `<root>/<id>/`[`IMAGE_FILE`](crate::stage::image::IMAGE_FILE) or one of its mount points is exactly
/// `<root>/<id>/`[`MOUNT_DIR`](crate::stage::image::MOUNT_DIR), and [`owner_alive`] of `<id>` is
/// `Some(false)`. Paths are compared, never resolved.
///
/// The target is the dead run's mount point when the image is mounted there; else the image's first
/// mount point when it is mounted elsewhere; else, for an image attached but not mounted, its device.
/// A mount point is preferred because device numbers are reused at once: a device read from an
/// earlier listing may by now belong to a live run's image (possibly of another host), whereas
/// `hdiutil detach <path>` refuses a path that is not a mount point, even with `-force`.
fn detach_orphan_images(root: &Path, attached: &[image::Attached], detach: &dyn Fn(&str)) {
    let dead_run = |path: &Path, leaf: &str| {
        let Some(run) = path.parent() else {
            return false;
        };
        run.parent() == Some(root)
            && path.file_name().is_some_and(|f| f == leaf)
            && run
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|id| owner_alive(id) == Some(false))
    };
    for a in attached {
        let dead_mount = a
            .mount_points
            .iter()
            .find(|m| dead_run(m, image::MOUNT_DIR));
        let target = if let Some(m) = dead_mount {
            m.to_str()
        } else if dead_run(&a.image_path, image::IMAGE_FILE) {
            a.mount_points
                .first()
                .map_or(Some(a.device.as_str()), |m| m.to_str())
        } else {
            continue;
        };
        if let Some(target) = target {
            detach(target);
        }
    }
}

/// Probes, queues, stages and runs; a failure before the run starts is a refused verdict. `make_stage` returns the stage
/// and the milliseconds it spent waiting for a lock, which count as queue time.
#[allow(clippy::too_many_arguments)]
fn drive<B, S>(
    backend: &B,
    policy: &Policy,
    run: &ResolvedRun,
    context: &RunContext,
    data: &Path,
    wait: Duration,
    cancelled: &dyn Fn() -> bool,
    make_stage: impl FnOnce(&str) -> Result<(S, u64), Refusal>,
) -> Verdict
where
    B: Backend,
    S: Deref<Target = Stage>,
{
    let enforced = backend.enforced(run);
    let refused = |r: Refusal| Verdict::refused(r, Some(backend.id()), Some(enforced));
    // Before the queue and the stage: a backend that cannot run must not wait, take the native lock,
    // or clone a project.
    if let Err(r) = backend.probe() {
        return refused(r);
    }
    let queue = Queue::new(
        data::queue_dir(data),
        policy.queue.memory_budget_mib,
        policy.queue.max_concurrent,
    );
    let entry = QueueEntry::waiting(context, backend.id(), run.limits.memory_mib);
    let deadline = Instant::now() + wait;
    let (_slot, queue_ms) = match queue.acquire_unless(&entry, Some(deadline), cancelled) {
        Ok(got) => got,
        Err(QueueError::TimedOut) => {
            return refused(Refusal::unkeyed(format!(
                "queue wait ended after {:.1} s without a free slot",
                wait.as_secs_f64()
            )));
        }
        Err(e) => return refused(Refusal::unkeyed(e.to_string())),
    };
    if cancelled() {
        return refused(Refusal::unkeyed("cancelled before the stage"));
    }
    let (stage, lock_ms) = match make_stage(&context.local_name) {
        Ok(got) => got,
        Err(r) => return refused(r),
    };
    if cancelled() {
        return refused(Refusal::unkeyed("cancelled before the run"));
    }
    match backend.run(run, &stage) {
        Ok(mut report) => {
            report.outcome.queued_ms = queue_ms.saturating_add(lock_ms);
            Verdict::finished(&report.observations, backend.id(), enforced, report.outcome)
        }
        Err(r) => refused(r),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::backend::RunReport;
    use crate::policy::ResolvedLimits;
    use crate::spec::NetworkProfile;
    use crate::verdict::{
        Enforced, FilesystemEnforcement, NetworkEnforcement, Strength, TreeEnforcement, VerdictKind,
    };

    fn context() -> RunContext {
        RunContext::mint(crate::state::Entry::Cli, None)
    }

    fn run_id() -> String {
        context().local_name
    }

    /// A run directory of `pid` as versions up to 0.1.2 named it, made at the time `nanos`.
    fn id_of(pid: u32, nanos: u128) -> String {
        format!("r{pid}-{nanos:x}-0")
    }

    fn now_nanos() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    }

    /// A process killed in the middle of a container run leaves its stage, and its container, behind.
    /// The next run removes the stage of a host that is gone, and stops its container first; it never
    /// touches the stage of a pid still running — whatever its timestamp says, so a clock stepped back
    /// never makes a live run's stage an orphan — nor a directory that is not a run's.
    #[test]
    fn orphan_stages_go_and_live_ones_stay() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        let orphan = id_of(dead, now_nanos());
        let live = run_id();
        let old_clock = id_of(std::process::id(), 0);
        let foreign = "not-a-run".to_owned();
        for name in [&orphan, &live, &old_clock, &foreign] {
            std::fs::create_dir_all(root.join(name).join("project/deep")).unwrap();
            std::fs::write(root.join(name).join("project/deep/f"), "x").unwrap();
        }

        let stopped = std::cell::RefCell::new(Vec::new());
        remove_orphan_stages(root, &|id| stopped.borrow_mut().push(id.to_owned()));

        let mut left = crate::stage::names_in(root).unwrap();
        left.sort();
        let mut want = vec![live.clone(), old_clock, foreign];
        want.sort();
        assert_eq!(left, want);
        assert_eq!(stopped.into_inner(), vec![orphan]);
    }

    /// The orphan sweep is part of building every container stage: the stage a dead host left is gone
    /// once the next container run has its own, and the dead run's container was stopped first.
    #[test]
    fn the_next_container_stage_sweeps_the_orphans() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path();
        let root = data::container_root(data);
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        let orphan = id_of(dead, now_nanos());
        std::fs::create_dir_all(root.join(&orphan).join("project")).unwrap();

        let stopped = std::cell::RefCell::new(Vec::new());
        let id = run_id();
        let stage = container_stage(data, &id, &resolved(), &Policy::default(), &|id| {
            stopped.borrow_mut().push(id.to_owned())
        })
        .unwrap();

        assert_eq!(crate::stage::names_in(&root).unwrap(), [id]);
        assert_eq!(stage.root(), root.join(stage.root().file_name().unwrap()));
        assert_eq!(stopped.into_inner(), vec![orphan]);
    }

    #[test]
    fn only_a_run_id_has_an_owner() {
        assert_eq!(owner_alive(&run_id()), Some(true));
        // A pid this user may not signal (launchd, root's) is alive all the same: EPERM is not ESRCH.
        assert_eq!(owner_alive(&id_of(1, now_nanos())), Some(true));
        for name in [
            "",
            "r",
            "r12",
            "rx-1-0",
            "r12-zz-0",
            "r12-1-0-extra",
            "r0-1-0",
            "r0-1-20261210T140311123456789Z",
            "r12-1-20261210T140311123456789",
            "r12-1-20261210X140311123456789Z",
            "q12-1-0",
        ] {
            assert_eq!(owner_alive(name), None, "{name}");
        }
    }

    /// A backend whose probe fails; its `run` must never be reached.
    struct Unprobed;

    impl Backend for Unprobed {
        fn id(&self) -> BackendId {
            BackendId::AppleContainer
        }
        fn probe(&self) -> Result<(), Refusal> {
            Err(Refusal::keyed("setup", "not set up"))
        }
        fn enforced(&self, _: &ResolvedRun) -> Enforced {
            Enforced {
                memory: Strength::Hard,
                network: NetworkEnforcement::Blocked,
                filesystem: FilesystemEnforcement::Clone,
                pids: Strength::Hard,
                disk: Strength::Soft,
                tree: TreeEnforcement::Contained,
            }
        }
        fn run(&self, _: &ResolvedRun, _: &Stage) -> Result<RunReport, Refusal> {
            panic!("a backend whose probe failed was run");
        }
    }

    fn resolved() -> ResolvedRun {
        ResolvedRun {
            argv: vec!["true".into()],
            project: None,
            files: BTreeMap::from([("a".into(), "b".into())]),
            cwd: None,
            env: BTreeMap::new(),
            backend: BackendId::AppleContainer,
            network: NetworkProfile::Offline,
            image: Some("alpine".into()),
            limits: ResolvedLimits {
                memory_mib: 64,
                timeout_ms: 1000,
                output_bytes: 1024,
                pids: 8,
                cpus: 1,
                disk_mib: 64,
                disk: crate::spec::DiskMode::Soft,
            },
        }
    }

    #[test]
    fn a_failed_probe_refuses_before_the_queue_and_the_stage() {
        let t = tempfile::tempdir().unwrap();
        let v = drive(
            &Unprobed,
            &Policy::default(),
            &resolved(),
            &context(),
            t.path(),
            Duration::from_secs(1),
            &|| false,
            |_| -> Result<(Box<Stage>, u64), Refusal> { panic!("a stage was built") },
        );
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert_eq!(v.refusal.unwrap().key.as_deref(), Some("setup"));
        assert_eq!(v.backend, Some(BackendId::AppleContainer));
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        assert!(!data::queue_dir(t.path()).exists(), "the queue was touched");
    }

    #[test]
    fn a_missing_policy_is_refused_naming_setup_with_no_backend() {
        let t = tempfile::tempdir().unwrap();
        let v = run_text(
            r#"{"argv":["true"],"files":{"a":"b"}}"#,
            &t.path().join("policy.json"),
            &context(),
        );
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert_eq!(v.refusal.unwrap().key.as_deref(), Some("setup"));
        assert_eq!(v.backend, None);
    }

    /// A backend that probes fine and must not run: the tests below end in the queue.
    struct Probed;

    impl Backend for Probed {
        fn id(&self) -> BackendId {
            BackendId::AppleContainer
        }
        fn probe(&self) -> Result<(), Refusal> {
            Ok(())
        }
        fn enforced(&self, r: &ResolvedRun) -> Enforced {
            Unprobed.enforced(r)
        }
        fn run(&self, _: &ResolvedRun, _: &Stage) -> Result<RunReport, Refusal> {
            panic!("a run that never got a slot was run");
        }
    }

    fn no_stage(_: &str) -> Result<(Box<Stage>, u64), Refusal> {
        panic!("a stage was built for a run that never got a slot");
    }

    /// Holds the only slot of `dir`'s queue, as another process would.
    fn hold_only_slot(dir: &Path) -> crate::queue::Slot {
        let policy = Policy::default();
        let (slot, _) = Queue::new(data::queue_dir(dir), policy.queue.memory_budget_mib, 1)
            .acquire(
                &QueueEntry::waiting(&context(), BackendId::AppleContainer, 1),
                None,
            )
            .unwrap();
        slot
    }

    /// The stage directory is what ties a run's files to its records.
    #[test]
    fn the_stage_is_named_by_the_runs_local_name() {
        let t = tempfile::tempdir().unwrap();
        let context = context();
        let got = std::cell::RefCell::new(String::new());
        let v = drive(
            &Probed,
            &Policy::default(),
            &resolved(),
            &context,
            t.path(),
            Duration::from_secs(1),
            &|| false,
            |id| -> Result<(Box<Stage>, u64), Refusal> {
                got.replace(id.to_owned());
                Err(Refusal::unkeyed("enough"))
            },
        );
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        assert_eq!(got.into_inner(), context.local_name);
    }

    fn one_slot_policy() -> Policy {
        let mut policy = Policy::default();
        policy.queue.max_concurrent = 1;
        policy
    }

    #[test]
    fn a_queue_wait_past_its_deadline_is_refused_naming_the_queue() {
        let t = tempfile::tempdir().unwrap();
        let _held = hold_only_slot(t.path());
        let started = Instant::now();
        let v = drive(
            &Probed,
            &one_slot_policy(),
            &resolved(),
            &context(),
            t.path(),
            Duration::from_millis(300),
            &|| false,
            no_stage,
        );
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert!(v.refusal.unwrap().reason.contains("queue"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_cancelled_run_leaves_the_queue_and_never_takes_the_slot() {
        let t = tempfile::tempdir().unwrap();
        let held = hold_only_slot(t.path());
        let flag = std::sync::atomic::AtomicBool::new(false);
        let v = std::thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                drive(
                    &Probed,
                    &one_slot_policy(),
                    &resolved(),
                    &context(),
                    t.path(),
                    Duration::from_secs(60),
                    &|| flag.load(Ordering::Relaxed),
                    no_stage,
                )
            });
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::Relaxed);
            let v = waiter.join().unwrap();
            drop(held);
            v
        });
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert!(v.refusal.unwrap().reason.contains("cancelled"));
        let queue = data::queue_dir(t.path());
        let slot = std::fs::read_to_string(queue.join("slot-0")).unwrap();
        let slot: crate::state::StoredEntry = serde_json::from_str(&slot).unwrap();
        assert_eq!(
            slot.data["ceilingMiB"], 1,
            "the cancelled run wrote its entry"
        );
        let waiting = crate::stage::names_in(&queue.join("waiting")).unwrap();
        assert!(
            waiting.is_empty(),
            "the cancelled run left {waiting:?} behind"
        );
    }
}

#[cfg(test)]
mod hard_disk_tests;
