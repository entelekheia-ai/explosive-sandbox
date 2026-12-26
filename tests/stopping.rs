// SPDX-License-Identifier: Apache-2.0
//! How the process of a run ends its run: by a signal, by `stop` and with the process that started it. With a fake `container` for what
//! happens before the command, and on both backends for what happens after it (`--features integration`).

mod common;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::{Rig, policy};
use serde_json::{Value, json};

/// Answers the probe, and then takes as long to start a container as `gate` is absent.
const FAKE: &str = r#"#!/bin/sh
case "$1 $2" in
"system status") echo "status running" ;;
"image ls") printf 'NAME TAG DIGEST\nalpine latest abc\n' ;;
"run -d")
  : > "$ES_FAKE_RIG/up"
  while [ "$1" != --name ]; do shift; done
  echo "$2" >> "$ES_FAKE_RIG/running"
  until [ -e "$ES_FAKE_RIG/gate" ]; do sleep 0.02; done
  exit 0 ;;
"stop --time")
  [ -e "$ES_FAKE_RIG/nostop" ] && exit 1
  sed -i '' "/^$4\$/d" "$ES_FAKE_RIG/running" ;;
"list --quiet") cat "$ES_FAKE_RIG/running" ;;
esac
"#;

/// Killed when dropped, so a failed test leaves no process behind.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < end, "waited 30 s for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn signal(pid: u32, signal: &str) {
    let done = Command::new("/bin/kill")
        .args([signal, &pid.to_string()])
        .status();
    assert!(done.unwrap().success());
}

fn status(rig: &Rig) -> Value {
    let out = rig.cmd().arg("status").output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The data of the only run of `list`, `holders` or `waiters`, once there is one for which `is_it` holds.
fn live(rig: &Rig, list: &str, is_it: impl Fn(&Value) -> bool) -> Value {
    let mut found = Value::Null;
    wait_for(&format!("a run among the {list}"), || {
        let status = status(rig);
        assert_eq!(status["recent"], json!([]), "no run ended yet");
        found = status[list][0]["envelope"]["data"].clone();
        found.is_object() && is_it(&found)
    });
    found
}

/// The only line of the journal.
fn recorded(rig: &Rig) -> Value {
    let text = std::fs::read_to_string(rig.data.join("journal/runs.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    serde_json::from_str::<Value>(&text).unwrap()["data"]["verdict"].clone()
}

fn left_in(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| d.count())
}

fn stop(rig: &Rig, name: &str) -> (Value, Option<i32>) {
    let out = rig.cmd().args(["stop", name]).output().unwrap();
    (
        serde_json::from_slice(&out.stdout).unwrap(),
        out.status.code(),
    )
}

fn fake_rig(slots: u32) -> Rig {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    let mut policy = policy(&rig.root, &[], "alpine");
    policy["queue"]["maxConcurrent"] = json!(slots);
    rig.write_policy(&policy);
    let set = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    set(&rig.data, 0o700);
    let bin = rig.root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(bin.join("container"), FAKE).unwrap();
    set(&bin.join("container"), 0o755);
    rig
}

/// `run` of `spec` in `rig`, not started.
fn run(rig: &Rig, spec: &Value) -> Command {
    let file = rig.root.join(format!("spec-{}.json", left_in(&rig.root)));
    std::fs::write(&file, spec.to_string()).unwrap();
    let mut c = rig.cmd();
    let fake = rig.root.join("bin/container");
    if fake.exists() {
        c.env(common::FAKE_CONTAINER, fake);
    }
    c.args(["run", "--spec"])
        .arg(file)
        .env("ES_FAKE_RIG", &rig.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    c
}

fn quick() -> Value {
    json!({"argv": ["true"], "files": {"a": "b"}, "limits": {"timeoutMs": 60000}})
}

/// Class: every signal that asks. The container was being started, so nothing ran.
#[test]
fn a_run_stopped_before_its_command_is_refused_recorded_and_cleaned() {
    if !common::takes_a_fake() {
        return;
    }
    for (sent, who) in [
        ("-TERM", "its caller interrupted it"),
        ("-INT", "its caller interrupted it"),
        ("-HUP", "its caller interrupted it"),
        ("-USR1", "the user stopped it"),
    ] {
        let rig = fake_rig(1);
        let mut child = Running(run(&rig, &quick()).spawn().unwrap());
        wait_for("the container to be started", || {
            rig.root.join("up").exists()
        });
        signal(child.0.id(), sent);
        std::fs::write(rig.root.join("gate"), "").unwrap();
        assert_eq!(child.0.wait().unwrap().code(), Some(0), "{sent}");
        let verdict = recorded(&rig);
        assert_eq!(verdict["verdict"], "refused", "{sent}: {verdict}");
        assert_eq!(verdict["enforced"]["memory"], "hard");
        let reason = verdict["refusal"]["reason"].as_str().unwrap();
        assert!(reason.contains(who), "{sent}: {reason}");
        assert_eq!(left_in(&rig.data.join("work/container")), 0);
        assert_eq!(status(&rig)["holders"], json!([]));
    }
}

/// Class: a container that its run could not see end. The run says so, and its name stays until a later run has ended it.
#[test]
fn a_container_that_does_not_stop_is_said_and_ended_by_a_later_run() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = fake_rig(1);
    let running = || std::fs::read_to_string(rig.root.join("running")).unwrap_or_default();
    std::fs::write(rig.root.join("nostop"), "").unwrap();
    let mut child = Running(run(&rig, &quick()).spawn().unwrap());
    wait_for("the container to be started", || running().contains("es-r"));
    signal(child.0.id(), "-TERM");
    std::fs::write(rig.root.join("gate"), "").unwrap();
    child.0.wait().unwrap();
    let verdict = recorded(&rig);
    assert_eq!(verdict["verdict"], "refused");
    let reason = verdict["refusal"]["reason"].as_str().unwrap();
    assert!(reason.contains("its caller interrupted it"), "{reason}");
    assert!(reason.contains("could not be seen to end"), "{reason}");
    let first = running();
    let stages = rig.data.join("work/container");
    assert_eq!(left_in(&stages), 1, "the name by which it is found");

    // The next cannot end it either, and leaves it to be found again.
    run(&rig, &quick()).spawn().unwrap().wait().unwrap();
    assert!(running().contains(&first));
    std::fs::remove_file(rig.root.join("nostop")).unwrap();
    run(&rig, &quick()).spawn().unwrap().wait().unwrap();
    assert_eq!(running(), "", "every one was ended");
    assert_eq!(left_in(&stages), 0);
}

/// `nohup` starts a process for which a closed terminal does nothing, and it stays so.
#[test]
fn a_signal_that_was_ignored_from_the_start_ends_no_run() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = fake_rig(1);
    let command = run(&rig, &quick());
    let mut nohup = Command::new("/bin/sh");
    nohup
        .args(["-c", "trap '' HUP INT; exec \"$@\"", "sh"])
        .arg(command.get_program())
        .args(command.get_args())
        .envs(command.get_envs().filter_map(|(k, v)| Some((k, v?))))
        .stdout(Stdio::null());
    let mut child = Running(nohup.spawn().unwrap());
    wait_for("the container to be started", || {
        rig.root.join("up").exists()
    });
    signal(child.0.id(), "-HUP");
    signal(child.0.id(), "-INT");
    std::fs::write(rig.root.join("gate"), "").unwrap();
    child.0.wait().unwrap();
    let reason = recorded(&rig)["refusal"]["reason"].to_string();
    assert!(!reason.contains("interrupted"), "{reason}");
}

#[test]
fn stop_takes_a_waiting_run_out_of_the_queue_and_leaves_the_one_at_work() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = fake_rig(1);
    let mut first = Running(run(&rig, &quick()).spawn().unwrap());
    wait_for("the container to be started", || {
        rig.root.join("up").exists()
    });
    let mut second = Running(run(&rig, &quick()).spawn().unwrap());
    let waiting = live(&rig, "waiters", |_| true);
    let name = waiting["localName"].as_str().unwrap();
    assert_eq!(
        stop(&rig, name),
        (json!({"ok": true, "run": name}), Some(0))
    );
    second.0.wait().unwrap();
    assert_eq!(recorded(&rig)["verdict"], "refused");
    assert!(first.0.try_wait().unwrap().is_none(), "the other goes on");
    let (answer, code) = stop(&rig, name);
    assert_eq!((answer["ok"].clone(), code), (json!(false), Some(2)));
}

/// A process that is suspended cannot answer. It is not killed, and the command says that it did not stop.
#[test]
fn stop_never_kills_a_run_that_does_not_answer() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = fake_rig(1);
    let mut child = Running(run(&rig, &quick()).spawn().unwrap());
    wait_for("the container to be started", || {
        rig.root.join("up").exists()
    });
    let name = live(&rig, "holders", |_| true)["localName"].clone();
    signal(child.0.id(), "-STOP");
    let (answer, code) = stop(&rig, name.as_str().unwrap());
    assert_eq!(code, Some(2), "{answer}");
    let reason = answer["refusal"]["reason"].as_str().unwrap();
    assert!(reason.contains("did not stop within 30 s"), "{reason}");
    assert!(child.0.try_wait().unwrap().is_none());
    signal(child.0.id(), "-CONT");
    std::fs::write(rig.root.join("gate"), "").unwrap();
    child.0.wait().unwrap();
    assert_eq!(recorded(&rig)["verdict"], "refused");
}

/// The local names and pids of the runs that hold a slot.
fn holders(rig: &Rig) -> Vec<(String, u32)> {
    let status = status(rig);
    let all = status["holders"].as_array().unwrap().iter();
    all.filter_map(|h| {
        let data = &h["envelope"]["data"];
        Some((
            data["localName"].as_str()?.to_owned(),
            data["pid"].as_u64()? as u32,
        ))
    })
    .collect()
}

/// Four runs of one server: one process killed, one call cancelled, and the other two at work until the server
/// ends.
#[test]
fn nothing_that_ends_one_run_of_a_server_touches_another() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = fake_rig(4);
    let root = rig.root.to_str().unwrap().to_owned();
    let fake = format!("{root}/bin/container");
    let env = [
        (common::FAKE_CONTAINER, fake.as_str()),
        ("ES_FAKE_RIG", root.as_str()),
    ];
    let mut client = common::McpClient::start_with(&rig.data, &env, Stdio::inherit());
    let mut calls = Vec::new();
    for n in 1..=4 {
        // One at a time, so each call is known by its run.
        let before = holders(&rig);
        let id = client.send_call("sandbox_run", &quick());
        wait_for("the run to hold its slot", || holders(&rig).len() == n);
        let mut now = holders(&rig);
        now.retain(|h| !before.contains(h));
        calls.push((id, now.remove(0)));
    }
    let entry = status(&rig)["holders"][0]["envelope"]["data"]["entry"].clone();
    assert_eq!(entry, "mcp");
    let pids: std::collections::HashSet<_> = calls.iter().map(|(_, (_, pid))| pid).collect();
    assert_eq!(pids.len(), 4, "a process for each run");
    let left = |names: &[usize]| {
        let mut want: Vec<_> = names.iter().map(|n| calls[*n].1.clone()).collect();
        let mut have = holders(&rig);
        want.sort();
        have.sort();
        assert_eq!(have, want);
    };

    signal(calls[0].1.1, "-KILL");
    let reply = client
        .reply_within(calls[0].0, Duration::from_secs(5))
        .unwrap();
    let said = reply["error"]["message"].as_str().unwrap();
    assert!(said.contains("without a verdict"), "{reply}");
    left(&[1, 2, 3]);

    client.cancel(calls[1].0);
    let gate = rig.root.join("gate");
    // The fake holds every start until the gate is there; a run asked to end is refused once its own returns.
    signal(calls[1].1.1, "-0");
    left(&[1, 2, 3]);
    assert!(client.close_and_wait(Duration::from_secs(7)).is_some());
    std::fs::write(&gate, "").unwrap();
    wait_for("the runs to end with their server", || {
        holders(&rig).is_empty()
    });
    wait_for("their lines", || {
        let text = std::fs::read_to_string(rig.data.join("journal/runs.jsonl"));
        text.is_ok_and(|t| t.lines().count() == 3)
    });
    let journal = std::fs::read_to_string(rig.data.join("journal/runs.jsonl")).unwrap();
    for line in journal.lines() {
        let line: Value = serde_json::from_str(line).unwrap();
        let name = line["data"]["localName"].as_str().unwrap();
        let reason = line["data"]["verdict"]["refusal"]["reason"]
            .as_str()
            .unwrap();
        // A server that ends in order tells its runs, and one that does not is seen to be gone.
        let by_caller = reason.contains("its caller interrupted it");
        let with_server =
            name != calls[1].1.0 && reason.contains("the process that started it ended");
        assert!(by_caller || with_server, "{line}");
    }
}

#[cfg(feature = "integration")]
mod at_work {
    use std::os::unix::process::CommandExt;

    use super::*;

    /// One rig for each backend, with a run at work in it: it has printed, and a process of its own outlives the shell.
    fn at_work(native: bool) -> Option<(Rig, Value)> {
        let rig = Rig::new();
        let backend = if native {
            "macos-native"
        } else {
            "apple-container"
        };
        if native {
            rig.setup_launchers();
            rig.write_policy(&policy(&rig.root, &[], "alpine"));
        } else {
            if !common::container_ready("alpine") {
                return None;
            }
            let bounds = policy(&rig.root, &[], "alpine");
            rig.write_policy(&bounds);
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(&rig.data, mode).unwrap();
        }
        let spec = json!({
            "backend": backend,
            "argv": ["/bin/sh", "-c", "echo up; sleep 47 & sleep 47"],
            "project": rig.project("p", &[("a", "b")]),
            "limits": {"timeoutMs": 60000, "memoryMiB": 128},
        });
        Some((rig, spec))
    }

    fn assert_interrupted(rig: &Rig, native: bool, who: &str) {
        let verdict = recorded(rig);
        assert_eq!(verdict["verdict"], "interrupted", "{verdict}");
        let memory = if native { "soft" } else { "hard" };
        assert_eq!(verdict["enforced"]["memory"], memory);
        assert_eq!(verdict["stdout"], "up\n", "the output it had: {verdict}");
        let why = verdict["interruption"].as_str().unwrap();
        assert!(
            why.contains(who) && !why.contains("could not be seen"),
            "{why}"
        );
        let work = if native {
            "work/native"
        } else {
            "work/container"
        };
        assert_eq!(left_in(&rig.data.join(work)), 0);
        let sleeping = Command::new("/usr/bin/pgrep")
            .args(["-f", "^sleep 47"])
            .output();
        assert!(
            sleeping.unwrap().stdout.is_empty() || !native,
            "a process was left"
        );
        let list = Command::new("container").args(["list", "--quiet"]).output();
        let names = String::from_utf8(list.unwrap().stdout).unwrap();
        let name = std::fs::read_to_string(rig.data.join("journal/runs.jsonl")).unwrap();
        let name: Value = serde_json::from_str(&name).unwrap();
        assert!(!names.contains(name["data"]["localName"].as_str().unwrap()));
    }

    /// Each end of a run at work, on `native` or in a container.
    fn every_end(native: bool) {
        for who in [
            "its caller interrupted it",
            "the user stopped it",
            "the process that started it ended",
        ] {
            let Some((rig, spec)) = at_work(native) else {
                return;
            };
            let mut command = run(&rig, &spec);
            let mut child = if who.starts_with("the process") {
                // A shell starts the run and is then killed.
                let args = command.get_args().map(|a| a.to_owned()).collect::<Vec<_>>();
                let mut shell = Command::new("/bin/sh");
                shell
                    .args(["-c", "\"$@\" --with-parent & wait", "sh"])
                    .arg(command.get_program())
                    .args(args)
                    .env("EXPLOSIVE_SANDBOX_DATA", &rig.data)
                    .stdout(Stdio::null());
                Running(shell.spawn().unwrap())
            } else {
                Running(command.process_group(0).spawn().unwrap())
            };
            let run = live(&rig, "holders", |r| r["startedAt"].is_string());
            std::thread::sleep(Duration::from_millis(500));
            match who {
                "the user stopped it" => {
                    let name = run["localName"].as_str().unwrap();
                    assert_eq!(stop(&rig, name).1, Some(0));
                }
                "its caller interrupted it" => {
                    // As a terminal does: to the whole group.
                    signal(child.0.id(), "-INT");
                }
                _ => child.0.kill().unwrap(),
            }
            let journal = rig.data.join("journal/runs.jsonl");
            wait_for("the line in the journal", || {
                std::fs::read_to_string(&journal).is_ok_and(|t| t.ends_with('\n'))
            });
            let _ = child.0.wait();
            wait_for("the stage to go", || {
                left_in(&rig.data.join(if native {
                    "work/native"
                } else {
                    "work/container"
                })) == 0
            });
            assert_interrupted(&rig, native, who);
        }
    }

    #[test]
    fn container_a_run_at_work_ends_as_interrupted_by_every_way_of_asking() {
        every_end(false);
    }

    #[test]
    fn native_a_run_at_work_ends_as_interrupted_by_every_way_of_asking() {
        every_end(true);
    }
}
