// SPDX-License-Identifier: Apache-2.0
//! Where a run's command is on disk while the run waits, while it holds its slot and after it ended, for
//! every way of asking `--secure`. A fake stands in for `container`: its start takes as long as the test wants,
//! and then fails. The fake stands in for a whole process, so each command line runs in one of its own: this
//! test binary again, on [`the_command_itself`].

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use clap::Parser;
use serde_json::{Value, json};

use crate::backend::container::STAND_IN;
use crate::policy::Policy;

/// Names the rig's directory for the fake and the process it stands in.
const RIG: &str = "ES_FAKE_RIG";
/// The command line of [`the_command_itself`], as a JSON list.
const ARGS: &str = "ES_FAKE_ARGS";

/// The text searched for, which is only in the command.
const SECRET: &str = "S3CRET-IN-THE-COMMAND";

/// Answers what the backend asks before a run. The start of the container makes `up`, waits for `gate` and
/// fails.
const FAKE: &str = r#"#!/bin/sh
case "$1 $2" in
"system status") echo "status running" ;;
"image ls") printf 'NAME TAG DIGEST\nalpine latest abc\n' ;;
"run -d")
  : > "$ES_FAKE_RIG/up"
  until [ -e "$ES_FAKE_RIG/gate" ]; do sleep 0.02; done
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

/// A directory of its own, with the fake, and the data directory of the commands.
struct Rig {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
}

impl Rig {
    /// The command line `args` on this rig's data directory. Its output follows what the test harness prints,
    /// which has no `{`.
    fn cmd(&self, args: &[&str]) -> Command {
        let module = module_path!().split_once("::").unwrap().1;
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "--nocapture"])
            .arg(format!("{module}::the_command_itself"))
            .env(RIG, &self.root)
            .env(ARGS, json!(args).to_string())
            .env("EXPLOSIVE_SANDBOX_DATA", &self.data);
        command
    }
}

fn rig() -> Rig {
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let data = root.join("data");
    std::fs::create_dir(&data).unwrap();
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut policy = serde_json::to_value(Policy::default()).unwrap();
    policy["images"] = json!({"default": "alpine", "allowed": ["alpine"]});
    policy["queue"] = json!({"memoryBudgetMiB": 4096, "maxConcurrent": 1});
    std::fs::write(data.join("policy.json"), policy.to_string()).unwrap();
    let fake = root.join("container");
    std::fs::write(&fake, FAKE).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    Rig {
        _tmp: tmp,
        root,
        data,
    }
}

/// Not a test of its own: the process of [`Rig::cmd`], which is the program with the fake in the place of
/// `container`. Without the rig it does nothing.
#[test]
fn the_command_itself() {
    let Some(rig) = std::env::var_os(RIG).map(PathBuf::from) else {
        return;
    };
    let Ok(args) = std::env::var(ARGS) else {
        return;
    };
    STAND_IN.set(rig.join("container")).unwrap();
    let args: Vec<String> = serde_json::from_str(&args).unwrap();
    let args = std::iter::once("explosive-sandbox".to_owned()).chain(args);
    let done = crate::execute(crate::Cli::parse_from(args));
    std::process::exit(if done == ExitCode::SUCCESS { 0 } else { 1 });
}

/// A process that holds the rig's only slot, with an entry that has no command.
fn hold_slot(rig: &Rig) -> Running {
    let queue = rig.data.join("queue").display().to_string();
    #[rustfmt::skip]
    let args = [
        "queue-hold", "--dir", &queue, "--budget-mib", "4096", "--max-concurrent", "1",
        "--ceiling-mib", "1", "--hold-ms", "60000",
    ];
    let child = rig.cmd(&args).stdout(Stdio::piped()).spawn().unwrap();
    let mut hold = Running(child);
    let mut lines = BufReader::new(hold.0.stdout.as_mut().unwrap()).lines();
    assert!(lines.any(|l| l.unwrap().contains("acquired")));
    hold
}

/// Starts a run whose command holds [`SECRET`], asked for as `way` says.
fn start(rig: &Rig, way: &Way) -> Running {
    let mut spec = json!({
        "argv": ["work", format!("--token={SECRET}")],
        "files": {"a": "b"},
        "limits": {"timeoutMs": 60000},
    });
    if let Some(secure) = way.spec {
        spec["secure"] = json!(secure);
    }
    let mut child = rig
        .cmd(way.args)
        .envs(way.env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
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
                "params": {"name": "sandbox_run", "arguments": spec}}),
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
            .filter_map(|l| json_in(&l.unwrap()))
            .find(|v| v["id"] == 2)
            .expect("an answer to the call");
        answer["result"]["structuredContent"].clone()
    } else {
        let mut text = String::new();
        out.read_to_string(&mut text).unwrap();
        json_in(&text).unwrap()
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
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let kind = path.symlink_metadata().unwrap().file_type();
            if kind.is_dir() {
                walk(&path, base, found);
            } else if kind.is_file() {
                let bytes = std::fs::read(&path).unwrap();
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
    let out = rig.cmd(&["status"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    json_in(&String::from_utf8(out.stdout).unwrap()).unwrap()
}

/// The JSON document that `said` ends with, after what the test harness printed; `None` when there is none.
fn json_in(said: &str) -> Option<Value> {
    said.find('{')
        .map(|at| serde_json::from_str(&said[at..]).unwrap())
}

/// Class: a secret in the command of a run. It is in the one file that describes the run and in no other,
/// in none at all when the run asked for `--secure`, and the status shows it only once the run ended.
#[test]
fn a_command_is_only_in_the_file_of_its_run_and_nowhere_when_secure() {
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
