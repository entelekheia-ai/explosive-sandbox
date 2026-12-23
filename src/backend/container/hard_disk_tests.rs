// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the container backend's hard disk mode: the builder and the `enforced` claim.

use std::path::PathBuf;

use super::*;
use crate::policy::ResolvedLimits;
use crate::spec::DiskMode;

fn run(disk: DiskMode) -> ResolvedRun {
    ResolvedRun {
        argv: vec!["sh".into(), "-c".into(), "true".into()],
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
            disk_mib: 64,
            disk,
        },
    }
}

/// A hard run is built, not refused: the stage hands the builder the project directory inside the
/// mounted image, and the builder binds whatever directory it is given exactly as it binds a clone.
#[test]
fn a_hard_run_is_built_like_a_soft_one_on_the_directory_it_is_given() {
    let dir = PathBuf::from("/data/work/container/r1-a-0/disk/project");
    let hard = invocations(&run(DiskMode::Hard), "es-r1", &dir, None)
        .unwrap_or_else(|r| panic!("a hard run was refused: {r:?}"));
    let soft = invocations(&run(DiskMode::Soft), "es-r1", &dir, None).unwrap();
    assert_eq!(hard, soft);
    assert!(
        hard[START]
            .iter()
            .any(|a| a == "type=bind,source=/data/work/container/r1-a-0/disk/project,target=/work"),
        "{:?}",
        hard[START]
    );
}

/// The verdict claims `disk: hard` exactly for a hard run, and nothing else changes with the mode.
#[test]
fn enforced_disk_follows_the_runs_mode() {
    let b = ContainerBackend::new("alpine");
    let hard = b.enforced(&run(DiskMode::Hard));
    let soft = b.enforced(&run(DiskMode::Soft));
    assert_eq!(hard.disk, Strength::Hard);
    assert_eq!(soft.disk, Strength::Soft);
    assert_eq!(
        Enforced {
            disk: Strength::Soft,
            ..hard
        },
        soft
    );
}

/// Integration: a real hard run on Apple `container` with a local `alpine`. A machine without them
/// fails these tests rather than skipping them: the hard mode's claim rests on them.
#[cfg(feature = "integration")]
mod on_container {
    use std::process::Command;

    use super::*;
    use crate::verdict::{Verdict, VerdictKind};

    fn require_container() {
        assert!(
            ContainerBackend::check("alpine", ContainerService::Refuse).is_ok(),
            "`container` is not running or has no local alpine image"
        );
    }

    fn mounted_under(dir: &Path) -> usize {
        let out = Command::new("/sbin/mount").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.lines()
            .filter(|l| {
                l.split_once(" on ")
                    .is_some_and(|(_, rest)| rest.starts_with(&format!("{}/", dir.display())))
            })
            .count()
    }

    fn detach_all_under(dir: &Path) {
        let out = Command::new("/sbin/mount").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        for line in text.lines() {
            if let Some((dev, rest)) = line.split_once(" on ")
                && rest.starts_with(&format!("{}/", dir.display()))
            {
                let _ = Command::new("/usr/bin/hdiutil")
                    .args(["detach", "-force", "-quiet", dev])
                    .status();
            }
        }
    }

    fn container_listed(name: &str) -> bool {
        let out = Command::new("container")
            .args(["ls", "-a"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(name)
    }

    /// The plan's acceptance run: `diskMiB` 64, `hard`, a workload that writes 200 MiB. The kernel
    /// stops the write inside the image, so the disk peak stays at or under 64 MiB; the verdict claims
    /// `enforced.disk: hard`; the file uid 1000 wrote before the flood is in `changedFiles`; the
    /// original project is untouched; and when the stage is dropped no image is left attached under
    /// the work root and no container is left.
    #[test]
    fn a_hard_run_cannot_write_past_disk_mib_and_says_hard() {
        let _serial = crate::stage::hard_disk_tests::serial();
        require_container();
        let t = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(t.path()).unwrap();
        let p = base.join("project");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("input.txt"), "do not touch").unwrap();
        let work = base.join("work");
        let mut r = run(DiskMode::Hard);
        r.project = Some(p.clone());
        r.limits.timeout_ms = 60_000;
        r.argv = vec![
            "sh".into(),
            "-c".into(),
            "echo hi > /work/out.txt; dd if=/dev/zero of=/work/big bs=1M count=200; echo dd=$? >&2"
                .into(),
        ];
        let id = format!("t{}-hard", std::process::id());
        let name = format!("es-{id}");

        let got = std::panic::catch_unwind(|| {
            let stage = Stage::create_masked_on_image(
                &work,
                &id,
                r.project.as_deref(),
                &r.files,
                None,
                r.limits.output_bytes,
                &[],
                r.limits.disk_mib,
            )
            .unwrap();
            let backend = ContainerBackend::new("alpine");
            let report = backend.run(&r, &stage, &|| ()).unwrap();
            let v = Verdict::finished(
                &report.observations,
                BackendId::AppleContainer,
                backend.enforced(&r),
                report.outcome,
            );
            drop(stage);
            v
        });
        let leaked = mounted_under(&base);
        detach_all_under(&base);
        let v = match got {
            Ok(v) => v,
            Err(e) => std::panic::resume_unwind(e),
        };
        eprintln!("hard run: {v:?}");
        assert_ne!(v.verdict, VerdictKind::Refused, "{v:?}");
        assert_eq!(v.enforced.unwrap().disk, Strength::Hard, "{v:?}");
        let peak = v.disk_peak_mib.unwrap();
        assert!(
            peak <= 64,
            "the run wrote {peak} MiB past a 64 MiB hard ceiling"
        );
        assert!(
            v.stderr.contains("dd=1") || v.stderr.contains("No space"),
            "{v:?}"
        );
        let out: Vec<_> = v
            .changed_files
            .iter()
            .filter(|c| c.path == "out.txt")
            .collect();
        assert_eq!(out.len(), 1, "{:?}", v.changed_files);
        assert_eq!(out[0].content.as_deref(), Some("hi\n"));
        assert_eq!(
            std::fs::read_to_string(p.join("input.txt")).unwrap(),
            "do not touch"
        );
        assert!(!p.join("out.txt").exists() && !p.join("big").exists());
        assert_eq!(leaked, 0, "the run left its image attached");
        assert!(crate::stage::names_in(&work).unwrap().is_empty());
        assert!(!container_listed(&name), "{name} was left");
    }

    /// A hard run stopped from outside keeps what it did, and its image is still detached.
    #[test]
    fn a_hard_run_stopped_from_outside_is_interrupted_and_leaves_no_image() {
        use super::super::acceptance::{
            WORKS_UNTIL_STOPPED, assert_interrupted_with_partial_work, stopped_from_outside,
        };
        let _serial = crate::stage::hard_disk_tests::serial();
        require_container();
        let t = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(t.path()).unwrap();
        let work = base.join("work");
        let mut r = run(DiskMode::Hard);
        r.limits.timeout_ms = 60_000;
        r.argv = WORKS_UNTIL_STOPPED.map(str::to_owned).to_vec();
        let id = format!("t{}-hard-stopped", std::process::id());
        let started = Instant::now();
        let got = std::panic::catch_unwind(|| {
            let stage = Stage::create_masked_on_image(
                &work,
                &id,
                None,
                &r.files,
                None,
                r.limits.output_bytes,
                &[],
                r.limits.disk_mib,
            )
            .unwrap();
            let v = stopped_from_outside(&r, &stage, "made.txt");
            drop(stage);
            v
        });
        let took = started.elapsed();
        let leaked = mounted_under(&base);
        detach_all_under(&base);
        let v = match got {
            Ok(v) => v,
            Err(e) => std::panic::resume_unwind(e),
        };
        assert_interrupted_with_partial_work(&v);
        assert_eq!(v.enforced.unwrap().disk, Strength::Hard, "{v:?}");
        assert_eq!(leaked, 0, "the run left its image attached");
        assert!(crate::stage::names_in(&work).unwrap().is_empty());
        assert!(!container_listed(&id), "{id} was left");
        assert!(took < Duration::from_secs(60), "{took:?}");
    }
}

/// `enforced` takes `disk: hard` from the spec, so a hard run handed a stage that is not on a disk
/// image is refused before anything starts, never run on the plain directory under a hard claim.
#[test]
fn a_hard_run_on_a_stage_without_an_image_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let stage = Stage::create(tmp.path(), "r1-a-0", None, &BTreeMap::new(), None, 1 << 20).unwrap();
    let refusal = ContainerBackend::new("alpine")
        .run(&run(DiskMode::Hard), &stage, &|| ())
        .expect_err("a hard run on a plain stage was not refused");
    assert!(refusal.reason.contains("disk image"), "{refusal:?}");
    assert_eq!(refusal.key, None);
}
