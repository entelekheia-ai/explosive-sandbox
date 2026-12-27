// SPDX-License-Identifier: Apache-2.0
//! What goes into the trash, and what deleting it leaves alone.

use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::PathBuf;

use super::super::Stage;
use super::*;

/// A data directory's `work/`, and beside it a folder that is not the sandbox's.
struct Rig {
    _t: tempfile::TempDir,
    stages: PathBuf,
    trash: PathBuf,
    outside: PathBuf,
}

impl Rig {
    fn new() -> Rig {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let outside = root.join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("precious"), "x").unwrap();
        Rig {
            _t: t,
            stages: root.join("work/container"),
            trash: root.join("work/trash"),
            outside,
        }
    }

    fn stage(&self, id: &str) -> Stage {
        let files = BTreeMap::from([("in/a".into(), "b".into())]);
        let stage = Stage::create(&self.stages, id, None, &files, None).unwrap();
        stage.leave_to(self.trash.clone());
        stage
    }

    /// The names in the trash, and in the folder of the stages.
    fn left(&self) -> [Vec<String>; 2] {
        [&self.trash, &self.stages].map(|dir| {
            let mut names = names_in(dir).unwrap_or_default();
            names.sort();
            names
        })
    }

    /// Empties the trash. Another test can start a process at that moment, which has the lock too until it is another program.
    fn emptied(&self) -> bool {
        (0..200).any(|_| {
            empty(&self.trash).unwrap();
            let is_empty = self.left()[0].is_empty();
            if !is_empty {
                std::thread::sleep(Duration::from_millis(20));
            }
            is_empty
        })
    }

    fn is_whole_outside(&self) -> bool {
        self.outside.join("precious").exists()
    }
}

/// Class: a run that adds to a trash which is not emptied as fast. The fifth deletes its own, and leaves nothing.
#[test]
fn a_stage_goes_into_the_trash_under_its_name_until_there_are_four() {
    let rig = Rig::new();
    let made: Vec<_> = (0..5).map(|n| rig.stage(&format!("r{n}"))).collect();
    let node = std::fs::metadata(rig.stages.join("r0")).unwrap().ino();
    drop(made);
    assert_eq!(rig.left(), [vec!["r0", "r1", "r2", "r3"], vec![]]);
    let moved = std::fs::metadata(rig.trash.join("r0")).unwrap();
    assert_eq!(moved.ino(), node, "it was moved, not copied");
    empty(&rig.trash).unwrap();
    assert_eq!(rig.left(), [vec![""; 0], vec![]]);
}

/// Class: stages that come at once. Each counts what is there before it goes in.
#[test]
fn stages_that_come_together_are_never_more_than_four() {
    let rig = Rig::new();
    let made: Vec<_> = (0..12).map(|n| rig.stage(&format!("r{n}"))).collect();
    std::thread::scope(|scope| {
        for stage in made {
            scope.spawn(move || drop(stage));
        }
    });
    let [trash, stages] = rig.left();
    assert!((1..=MOST).contains(&trash.len()), "{trash:?}");
    assert!(stages.is_empty(), "{stages:?}");
}

/// Class: a workload that put another directory, or a link, where its run directory was. The trash gets neither.
#[test]
fn only_the_directory_this_run_made_is_moved() {
    for is_link in [true, false] {
        let rig = Rig::new();
        let stage = rig.stage("r0");
        let own = rig.stages.join("r0");
        std::fs::rename(&own, rig.stages.join("away")).unwrap();
        match is_link {
            true => symlink(&rig.outside, &own).unwrap(),
            false => std::fs::rename(&rig.outside, &own).unwrap(),
        }
        drop(stage);
        assert_eq!(rig.left()[0], [""; 0]);
        assert!(own.join("precious").exists(), "link: {is_link}");
        let away = names_in(&rig.stages.join("away")).unwrap();
        assert!(away.is_empty(), "its own is emptied where it is: {away:?}");
    }
}

/// Class: a stage a process may still be writing in, or that a VM may still hold.
#[test]
fn a_stage_that_is_not_done_with_does_not_go_into_the_trash() {
    let rig = Rig::new();
    let (unsettled, kept) = (rig.stage("r0"), rig.stage("r1"));
    unsettled.unsettle();
    kept.keep();
    drop((unsettled, kept));
    assert_eq!(rig.left(), [vec![], vec!["r1"]]);
}

/// Class: what a workload can leave to have the deletion go elsewhere, or not end.
#[test]
fn deleting_the_trash_follows_no_link_and_leaves_nothing() {
    let rig = Rig::new();
    let stage = rig.stage("r0");
    let project = stage.dir().to_owned();
    symlink(&rig.outside, project.join("folder")).unwrap();
    symlink(rig.outside.join("precious"), project.join("file")).unwrap();
    symlink("../../../../../outside", stage.root().join("up")).unwrap();
    let mut deep = project.clone();
    for _ in 0..200 {
        deep.push("d");
        std::fs::create_dir(&deep).unwrap();
    }
    symlink(&rig.outside, deep.join("deep")).unwrap();
    let shut = |path: &Path, how: &[&str]| {
        let done = Command::new(how[0]).args(&how[1..]).arg(path).status();
        assert!(done.unwrap().success(), "{how:?}");
    };
    for (name, how) in [
        ("frozen", &["/usr/bin/chflags", "uchg"][..]),
        ("mode", &["/bin/chmod", "000"]),
        (
            "acl",
            &[
                "/bin/chmod",
                "+a",
                "everyone deny list,search,delete,delete_child",
            ],
        ),
    ] {
        let dir = project.join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("f"), "x").unwrap();
        shut(&dir, how);
    }
    drop(stage);
    // And what nobody put there by a rename.
    symlink(&rig.outside, rig.trash.join("link")).unwrap();
    assert_eq!(rig.left()[0], ["link", "r0"]);

    assert!(rig.emptied());
    assert_eq!(rig.left()[1], [""; 0]);
    assert!(rig.is_whole_outside());
}

/// Class: two that would delete the same, and one that never ends.
#[test]
fn emptying_ends_when_another_process_does_it_and_when_nothing_can_be_deleted() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    drop(rig.stage("r0"));
    let held = File::from(open_trash(&rig.trash).unwrap());
    held.lock().unwrap();
    empty(&rig.trash).unwrap();
    assert!(rig.trash.join("r0/project/in/a").exists());
    drop(held);
    let allow = |mode| std::fs::set_permissions(&rig.trash, PermissionsExt::from_mode(mode));
    allow(0o500).unwrap();
    empty(&rig.trash).unwrap();
    assert_eq!(rig.left()[0], ["r0"]);
    allow(0o700).unwrap();
    assert!(rig.emptied());
}

/// Class: stages that cannot be deleted, one run after another. They do not keep the trash full, nor fill the disk without end.
#[test]
fn what_cannot_be_deleted_is_out_of_the_way_four_times_at_most() {
    let rig = Rig::new();
    std::fs::create_dir_all(&rig.trash).unwrap();
    let dir = open_dir(&rig.trash).unwrap();
    let is_aside = |n: usize| {
        let name = format!("r{n}");
        std::fs::create_dir(rig.trash.join(&name)).unwrap();
        set_aside(&dir, &CString::new(name).unwrap())
    };
    assert_eq!(
        [0, 1, 2, 3, 4].map(is_aside),
        [true, true, true, true, false]
    );
    std::fs::remove_dir(rig.trash.join("r4")).unwrap();
    std::fs::set_permissions(
        &rig.trash,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    drop(rig.stage("s"));
    assert!(rig.left()[0].contains(&"s".to_owned()), "there is room");
    for _ in 0..200 {
        empty(&rig.trash).unwrap();
        if !rig.trash.join("s").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        rig.left()[0],
        ["stuck-r0", "stuck-r1", "stuck-r2", "stuck-r3"]
    );
}

/// Class: a trash that is not the user's own, which another could have filled with links.
#[test]
fn a_trash_others_can_reach_or_a_link_takes_nothing_and_is_not_emptied() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    let stage = rig.stage("r0");
    symlink(&rig.outside, &rig.trash).unwrap();
    drop(stage);
    assert_eq!(rig.left()[1], [""; 0], "it was deleted by its run");
    assert!(empty(&rig.trash).is_err());
    assert!(rig.is_whole_outside());
    std::fs::remove_file(&rig.trash).unwrap();
    std::fs::create_dir(&rig.trash).unwrap();
    std::fs::set_permissions(&rig.trash, PermissionsExt::from_mode(0o777)).unwrap();
    std::fs::write(rig.trash.join("x"), "").unwrap();
    drop(rig.stage("r1"));
    assert!(empty(&rig.trash).is_err());
    assert_eq!(rig.left(), [vec!["x"], vec![]]);
}
