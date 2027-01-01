// SPDX-License-Identifier: Apache-2.0
//! Where a run's command is on disk while the run waits, while it holds its slot and after it ended, for
//! every way of asking `--secure`. The runs go through the built binary with a fake `container`: starting the container takes as long as the test wants, and then fails.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use common::{Rig, policy};
use serde_json::{Value, json};

/// The text searched for, which is only in the command.
const SECRET: &str = "S3CRET-IN-THE-COMMAND";

/// Answers what the backend asks before a run. The start of the container makes `up`, waits for `gate` and
/// fails.
const FAKE: &str = r#"#!/bin/sh
case "$1 $2" in
"system status") echo "status running" ;;
"image ls") echo alpine:latest ;;
"run -d")
  : > "$ES_FAKE_RIG/up"
  until [ -e "$ES_FAKE_RIG/gate" ] || [ ! -d "$ES_FAKE_RIG" ]; do sleep 0.02; done
  echo 'the fake never starts' >&2
  exit 1 ;;
esac
"#;

/// One way of asking for a run.
struct Way {
    args: &'static [&'static str],
    env: &'static [(&'static str, &'static str)],
    spec: Option<bool>,
    secure: bool,
}

const CLI: &[&str] = &["run", "--spec", "-"];
const CLI_SECURE: &[&str] = &["run", "--spec", "-", "--secure"];
const MCP: &[&str] = &["mcp"];
const MCP_SECURE: &[&str] = &["mcp", "--secure"];
const ENV: &[(&str, &str)] = &[("EXPLOSIVE_SANDBOX_SECURE", "true")];
const PLUGIN_ENV: &[(&str, &str)] = &[("EXPLOSIVE_SANDBOX_PLUGIN_SECURE", "true")];

const fn way(
    args: &'static [&'static str],
    env: &'static [(&'static str, &'static str)],
    spec: Option<bool>,
    secure: bool,
) -> Way {
    Way {
        args,
        env,
        spec,
        secure,
    }
}

const WAYS: [Way; 12] = [
    way(CLI, &[], None, false),
    way(CLI, &[], Some(false), false),
    way(CLI, &[], Some(true), true),
    way(CLI, ENV, None, true),
    way(CLI, PLUGIN_ENV, Some(false), true),
    way(CLI_SECURE, &[], None, true),
    way(MCP, &[], None, false),
    way(MCP, &[], Some(false), false),
    way(MCP, &[], Some(true), true),
    way(MCP, ENV, None, true),
    way(MCP, PLUGIN_ENV, Some(false), true),
    way(MCP_SECURE, &[], None, true),
];

/// Killed when dropped, so a failed test leaves no process behind.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn rig() -> Rig {
    let rig = Rig::new();
    let mut policy = policy(&rig.root, &[], "alpine");
    policy["queue"]["maxConcurrent"] = json!(1);
    rig.write_policy(&policy);
    std::fs::set_permissions(&rig.data, std::fs::Permissions::from_mode(0o700)).unwrap();
    let bin = rig.root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(bin.join("container"), FAKE).unwrap();
    let mode = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(bin.join("container"), mode).unwrap();
    rig
}

/// A process that holds the rig's only slot, with an entry that has no command.
fn hold_slot(rig: &Rig) -> Running {
    let child = rig
        .cmd()
        .args(["queue-hold", "--dir"])
        .arg(rig.data.join("queue"))
        .args(["--budget-mib", "4096", "--max-concurrent", "1"])
        .args(["--ceiling-mib", "1", "--hold-ms", "60000"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut hold = Running(child);
    let mut line = String::new();
    BufReader::new(hold.0.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.starts_with("acquired"), "{line:?}");
    hold
}

/// Starts a run whose command holds [`SECRET`], asked for as `way` says.
fn start(rig: &Rig, way: &Way) -> Running {
    start_into(rig, way, Stdio::piped())
}

/// [`start`], with what it prints going to `out`.
fn start_into(rig: &Rig, way: &Way, out: Stdio) -> Running {
    let mut spec = json!({
        "argv": ["work", format!("--token={SECRET}")],
        "files": {"a": "b"},
        "limits": {"timeoutMs": 60000},
    });
    if let Some(secure) = way.spec {
        spec["secure"] = json!(secure);
    }
    let mut child = rig
        .cmd()
        .args(way.args)
        .env(common::FAKE_CONTAINER, rig.root.join("bin/container"))
        .env("ES_FAKE_RIG", &rig.root)
        .envs(way.env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(out)
        .spawn()
        .unwrap();
    let input = if way.args[0] == "mcp" {
        [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": common::called("sandbox_run", &spec)}),
        ]
        .map(|m| format!("{m}\n"))
        .concat()
    } else {
        spec.to_string()
    };
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    if way.args[0] == "mcp" {
        // The server ends when its input does.
        child.stdin = Some(stdin);
    }
    Running(child)
}

/// Waits for the run's verdict and for its process to end.
fn verdict(run: &mut Running, way: &Way) -> Value {
    let mut out = BufReader::new(run.0.stdout.take().unwrap());
    let verdict = if way.args[0] == "mcp" {
        let answer = out
            .lines()
            .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
            .find(|v| v["id"] == 2)
            .expect("an answer to the call");
        answer["result"]["structuredContent"].clone()
    } else {
        let mut text = String::new();
        out.read_to_string(&mut text).unwrap();
        serde_json::from_str(&text).unwrap()
    };
    drop(run.0.stdin.take());
    assert!(run.0.wait().unwrap().success());
    verdict
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The files under `dir` that hold [`SECRET`], by their path in it.
fn files_with_the_secret(dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, found: &mut Vec<String>) {
        // A folder of a run that ended can go while it is walked.
        let entries = match std::fs::read_dir(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            entries => entries.unwrap(),
        };
        for entry in entries {
            let path = match entry {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                entry => entry.unwrap().path(),
            };
            // What a run uses is written anew each second, by a file that then takes the name of the old one.
            let kind = match path.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                there => there.unwrap().file_type(),
            };
            if kind.is_dir() {
                walk(&path, base, found);
            } else if kind.is_file() {
                let bytes = match std::fs::read(&path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    read => read.unwrap(),
                };
                if bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()) {
                    let name = path.strip_prefix(base).unwrap();
                    found.push(name.display().to_string());
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found
}

fn status(rig: &Rig) -> Value {
    let out = rig.cmd().arg("status").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    serde_json::from_slice(&out.stdout).unwrap()
}

/// Class: a secret in the command of a run. It is in the one file that describes the run and in no other,
/// in none at all when the run asked for `--secure`, and the status shows it only once the run ended.
#[test]
fn a_command_is_only_in_the_file_of_its_run_and_nowhere_when_secure() {
    if !common::takes_a_fake() {
        return;
    }
    std::thread::scope(|s| {
        for (i, way) in WAYS.iter().enumerate() {
            s.spawn(move || {
                let what = format!("way {i}: {:?} {:?} {:?}", way.args, way.env, way.spec);
                let rig = rig();
                let only = |place: &str| match way.secure {
                    true => Vec::new(),
                    false => vec![place.to_owned()],
                };
                let hold = hold_slot(&rig);
                let mut run = start(&rig, way);

                let mut waiter = Value::Null;
                wait_for("the run waits", || {
                    waiter = status(&rig)["waiters"][0].clone();
                    !waiter.is_null()
                });
                let name = waiter["envelope"]["data"]["localName"].as_str().unwrap();
                let file = format!("queue/waiting/{name}.json");
                assert_eq!(files_with_the_secret(&rig.data), only(&file), "{what}");
                assert!(!status(&rig).to_string().contains(SECRET), "{what}");
                assert_eq!(waiter["envelope"]["data"]["timeoutMs"], 60000, "{what}");

                drop(hold);
                wait_for("the container starts", || rig.root.join("up").exists());
                assert_eq!(
                    files_with_the_secret(&rig.data),
                    only("queue/slot-0"),
                    "{what}"
                );
                let held = status(&rig);
                assert!(!held.to_string().contains(SECRET), "{what}");
                assert_eq!(held["holders"][0]["clipped"], Value::Null, "{what}");
                let text = std::fs::read_to_string(rig.data.join("queue/slot-0")).unwrap();
                assert_eq!(text.contains("\"argv\""), !way.secure, "{what}: {text}");
                assert!(!text.contains("startedAt"), "{what}: {text}");

                std::fs::write(rig.root.join("gate"), "").unwrap();
                let verdict = verdict(&mut run, way);
                assert_eq!(verdict["verdict"], "refused", "{what}: {verdict}");
                assert_eq!(verdict["enforced"]["memory"], "hard", "{what}");
                assert_eq!(
                    files_with_the_secret(&rig.data),
                    only("journal/runs.jsonl"),
                    "{what}"
                );
                // The fake is not Apple's, and the line says so, `--secure` or not.
                let line = std::fs::read_to_string(rig.data.join("journal/runs.jsonl")).unwrap();
                let line: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(line["data"]["containerSignedByApple"], false, "{what}");
                assert_eq!(line["data"]["formatVersion"], 1, "{what}");
                let ended = status(&rig);
                assert_eq!(ended["recent"].as_array().unwrap().len(), 1, "{what}");
                let shown = ended.to_string().contains(SECRET);
                assert_eq!(shown, !way.secure, "{what}");
            });
        }
    });
}

/// Class: another process holds the queue's lock from the moment the run has its slot. The verdict is the
/// same and at most a second late, and the slot is free.
#[test]
fn a_queue_lock_held_by_another_process_delays_the_end_by_a_second_at_most() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = rig();
    let mut run = start(&rig, &WAYS[0]);
    wait_for("the container starts", || rig.root.join("up").exists());
    let lock = std::fs::File::open(rig.data.join("queue/queue.lock")).unwrap();
    lock.lock().unwrap();
    std::fs::write(rig.root.join("gate"), "").unwrap();
    let start = Instant::now();
    let verdict = verdict(&mut run, &WAYS[0]);
    assert!(start.elapsed() < Duration::from_secs(4), "{verdict}");
    let reason = verdict["refusal"]["reason"].as_str().unwrap();
    assert!(reason.contains("the fake never starts"), "{verdict}");
    assert_eq!(verdict["enforced"]["memory"], "hard");
    let slot = std::fs::File::open(rig.data.join("queue/slot-0")).unwrap();
    slot.try_lock().expect("the slot is free");
    drop(slot);
    // What it could not empty goes with the next run that takes a slot.
    let slot = "queue/slot-0".to_owned();
    assert!(files_with_the_secret(&rig.data).contains(&slot));
    drop(lock);
    drop(hold_slot(&rig));
    assert!(!files_with_the_secret(&rig.data).contains(&slot));
}

#[test]
fn a_run_whose_reader_has_gone_cleans_up_and_exits_by_itself() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = rig();
    let (reader, writer) = common::pipe(&rig.root.join("pipe"));
    let mut run = start_into(&rig, &WAYS[0], writer.into());
    wait_for("the container to be started", || {
        rig.root.join("up").exists()
    });
    drop(reader);
    std::fs::write(rig.root.join("gate"), "").unwrap();
    let status = run.0.wait().unwrap();
    assert_eq!(status.code(), Some(1), "not ended by a signal: {status:?}");
    let left = std::fs::read_dir(rig.data.join("work/container")).unwrap();
    assert_eq!(left.count(), 0, "the stage is removed");
    let journal = std::fs::read_to_string(rig.data.join("journal/runs.jsonl")).unwrap();
    assert_eq!(journal.lines().count(), 1);
}
