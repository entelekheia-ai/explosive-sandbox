// SPDX-License-Identifier: Apache-2.0
//! The moment a command starts, as the queue's file has it, through the built binary on both backends. Needs
//! what the other tests under the `integration` feature need.
#![cfg(feature = "integration")]

mod common;

use std::io::{Read, Write};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use common::{Rig, container_ready, policy};
use serde_json::{Value, json};

/// A run in a process of its own; killed when dropped.
struct Run(Child);

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Run {
    fn start(rig: &Rig, spec: &Value) -> Run {
        let mut child = rig
            .cmd()
            .args(["run", "--spec", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(spec.to_string().as_bytes()).unwrap();
        Run(child)
    }

    fn verdict(mut self) -> Value {
        let mut text = String::new();
        let mut out = self.0.stdout.take().unwrap();
        out.read_to_string(&mut text).unwrap();
        serde_json::from_str(&text).unwrap()
    }
}

/// The data of the only holder in the status, once `ready` says so of it.
fn holder(rig: &Rig, ready: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let out = rig.cmd().arg("status").output().unwrap();
        let status: Value = serde_json::from_slice(&out.stdout).unwrap();
        let data = &status["holders"][0]["envelope"]["data"];
        if data.is_object() && ready(data) {
            return data.clone();
        }
        assert!(Instant::now() < end, "{:#}", status);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn started(data: &Value) -> bool {
    data["startedAt"].is_string()
}

fn native_rig() -> Rig {
    let rig = Rig::new();
    rig.setup_launchers();
    rig.write_policy(&policy(&rig.root, &[], "alpine"));
    rig
}

fn native(rig: &Rig, seconds: &str) -> Value {
    json!({
        "argv": ["/bin/sleep", seconds],
        "project": rig.project("p", &[("a", "b")]),
        "backend": "macos-native",
        "limits": {"timeoutMs": 30000},
    })
}

/// The second run, over a data directory of its own whose slots are all free, waits for the first to let go of the user's
/// lock: all that time it has none.
#[test]
fn a_native_run_behind_the_users_lock_has_no_start_until_it_starts() {
    let (first, second) = (native_rig(), native_rig());
    let a = Run::start(&first, &native(&first, "4"));
    let before = holder(&first, started);
    assert_eq!(before["timeoutMs"], 30000);
    let b = Run::start(&second, &native(&second, "2"));
    common::wait_for("the second to wait for the first", || {
        common::status(&second)["waiters"][0]["waitsFor"] == "native"
    });
    std::thread::sleep(Duration::from_secs(1));
    let waiting = common::status(&second);
    assert_eq!(waiting["holders"], json!([]), "{waiting}");
    let a = a.verdict();
    let after = holder(&second, started);
    // The first had 4 s to run: RFC 3339 in UTC compares as text.
    let at = |data: &Value, of: &str| data[of].as_str().unwrap().to_owned();
    assert!(at(&after, "startedAt") > at(&before, "startedAt"));
    assert!(at(&after, "startedAt") > at(&after, "heldSince"));
    for verdict in [a, b.verdict()] {
        assert_eq!(verdict["verdict"], "ok", "{verdict}");
        assert_eq!(verdict["enforced"]["memory"], "soft");
    }
}

#[test]
fn a_container_run_has_its_start_while_its_command_works() {
    if !container_ready("alpine") {
        eprintln!("skipped: Apple container with alpine is not available");
        return;
    }
    let rig = Rig::new();
    rig.write_policy(&policy(&rig.root, &[], "alpine"));
    let mut spec = native(&rig, "4");
    spec["argv"][0] = json!("sleep");
    spec["backend"] = json!("apple-container");
    let manifest = std::path::Path::new(spec["project"].as_str().unwrap()).join("package.json");
    std::fs::write(manifest, r#"{"name":"labelled"}"#).unwrap();
    let run = Run::start(&rig, &spec);
    assert!(!started(&holder(&rig, |_| true)), "the VM is not up yet");
    let data = holder(&rig, started);
    assert!(data["startedAt"].as_str() > data["heldSince"].as_str());
    let name = format!("es-{}", data["localName"].as_str().unwrap());
    let out = std::process::Command::new("container")
        .args(["inspect", &name])
        .output()
        .unwrap();
    let inspected = String::from_utf8(out.stdout).unwrap().replace(' ', "");
    for label in [
        r#""local.explosive-sandbox.project":"labelled""#.to_owned(),
        format!(
            r#""local.explosive-sandbox.memory-mib":"{}""#,
            data["ceilingMiB"]
        ),
    ] {
        assert!(inspected.contains(&label), "{label}: {inspected}");
    }
    let verdict = run.verdict();
    assert_eq!(verdict["verdict"], "ok", "{verdict}");
    assert_eq!(verdict["enforced"]["memory"], "hard");
}
