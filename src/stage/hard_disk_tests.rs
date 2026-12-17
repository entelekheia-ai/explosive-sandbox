// SPDX-License-Identifier: Apache-2.0
//! Integration tests of the image-backed stage (`hdiutil` attaches real images):
//! `cargo test --features integration`. Every image lives under a temporary directory and is detached
//! by the stage under test or by [`detach_all_under`].

use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::image::{IMAGE_FILE, MOUNT_DIR};
use super::*;

const CAP: u64 = 1 << 20;

/// Held by every test that attaches images: `hdiutil` fails now and then, with no message, when
/// several threads of one process create, attach, list or detach at once (1 run in 8 of these tests
/// in parallel). The image module holds its own lock around its own calls; these tests also call
/// `hdiutil` directly, so they take this lock for their whole body.
pub(crate) fn serial() -> std::sync::MutexGuard<'static, ()> {
    static HDIUTIL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    HDIUTIL.lock().unwrap_or_else(|e| e.into_inner())
}

/// `hdiutil info` as text: every image path and mount point attached now.
fn hdiutil_info() -> String {
    let out = Command::new("/usr/bin/hdiutil")
        .arg("info")
        .output()
        .unwrap();
    assert!(out.status.success(), "hdiutil info failed");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Detaches whatever is still attached under `dir`, so a failing test leaves nothing behind; returns
/// how many mounts it had to detach.
fn detach_all_under(dir: &Path) -> usize {
    let out = Command::new("/sbin/mount").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut n = 0;
    for line in text.lines() {
        if let Some((dev, rest)) = line.split_once(" on ")
            && rest.starts_with(&format!("{}/", dir.display()))
        {
            let _ = Command::new("/usr/bin/hdiutil")
                .args(["detach", "-force", "-quiet", dev])
                .status();
            n += 1;
        }
    }
    n
}

/// A canonical temporary directory, so paths compare with what `hdiutil` reports.
fn tmp() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let p = std::fs::canonicalize(t.path()).unwrap();
    (t, p)
}

fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// The project the copy tests read: a nested file kept at 0600, a script kept executable, a
/// relative and an absolute symlink, a FIFO, and two masked paths (a file and a directory).
fn project(base: &Path) -> (PathBuf, PathBuf) {
    let p = base.join("project");
    let outside = base.join("outside");
    std::fs::create_dir_all(p.join("src/deep")).unwrap();
    std::fs::create_dir_all(p.join("secrets")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("target.txt"), "outside").unwrap();
    std::fs::write(p.join("src/deep/a.txt"), "alpha").unwrap();
    std::fs::set_permissions(
        p.join("src/deep/a.txt"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    std::fs::write(p.join("run.sh"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(p.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("src/deep/a.txt", p.join("rel-link")).unwrap();
    std::os::unix::fs::symlink(outside.join("target.txt"), p.join("abs-link")).unwrap();
    let fifo = CString::new(p.join("pipe").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a valid C string.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
    std::fs::write(p.join("key.pem"), "PRIVATE").unwrap();
    std::fs::write(p.join("secrets/token"), "TOKEN").unwrap();
    (p, outside)
}

/// The stage's project lives on the attached image, not on the run directory's volume: `dir()` is
/// `<run>/disk/project`, the image is attached from `<run>/disk.sparseimage` at `<run>/disk`, and
/// `home/` and `tmp/` stay in the run directory. The copy keeps directories, file contents and
/// permission bits, and symlinks as the same links (never followed: the absolute link still points
/// outside, and the outside file is untouched); the FIFO is skipped without blocking; a masked file
/// and a masked directory are absent; inline files and `cwd` are written as `create_masked` writes them.
#[test]
fn a_hard_stage_copies_the_masked_project_onto_the_attached_image() {
    let _serial = crate::stage::hard_disk_tests::serial();
    let (_t, base) = tmp();
    let (p, outside) = project(&base);
    let work = base.join("work");

    let stage = Stage::create_masked_on_image(
        &work,
        "r1",
        Some(&p),
        &files(&[("inline.txt", "inline")]),
        Some("made/here"),
        CAP,
        &["**/*.pem".to_owned(), "secrets".to_owned()],
        64,
    );
    let stage = match stage {
        Ok(s) => s,
        Err(r) => {
            detach_all_under(&base);
            panic!("refused: {r:?}");
        }
    };
    let run = work.join("r1");
    let dir = stage.dir().to_path_buf();
    let checks = std::panic::catch_unwind(|| {
        assert_eq!(dir, run.join(MOUNT_DIR).join("project"));
        assert_eq!(stage.root(), run);
        assert!(stage.home().is_dir() && stage.tmp().is_dir());
        assert_eq!(stage.home(), run.join("home"));
        // On the image: another device than the run directory.
        let dev = |q: &Path| std::fs::metadata(q).unwrap().dev();
        assert_ne!(dev(&dir), dev(&run), "the project is not on its own volume");
        let info = hdiutil_info();
        assert!(
            info.contains(&run.join(IMAGE_FILE).display().to_string()),
            "{info}"
        );
        assert!(
            info.contains(&run.join(MOUNT_DIR).display().to_string()),
            "{info}"
        );

        assert_eq!(
            std::fs::read_to_string(dir.join("src/deep/a.txt")).unwrap(),
            "alpha"
        );
        let mode = |q: &str| std::fs::metadata(dir.join(q)).unwrap().mode() & 0o777;
        assert_eq!(mode("src/deep/a.txt"), 0o600);
        assert_eq!(mode("run.sh"), 0o755);
        assert_eq!(
            std::fs::read_link(dir.join("rel-link")).unwrap(),
            Path::new("src/deep/a.txt")
        );
        assert_eq!(
            std::fs::read_link(dir.join("abs-link")).unwrap(),
            outside.join("target.txt")
        );
        assert!(
            std::fs::symlink_metadata(dir.join("pipe")).is_err(),
            "a FIFO was copied"
        );
        assert!(
            std::fs::symlink_metadata(dir.join("key.pem")).is_err(),
            "a masked file"
        );
        assert!(
            std::fs::symlink_metadata(dir.join("secrets")).is_err(),
            "a masked directory"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("inline.txt")).unwrap(),
            "inline"
        );
        assert!(dir.join("made/here").is_dir());
        // The original is only read.
        assert_eq!(
            std::fs::read_to_string(p.join("key.pem")).unwrap(),
            "PRIVATE"
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("target.txt")).unwrap(),
            "outside"
        );
    });
    drop(stage);
    let leaked = detach_all_under(&base);
    if let Err(e) = checks {
        std::panic::resume_unwind(e);
    }
    assert_eq!(leaked, 0, "the dropped stage left its image attached");
}

/// `changed_files` reads the mounted copy: a file written on the image after the stage was built is
/// reported, and the copied files are not.
#[test]
fn changed_files_reads_the_image() {
    let _serial = crate::stage::hard_disk_tests::serial();
    let (_t, base) = tmp();
    let (p, _) = project(&base);
    let work = base.join("work");
    let stage = match Stage::create_masked_on_image(
        &work,
        "r2",
        Some(&p),
        &BTreeMap::new(),
        None,
        CAP,
        &["**/*.pem".to_owned(), "secrets".to_owned()],
        64,
    ) {
        Ok(s) => s,
        Err(r) => {
            detach_all_under(&base);
            panic!("refused: {r:?}");
        }
    };
    std::fs::write(stage.dir().join("new.txt"), "written by the run").unwrap();
    let (changed, cut) = stage.changed_files(CAP);
    drop(stage);
    detach_all_under(&base);
    assert!(!cut);
    let got: Vec<_> = changed
        .iter()
        .map(|c| (c.path.as_str(), c.content.as_deref()))
        .collect();
    assert_eq!(got, vec![("new.txt", Some("written by the run"))]);
}

/// Dropping the stage detaches the image and removes the run directory, image file included:
/// `hdiutil info` no longer lists it and nothing is mounted under the work root.
#[test]
fn dropping_a_hard_stage_detaches_its_image_and_removes_the_run() {
    let _serial = crate::stage::hard_disk_tests::serial();
    let (_t, base) = tmp();
    let work = base.join("work");
    let stage = match Stage::create_masked_on_image(
        &work,
        "r3",
        None,
        &files(&[("f", "x")]),
        None,
        CAP,
        &[],
        16,
    ) {
        Ok(s) => s,
        Err(r) => {
            detach_all_under(&base);
            panic!("refused: {r:?}");
        }
    };
    let run = stage.root().to_path_buf();
    assert!(hdiutil_info().contains(&run.join(IMAGE_FILE).display().to_string()));
    drop(stage);
    let leaked = detach_all_under(&base);
    assert_eq!(leaked, 0, "the dropped stage left its image attached");
    assert!(
        !hdiutil_info().contains(&run.display().to_string()),
        "hdiutil still lists the run's image"
    );
    assert!(
        names_in(&work).unwrap().is_empty(),
        "the run directory was left"
    );
}

/// A project larger than the image is refused keyed `diskMiB`, never run on a partial copy, and the
/// refused stage leaves no image attached and no run directory.
#[test]
fn a_project_larger_than_the_image_is_refused_keyed_disk_mib() {
    let _serial = crate::stage::hard_disk_tests::serial();
    let (_t, base) = tmp();
    let p = base.join("project");
    std::fs::create_dir_all(&p).unwrap();
    // Incompressible bytes, so no filesystem can store them in less than their size.
    let mut bytes = vec![0u8; 12 << 20];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for b in bytes.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    std::fs::write(p.join("big.bin"), &bytes).unwrap();
    let work = base.join("work");

    let got =
        Stage::create_masked_on_image(&work, "r4", Some(&p), &BTreeMap::new(), None, CAP, &[], 8);

    let leaked = detach_all_under(&base);
    let err = got.expect_err("a 12 MiB project ran in an 8 MiB image");
    assert_eq!(err.key.as_deref(), Some("diskMiB"), "{err:?}");
    assert_eq!(leaked, 0, "the refused stage left its image attached");
    assert!(
        names_in(&work).unwrap().is_empty(),
        "the run directory was left"
    );
}

/// A masked file is never written into the image, not copied and then deleted: a masked file larger
/// than the whole image leaves the stage built, because its bytes never count against `diskMiB`.
#[test]
fn a_masked_file_larger_than_the_image_never_reaches_it() {
    let _serial = serial();
    let (_t, base) = tmp();
    let p = base.join("project");
    std::fs::create_dir_all(p.join("data")).unwrap();
    std::fs::write(p.join("keep.txt"), "kept").unwrap();
    // Incompressible, so its size is what a copy would cost.
    let mut bytes = vec![0u8; 24 << 20];
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    for b in bytes.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    std::fs::write(p.join("data/dump.secret"), &bytes).unwrap();
    let work = base.join("work");

    let got = Stage::create_masked_on_image(
        &work,
        "r5",
        Some(&p),
        &BTreeMap::new(),
        None,
        CAP,
        &["**/*.secret".to_owned()],
        16,
    );
    let checked = got
        .as_ref()
        .map(|s| {
            (
                std::fs::read_to_string(s.dir().join("keep.txt")).ok(),
                std::fs::symlink_metadata(s.dir().join("data/dump.secret")).is_err(),
            )
        })
        .map_err(|r| format!("{r:?}"));
    drop(got);
    let leaked = detach_all_under(&base);
    let (keep, absent) = checked
        .unwrap_or_else(|r| panic!("a masked 24 MiB file was copied into the 16 MiB image: {r:?}"));
    assert_eq!(keep.as_deref(), Some("kept"));
    assert!(absent, "the masked file is in the image");
    assert_eq!(leaked, 0);
}

/// Inline files count against the image too: an inline file larger than the image is refused keyed
/// `diskMiB`, like a project that does not fit, and leaves nothing attached and no run directory.
#[test]
fn inline_files_larger_than_the_image_are_refused_keyed_disk_mib() {
    let _serial = serial();
    let (_t, base) = tmp();
    let work = base.join("work");
    // Text, as inline files are; varied so no filesystem stores it in less than its size.
    let mut text = String::with_capacity(12 << 20);
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    while text.len() < 12 << 20 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        text.push_str(&format!("{x:016x}"));
    }
    let inline = BTreeMap::from([("big.txt".to_owned(), text)]);

    let got = Stage::create_masked_on_image(&work, "r6", None, &inline, None, CAP, &[], 8);

    let leaked = detach_all_under(&base);
    let err = got.expect_err("a 12 MiB inline file ran in an 8 MiB image");
    assert_eq!(err.key.as_deref(), Some("diskMiB"), "{err:?}");
    assert_eq!(leaked, 0, "the refused stage left its image attached");
    assert!(
        names_in(&work).unwrap().is_empty(),
        "the run directory was left"
    );
}

/// A stage detaches its own image and nothing else: an image attached before it (another
/// program's) is still attached after the stage is dropped.
#[test]
fn dropping_a_hard_stage_leaves_other_images_attached() {
    let _serial = serial();
    let decoy = crate::testkit::SparseVolume::attach();
    let decoy_mount = decoy.path().display().to_string();
    let (_t, base) = tmp();
    let work = base.join("work");
    let stage =
        Stage::create_masked_on_image(&work, "r7", None, &files(&[("f", "x")]), None, CAP, &[], 16);
    drop(stage);
    let leaked = detach_all_under(&base);
    let info = hdiutil_info();
    assert!(
        info.contains(&decoy_mount),
        "the stage detached an image that is not its own: {info}"
    );
    assert_eq!(leaked, 0, "the dropped stage left its own image attached");
    drop(decoy);
}
