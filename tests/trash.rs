// SPDX-License-Identifier: Apache-2.0
//! What a run leaves for after its answer, and what it asks of `container` before its start, with a fake `container` that never starts one.

mod common;

use std::fs::File;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{McpClient, Rig, policy};
use serde_json::{Value, json};

/// Writes down what it is asked. With `gone`, the image is there only the first time.
const FAKE: &str = r#"#!/bin/sh
d=${0%/*}
echo "$1 $2" >> "$d/calls"
case "$1 $2" in
"system status") echo "status running" ;;
"image ls") [ -e "$d/gone" ] && [ -e "$d/listed" ] || echo alpine:latest; : > "$d/listed" ;;
*) echo 'the fake never starts' >&2; exit 1 ;;
esac
"#;

struct Fake {
    rig: Rig,
    bin: PathBuf,
}

impl Fake {
    /// `None` over a build that takes no fake.
    fn new() -> Option<Fake> {
        common::takes_a_fake().then(|| {
            let rig = Rig::new();
            rig.write_policy(&policy(&rig.root, &[], "alpine"));
            let mode = |path: &PathBuf, mode| {
                std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap()
            };
            mode(&rig.data, 0o700);
            let bin = rig.root.join("bin");
            std::fs::create_dir(&bin).unwrap();
            std::fs::write(bin.join("container"), FAKE).unwrap();
            mode(&bin.join("container"), 0o755);
            Fake { rig, bin }
        })
    }

    fn cmd(&self) -> Command {
        let mut command = self.rig.cmd();
        command.env(common::FAKE_CONTAINER, self.bin.join("container"));
        command
    }

    /// Runs a spec that has a stage and is refused as its container starts. It returns when nobody has the output open any more.
    fn run(&self, spec: &Value) -> Value {
        let file = self.rig.root.join("spec.json");
        std::fs::write(&file, spec.to_string()).unwrap();
        let mut command = self.cmd();
        command.args(["run", "--spec"]).arg(file);
        let out = command.stdin(Stdio::null()).output().unwrap();
        let verdict: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(verdict["verdict"], "refused", "{verdict}");
        assert_eq!(verdict["enforced"]["memory"], "hard", "{verdict}");
        verdict
    }

    fn in_trash(&self) -> usize {
        std::fs::read_dir(self.rig.data.join("work/trash")).map_or(0, Iterator::count)
    }

    fn is_empty_soon(&self) {
        let end = Instant::now() + Duration::from_secs(60);
        while self.in_trash() > 0 {
            assert!(Instant::now() < end, "the trash was not emptied in 60 s");
            std::thread::sleep(Duration::from_millis(20));
        }
        let stages = std::fs::read_dir(self.rig.data.join("work/container")).unwrap();
        assert_eq!(stages.count(), 0);
    }

    /// Lets go of what [`Fake::hold`] gave, once every process that found the trash held has ended.
    fn let_go(&self, held: File) {
        let command = format!("{} empty-trash", self.rig.data.display());
        let end = Instant::now() + Duration::from_secs(30);
        let mut others = Command::new("/usr/bin/pgrep");
        others.args(["-f", &command]).stdout(Stdio::null());
        while others.status().unwrap().success() {
            assert!(Instant::now() < end, "one waits for the trash");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(held);
    }

    /// Keeps every other process from emptying the trash, as one that does it would.
    fn hold(&self) -> File {
        let trash = self.rig.data.join("work/trash");
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::set_permissions(&trash, PermissionsExt::from_mode(0o700)).unwrap();
        let held = File::open(trash).unwrap();
        held.lock().unwrap();
        held
    }

    /// A project that takes a while to delete.
    fn large(&self) -> Value {
        let project = self.rig.project("large", &[]);
        for n in 0..4000 {
            let dir = project.join(format!("d{}", n % 40));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(n.to_string()), "x").unwrap();
        }
        json!({"argv": ["true"], "project": project})
    }
}

fn quick() -> Value {
    json!({"argv": ["true"], "files": {"a": "b"}})
}

#[test]
fn a_run_answers_before_its_stage_is_deleted_and_another_process_deletes_it() {
    let Some(fake) = Fake::new() else { return };
    fake.run(&fake.large());
    assert_eq!(fake.in_trash(), 1, "the answer waited for the deletion");
    fake.is_empty_soon();

    let mut client = McpClient::start_with(
        &fake.rig.data,
        &[(
            common::FAKE_CONTAINER,
            fake.bin.join("container").to_str().unwrap(),
        )],
        Stdio::inherit(),
    );
    assert_eq!(client.call("sandbox_run", &quick())["verdict"], "refused");
    client.finish();
    fake.is_empty_soon();
}

/// Class: runs that come faster than the trash is emptied.
#[test]
fn the_fifth_run_deletes_its_own_stage_and_the_next_run_empties_the_trash() {
    let Some(fake) = Fake::new() else { return };
    let held = fake.hold();
    for n in 1..=6 {
        fake.run(&quick());
        assert_eq!(fake.in_trash(), n.min(4));
        let stages = std::fs::read_dir(fake.rig.data.join("work/container")).unwrap();
        assert_eq!(stages.count(), 0);
    }
    fake.let_go(held);
    // What only reads starts nothing.
    for args in [&["status"][..], &["validate", "--spec", "spec.json"]] {
        let out = fake.cmd().args(args).current_dir(&fake.rig.root).output();
        assert_eq!(out.unwrap().status.code(), Some(0), "{args:?}");
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(fake.in_trash(), 4);
    fake.run(&quick());
    fake.is_empty_soon();
}

/// Class: a machine that was shut down, or a process that was killed, in the middle of a deletion.
#[test]
fn a_deletion_that_was_killed_is_finished_by_the_next_run() {
    let Some(fake) = Fake::new() else { return };
    let held = fake.hold();
    fake.run(&fake.large());
    let trash = fake.rig.data.join("work/trash");
    let stage = std::fs::read_dir(&trash).unwrap().next().unwrap().unwrap();
    let project = stage.path().join("project");
    let count = || std::fs::read_dir(&project).map_or(0, Iterator::count);
    assert_eq!(count(), 40);
    fake.let_go(held);
    let mut deletion = fake.cmd().arg("empty-trash").spawn().unwrap();
    while count() == 40 {
        assert!(deletion.try_wait().unwrap().is_none(), "it ended first");
        std::thread::sleep(Duration::from_millis(1));
    }
    deletion.kill().unwrap();
    deletion.wait().unwrap();
    assert!(count() > 0, "it was over before it was killed");
    fake.run(&quick());
    fake.is_empty_soon();
}

/// Class: an image removed while the run waited. `container run` would fetch it.
#[test]
fn an_image_that_is_gone_after_the_probe_is_refused_and_never_fetched() {
    let Some(fake) = Fake::new() else { return };
    std::fs::write(fake.bin.join("gone"), "").unwrap();
    let verdict = fake.run(&quick());
    assert_eq!(verdict["refusal"]["key"], "setup", "{verdict}");
    let calls = std::fs::read_to_string(fake.bin.join("calls")).unwrap();
    assert!(!calls.contains("run"), "{calls}");
}

#[test]
fn a_run_asks_once_whether_the_system_is_up() {
    let Some(fake) = Fake::new() else { return };
    fake.run(&quick());
    let calls = std::fs::read_to_string(fake.bin.join("calls")).unwrap();
    let count = |what: &str| calls.lines().filter(|line| *line == what).count();
    assert_eq!((count("system status"), count("run -d")), (1, 1), "{calls}");
}
