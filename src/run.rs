// SPDX-License-Identifier: Apache-2.0
//! The one function that takes a spec to a verdict. The CLI's `run` and the MCP server's `sandbox_run`
//! both call it, so a spec yields the same verdict whichever way it arrives.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::backend::Stop;
use crate::backend::container::{self, ContainerBackend};
use crate::backend::native::NativeBackend;
use crate::certificate;
use crate::context::{RunContext, owner_alive};
use crate::data;
use crate::drive::{Ended, drive};
use crate::machine;
use crate::packages::Managers;
use crate::policy::{ContainerService, Policy, Refusal, ResolvedRun};
use crate::spec::{BackendId, DiskMode, RunSpec};
use crate::stage::image;
use crate::stage::{Stage, millis};
use crate::verdict::Verdict;

/// The shortest a run waits for a queue slot, whatever its own timeout: a short timeout bounds the
/// run, not the line it stands in.
const MIN_QUEUE_WAIT: Duration = Duration::from_secs(60);

/// The queue wait a run with `timeout_ms` is given: its timeout, and at least [`MIN_QUEUE_WAIT`].
fn queue_wait(timeout_ms: u64) -> Duration {
    Duration::from_millis(timeout_ms).max(MIN_QUEUE_WAIT)
}

/// Takes spec text to a verdict, and to what is known of the files it ran on: reads it, checks it against the policy at `policy_path`, waits for a
/// queue slot, stages the run, probes the backend, runs it, and builds the verdict.
///
/// Never fails: every way a request can end without running is a `refused` verdict whose refusal
/// says why, with `backend` and `enforced` set once the backend was chosen. A policy or data directory
/// that does not exist is refused naming `setup`. `queuedMs` is the queue wait plus, for `macos-native`,
/// the wait for the per-user native lock, which comes first, and for what the native run before left. Blocks for as long as the run and its queue wait take; the
/// queue wait is bounded by the run's timeout (at least 60 s) and past it the run is refused naming the
/// queue. A data directory, `policy.json` or `launchers/` that another user owns or that group or
/// others can write to is refused naming the path. `context` names the run in the queue and names its stage.
///
/// It ends when `stop()` says that someone wants it to: as a `refused` verdict while its command has not run, and it then never takes a
/// slot it was still waiting for; as an `interrupted` one after.
pub fn run_text(
    text: &str,
    policy_path: &Path,
    context: &RunContext,
    stop: &dyn Fn() -> Option<Stop>,
) -> Ended {
    let cancelled: &dyn Fn() -> bool = &|| stop().is_some();
    // Before the policy is parsed: a file another user can write is not read at all.
    if let Ok(d) = data::data_dir()
        && let Err(refusal) = data::check_private(&data::canonical(&d))
    {
        return Verdict::refused(refusal, None, None).into();
    }
    let once = context.allowed_once.as_deref();
    let (policy, run) = match crate::document::validate_with(text, policy_path, once) {
        Ok(ok) => ok,
        Err(refusal) => return Verdict::refused(refusal, None, None).into(),
    };
    let wait = queue_wait(run.limits.timeout_ms);
    let data = match data::data_dir() {
        Ok(d) => data::canonical(&d),
        Err(refusal) => return Verdict::refused(refusal, None, None).into(),
    };
    // The same text that was just read into a spec.
    let spec_hash = serde_json::from_str::<RunSpec>(text)
        .ok()
        .map(|spec| certificate::spec_hash(&spec));
    let mut ended = match run.backend {
        BackendId::MacosNative => {
            let backend = NativeBackend::new(data.clone());
            let make_stage = |id: &str, lock: Option<File>| {
                let started = Instant::now();
                let stage = backend.stage_under(
                    lock.expect("the lock the backend asked for"),
                    id,
                    run.project.as_deref(),
                    &run.files,
                    run.cwd.as_deref(),
                    &policy.masks,
                )?;
                named_still(context, &run)?;
                stage.leave_to(data::trash_dir(&data));
                let waited = started.elapsed().saturating_sub(stage.built());
                hash_stage(&stage, context, cancelled);
                Ok((stage, millis(waited)))
            };
            drive(
                &backend, &policy, &run, context, &data, machine, wait, stop, make_stage,
            )
        }
        BackendId::AppleContainer => {
            let image = run
                .image
                .clone()
                .unwrap_or_else(|| policy.images.default.clone());
            // `validate_text` refused an unknown variable already; `Refuse` is the stricter value.
            let service = ContainerService::effective(&policy).unwrap_or(ContainerService::Refuse);
            let backend = ContainerBackend::new(image)
                .with_service(service)
                .with_project_of(context);
            let make_stage = |id: &str, _: Option<File>| {
                let orphans = stopping_orphans(data::container_root(&data));
                let stage = container_stage(&data, id, &run, &policy, &orphans)?;
                named_still(context, &run)?;
                stage.leave_to(data::trash_dir(&data));
                std::thread::scope(|scope| {
                    // It takes 0.05 s, and the files are read meanwhile.
                    scope.spawn(|| backend.note_image());
                    hash_stage(&stage, context, cancelled);
                });
                Ok((Box::new(stage), 0))
            };
            drive(
                &backend, &policy, &run, context, &data, machine, wait, stop, make_stage,
            )
        }
    };
    if let Some(provenance) = &mut ended.provenance {
        provenance.spec_hash = spec_hash;
        provenance.folder = run.project.clone();
    }
    ended
}

/// Ends the container of the run it is called with, whose directory is in `root`, and says whether it is gone. All the
/// calls share one deadline for asking `container`, which begins now.
pub(crate) fn stopping_orphans(root: PathBuf) -> impl Fn(&str) -> bool {
    let by = Instant::now() + container::ORPHANS_DEADLINE;
    move |id| container::stop_run_container(id, &root.join(id), by)
}

/// Builds the stage of a container run under `<data>/work/container/`, after removing the stages that
/// runs whose host died left there ([`remove_orphan_stages`], with `stop` for their containers).
fn container_stage(
    data: &Path,
    id: &str,
    run: &ResolvedRun,
    policy: &Policy,
    stop: &dyn Fn(&str) -> bool,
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
        &policy.masks,
    )
}

/// Refuses a run whose project was given its name before the wait, and has another by now that it is copied: the record would join the two.
fn named_still(context: &RunContext, run: &ResolvedRun) -> Result<(), Refusal> {
    match &run.project {
        Some(project) if !context.is_named_by(project) => Err(Refusal::unkeyed(format!(
            "project {} has another name or repository than when the run was asked for: ask again",
            project.display()
        ))),
        _ => Ok(()),
    }
}

/// Hashes what `stage` holds and composes the members that fix it, before the run changes it.
fn hash_stage(stage: &Stage, context: &RunContext, cancelled: &dyn Fn() -> bool) {
    stage.hash(&Managers::of_user(), cancelled);
    stage.members(context.subject(), cancelled);
}

/// Removes every run directory under `root` whose host is gone ([`owner_alive`] is `Some(false)`):
/// a CLI or MCP process killed in the middle of a run leaves its stage behind. So does a run whose container could not
/// be ended ([`crate::stage::was_kept`]), and its host may go on. For each, `stop` is
/// called with the run id first, so a container left there does not run on unwatched, and says whether it is
/// gone: the directory and the image of one that is still up are left for the next run, which stops it again. Then
/// the images the others left attached are detached ([`detach_orphan_images`]), so the
/// removal does not descend into a mounted volume. A directory whose host still runs, or whose name is
/// not a run id, is left alone. Best effort: a directory that cannot be removed now is tried again by
/// the next run, and a failed listing of the attached images skips the detaching.
pub(crate) fn remove_orphan_stages(root: &Path, stop: &dyn Fn(&str) -> bool) {
    let Ok(names) = crate::stage::names_in(root) else {
        return;
    };
    let dead: Vec<String> = names
        .into_iter()
        .filter(|n| owner_alive(n).is_some_and(|alive| !alive || crate::stage::was_kept(root, n)))
        .filter(|name| stop(name))
        .collect();
    if !dead.is_empty()
        && let Ok(attached) = image::attached()
    {
        detach_orphan_images(root, &dead, &attached, &|target| {
            let _ = image::detach(target);
        });
    }
    for name in &dead {
        let _ = crate::stage::remove_in(root, name);
    }
}

/// Detaches, by calling `detach` once with a target, every image in `attached` (what `hdiutil info`
/// lists) that one of the runs `dead` left under `root`: its backing file is exactly
/// `<root>/<id>/`[`IMAGE_FILE`](crate::stage::image::IMAGE_FILE) or one of its mount points is exactly
/// `<root>/<id>/`[`MOUNT_DIR`](crate::stage::image::MOUNT_DIR), with `<id>` in `dead`. Paths are
/// compared, never resolved.
///
/// The target is the dead run's mount point when the image is mounted there; else the image's first
/// mount point when it is mounted elsewhere; else, for an image attached but not mounted, its device.
/// A mount point is preferred because device numbers are reused at once: a device read from an
/// earlier listing may by now belong to a live run's image (possibly of another host), whereas
/// `hdiutil detach <path>` refuses a path that is not a mount point, even with `-force`.
fn detach_orphan_images(
    root: &Path,
    dead: &[String],
    attached: &[image::Attached],
    detach: &dyn Fn(&str),
) {
    let dead_run = |path: &Path, leaf: &str| {
        dead.iter()
            .any(|id| path == root.join(id).join(leaf).as_path())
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::policy::ResolvedLimits;
    use crate::spec::NetworkProfile;
    use crate::verdict::VerdictKind;

    fn context() -> RunContext {
        RunContext::mint(crate::state::Entry::Cli, None, false)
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
        remove_orphan_stages(root, &|id| {
            stopped.borrow_mut().push(id.to_owned());
            false
        });
        assert!(root.join(&orphan).exists(), "its container is still up");
        remove_orphan_stages(root, &|_| true);

        let mut left = crate::stage::names_in(root).unwrap();
        left.sort();
        let mut want = vec![live.clone(), old_clock, foreign];
        want.sort();
        assert_eq!(left, want);
        assert_eq!(stopped.into_inner(), vec![orphan]);
    }

    /// Class: the host of a run whose container could not be ended lives on, as the MCP server does. The run's directory
    /// is there for the next sweep, and with it what the container may still write.
    #[test]
    fn a_stage_that_was_kept_is_swept_while_its_host_lives() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let id = run_id();
        let files = BTreeMap::from([("a".into(), "b".into())]);
        let stage = Stage::create_masked(root, &id, None, &files, None, &[]).unwrap();
        stage.keep();
        remove_orphan_stages(root, &|_| panic!("the run is not over"));
        drop(stage);
        assert!(root.join(&id).join("project/a").exists());
        remove_orphan_stages(root, &|_| false);
        assert!(root.join(&id).join("project/a").exists());
        remove_orphan_stages(root, &|_| true);
        assert!(!root.join(&id).exists());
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
            stopped.borrow_mut().push(id.to_owned());
            true
        })
        .unwrap();

        assert_eq!(crate::stage::names_in(&root).unwrap(), [id]);
        assert_eq!(stage.root(), root.join(stage.root().file_name().unwrap()));
        assert_eq!(stopped.into_inner(), vec![orphan]);
    }

    #[test]
    fn a_missing_policy_is_refused_naming_setup_with_no_backend() {
        let t = tempfile::tempdir().unwrap();
        let v = run_text(
            r#"{"argv":["true"],"files":{"a":"b"}}"#,
            &t.path().join("policy.json"),
            &context(),
            &|| None,
        )
        .verdict;
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert_eq!(v.refusal.unwrap().key.as_deref(), Some("setup"));
        assert_eq!(v.backend, None);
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
}

#[cfg(test)]
mod hard_disk_tests;
