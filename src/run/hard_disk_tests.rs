// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the hard disk mode's sweep: which attached images the next container run detaches.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use super::*;
use crate::stage::image::{Attached, IMAGE_FILE, MOUNT_DIR};

fn dead_pid() -> u32 {
    let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

fn image(path: PathBuf, device: &str, mounts: Vec<PathBuf>) -> Attached {
    Attached {
        image_path: path,
        device: device.into(),
        mount_points: mounts,
    }
}

/// The sweep detaches (by the target `detach` is given: a mounted image's mount point, an unmounted
/// one's device) an image only when it is a dead run's own: its backing file is exactly
/// `<root>/<id>/disk.sparseimage` or one of its mount points is exactly `<root>/<id>/disk`, and the
/// run id is one of those given. A live run's image, a path that only shares a prefix, a nested path, a path
/// outside the container root and a directory that is not a run id are never touched — the paths are
/// compared, never resolved, so nothing inside a run directory is followed.
#[test]
fn only_the_images_of_dead_runs_under_the_root_are_detached() {
    let root = Path::new("/data/work/container");
    let dead = format!("r{}-1-0", dead_pid());
    let dead_too = format!("r{}-2-0", dead_pid());
    let live = format!("r{}-3-0", std::process::id());
    let attached = vec![
        // A dead run's image, mounted where the stage mounts it.
        image(
            root.join(&dead).join(IMAGE_FILE),
            "/dev/disk10",
            vec![root.join(&dead).join(MOUNT_DIR)],
        ),
        // A live run's image.
        image(
            root.join(&live).join(IMAGE_FILE),
            "/dev/disk11",
            vec![root.join(&live).join(MOUNT_DIR)],
        ),
        // A dead run's image attached but not mounted (the host died between attach and mount).
        image(root.join(&dead_too).join(IMAGE_FILE), "/dev/disk12", vec![]),
        // Shares a prefix with a dead run's paths, but is not exactly them.
        image(
            root.join(format!("{dead}x")).join(IMAGE_FILE),
            "/dev/disk13",
            vec![root.join(format!("{dead}x")).join(MOUNT_DIR)],
        ),
        image(
            root.join(&dead).join("project").join(IMAGE_FILE),
            "/dev/disk14",
            vec![root.join(&dead).join("project").join(MOUNT_DIR)],
        ),
        image(
            root.join(&dead).join(format!("{IMAGE_FILE}.old")),
            "/dev/disk15",
            vec![],
        ),
        // Outside the container root, named like a dead run.
        image(
            Path::new("/Volumes").join(&dead).join(IMAGE_FILE),
            "/dev/disk16",
            vec![Path::new("/Volumes").join(&dead).join(MOUNT_DIR)],
        ),
        // Under the root, but not a run id.
        image(
            root.join("not-a-run").join(IMAGE_FILE),
            "/dev/disk17",
            vec![root.join("not-a-run").join(MOUNT_DIR)],
        ),
    ];

    let detached = RefCell::new(Vec::new());
    let runs = [dead.clone(), dead_too];
    detach_orphan_images(root, &runs, &attached, &|dev| {
        detached.borrow_mut().push(dev.to_owned())
    });

    // A mounted image is detached by its mount point, which `hdiutil` refuses unless something is
    // mounted there; only an image attached but not mounted goes by its device, a number the next
    // attach may already have reused.
    let mounted = root.join(&dead).join(MOUNT_DIR).display().to_string();
    assert_eq!(
        detached.into_inner(),
        vec![mounted, "/dev/disk12".to_owned()]
    );
}

/// An image mounted at a dead run's mount point is detached even when its backing file lies
/// elsewhere: whatever is mounted inside the data directory by a dead run goes.
#[test]
fn a_dead_runs_mount_point_is_enough() {
    let root = Path::new("/data/work/container");
    let dead = format!("r{}-1-0", dead_pid());
    let attached = vec![image(
        PathBuf::from("/elsewhere/x.sparseimage"),
        "/dev/disk40",
        vec![root.join(&dead).join(MOUNT_DIR)],
    )];
    let detached = RefCell::new(Vec::new());
    detach_orphan_images(root, std::slice::from_ref(&dead), &attached, &|dev| {
        detached.borrow_mut().push(dev.to_owned())
    });
    assert_eq!(
        detached.into_inner(),
        vec![root.join(&dead).join(MOUNT_DIR).display().to_string()]
    );
}

/// Integration: real images, attached with `hdiutil` under a temporary data directory.
#[cfg(feature = "integration")]
mod attached {
    use std::collections::BTreeMap;
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;

    use super::*;
    use crate::policy::{Policy, ResolvedLimits, ResolvedRun};
    use crate::spec::{BackendId, DiskMode, NetworkProfile};

    fn hdiutil(args: &[&str]) -> bool {
        Command::new("/usr/bin/hdiutil")
            .args(args)
            .stdout(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn hdiutil_info() -> String {
        let out = Command::new("/usr/bin/hdiutil")
            .arg("info")
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Detaches whatever is still mounted under `dir`; returns how many.
    fn detach_all_under(dir: &Path) -> usize {
        let out = Command::new("/sbin/mount").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let mut n = 0;
        for line in text.lines() {
            if let Some((dev, rest)) = line.split_once(" on ")
                && rest.starts_with(&format!("{}/", dir.display()))
            {
                hdiutil(&["detach", "-force", "-quiet", dev]);
                n += 1;
            }
        }
        n
    }

    /// Attaches an image laid out as a hard stage lays it out, under `<root>/<id>/`, as a host
    /// that died mid-run leaves it.
    fn leave_attached(root: &Path, id: &str) {
        let run = root.join(id);
        std::fs::create_dir_all(run.join(MOUNT_DIR)).unwrap();
        let image = run.join(IMAGE_FILE);
        let create = [
            "create",
            "-quiet",
            "-ov",
            "-size",
            "8m",
            "-type",
            "SPARSE",
            "-fs",
            "APFS",
            "-volname",
            "es-test",
            image.to_str().unwrap(),
        ];
        // It fails now and then when another image was attached a moment before.
        assert!((0..3).any(|_| hdiutil(&create)));
        assert!(hdiutil(&[
            "attach",
            "-quiet",
            "-nobrowse",
            "-mountpoint",
            run.join(MOUNT_DIR).to_str().unwrap(),
            image.to_str().unwrap(),
        ]));
        std::fs::create_dir(run.join(MOUNT_DIR).join("project")).unwrap();
        std::fs::write(run.join(MOUNT_DIR).join("project/f"), "left").unwrap();
    }

    fn run_with(disk: DiskMode) -> ResolvedRun {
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
                disk_mib: 16,
                disk,
            },
        }
    }

    /// A host killed between attach and detach leaves its image attached under its run directory.
    /// The next container stage detaches it (after stopping the dead run's container) and removes
    /// the directory; a live run's image stays attached and its directory stays.
    #[test]
    fn the_next_container_stage_detaches_a_dead_runs_image() {
        let _serial = crate::stage::hard_disk_tests::serial();
        let t = tempfile::tempdir().unwrap();
        let data = data::canonical(t.path());
        let root = data::container_root(&data);
        let dead = format!("r{}-1-0", dead_pid());
        let live = format!("r{}-ffff-99", std::process::id());
        leave_attached(&root, &dead);
        leave_attached(&root, &live);

        let stopped = RefCell::new(Vec::new());
        let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let id = RunContext::mint(crate::state::Entry::Cli, None, false).local_name;
            let stage = container_stage(
                &data,
                &id,
                &run_with(DiskMode::Soft),
                &Policy::default(),
                &|id| {
                    stopped.borrow_mut().push(id.to_owned());
                    true
                },
            )
            .unwrap();
            drop(stage);
        }));
        // `hdiutil detach` returns before every listing has caught up: give `hdiutil info` up to
        // 5 s to stop listing the detached image.
        let gone = root.join(&dead).display().to_string();
        let mut info = hdiutil_info();
        for _ in 0..50 {
            if !info.contains(&gone) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            info = hdiutil_info();
        }
        let mut names = crate::stage::names_in(&root).unwrap();
        names.sort();
        let leaked = detach_all_under(&data);
        if let Err(e) = got {
            std::panic::resume_unwind(e);
        }
        assert!(
            !info.contains(&root.join(&dead).display().to_string()),
            "the dead run's image is still attached: {info}"
        );
        assert!(
            info.contains(&root.join(&live).join(IMAGE_FILE).display().to_string()),
            "the live run's image was detached: {info}"
        );
        assert_eq!(
            names,
            vec![live.clone()],
            "only the live run's directory stays"
        );
        assert_eq!(stopped.into_inner(), vec![dead]);
        assert_eq!(
            leaked, 1,
            "only the live run's image was left to the test to detach"
        );
    }

    /// The container of one dead run is still up: its image and its directory stay, and those of another go
    /// all the same.
    #[test]
    fn an_orphan_that_is_still_up_keeps_its_own_image_only() {
        let _serial = crate::stage::hard_disk_tests::serial();
        let t = tempfile::tempdir().unwrap();
        let root = data::canonical(t.path());
        let [dead, up] = [1, 2].map(|n| format!("r{}-{n}-0", dead_pid()));
        let got = std::panic::catch_unwind(|| {
            for id in [&dead, &up] {
                leave_attached(&root, id);
            }
            remove_orphan_stages(&root, &|id| id != up);
        });
        let names = crate::stage::names_in(&root).unwrap();
        let held = root.join(&up).join(MOUNT_DIR).join("project/f").exists();
        let left = detach_all_under(&root);
        assert!(got.is_ok());
        assert_eq!((names, held, left), (vec![up], true, 1));
    }

    /// The image of a stage that was kept stays attached after its drop, and the next sweep detaches it.
    #[test]
    fn the_image_of_a_stage_that_was_kept_stays_until_the_next_sweep() {
        let _serial = crate::stage::hard_disk_tests::serial();
        let t = tempfile::tempdir().unwrap();
        let data = data::canonical(t.path());
        let root = data::container_root(&data);
        let id = RunContext::mint(crate::state::Entry::Cli, None, false).local_name;
        let hard = run_with(DiskMode::Hard);
        let stage = container_stage(&data, &id, &hard, &Policy::default(), &|_| true).unwrap();
        stage.keep();
        drop(stage);
        let held = root.join(&id).join(MOUNT_DIR).join("project/a").exists();
        remove_orphan_stages(&root, &|_| true);
        let left = detach_all_under(&data);
        assert_eq!((held, left), (true, 0));
        assert!(crate::stage::names_in(&root).unwrap().is_empty());
    }

    /// A hard run's container stage is built on a disk image of `diskMiB`: its project is on another
    /// volume than its run directory, and the stage's drop leaves nothing attached.
    #[test]
    fn a_hard_runs_container_stage_is_on_its_own_image() {
        let _serial = crate::stage::hard_disk_tests::serial();
        let t = tempfile::tempdir().unwrap();
        let data = data::canonical(t.path());
        let root = data::container_root(&data);
        let id = RunContext::mint(crate::state::Entry::Cli, None, false).local_name;
        let got = std::panic::catch_unwind(|| {
            let stage = container_stage(
                &data,
                &id,
                &run_with(DiskMode::Hard),
                &Policy::default(),
                &|_| true,
            )
            .unwrap();
            let dev = |q: &Path| std::fs::metadata(q).unwrap().dev();
            assert_eq!(stage.dir(), root.join(&id).join(MOUNT_DIR).join("project"));
            assert_ne!(dev(stage.dir()), dev(stage.root()));
            assert_eq!(std::fs::read_to_string(stage.dir().join("a")).unwrap(), "b");
            // statfs of the image volume: at most diskMiB.
            let c = std::ffi::CString::new(stage.dir().as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: a valid C string and a zeroed out-parameter.
            let mut s: libc::statfs = unsafe { std::mem::zeroed() };
            assert_eq!(unsafe { libc::statfs(c.as_ptr(), &mut s) }, 0);
            let total = s.f_blocks * u64::from(s.f_bsize);
            assert!(
                total <= 16 << 20,
                "the image holds {total} bytes, above diskMiB 16"
            );
            drop(stage);
        });
        let leaked = detach_all_under(&data);
        if let Err(e) = got {
            std::panic::resume_unwind(e);
        }
        assert_eq!(leaked, 0, "the dropped stage left its image attached");
        assert!(crate::stage::names_in(&root).unwrap().is_empty());
    }
}
