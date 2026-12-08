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

/// The sweep detaches an image only when it is a dead run's own: its backing file is exactly
/// `<root>/<id>/disk.sparseimage` or one of its mount points is exactly `<root>/<id>/disk`, and the
/// run id's host is gone. A live run's image, a path that only shares a prefix, a nested path, a path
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
    detach_orphan_images(root, &attached, &|dev| {
        detached.borrow_mut().push(dev.to_owned())
    });

    assert_eq!(detached.into_inner(), vec!["/dev/disk10", "/dev/disk12"]);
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
    detach_orphan_images(root, &attached, &|dev| {
        detached.borrow_mut().push(dev.to_owned())
    });
    assert_eq!(detached.into_inner(), vec!["/dev/disk40"]);
}
