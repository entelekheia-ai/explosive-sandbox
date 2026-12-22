// SPDX-License-Identifier: Apache-2.0
//! `containerService`: what a run does when Apple's container system is stopped. The test stops the
//! system, runs once per policy and variable combination, and starts it again whatever happens. It is
//! one test, and this file is its own test binary, so no other container test runs while it is stopped.
#![cfg(feature = "integration")]

mod common;

use std::io::Write;
use std::process::{Command, Stdio};

use common::{Rig, container_ready, policy};
use serde_json::{Value, json};

/// Starts the container system when dropped, a panic's unwinding included.
struct RestartOnDrop;

impl Drop for RestartOnDrop {
    fn drop(&mut self) {
        let _ = Command::new("container")
            .args(["system", "start", "--disable-kernel-install"])
            .stdin(Stdio::null())
            .status();
        let running = Command::new("container")
            .args(["system", "status"])
            .output()
            .is_ok_and(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .any(|l| l.split_whitespace().collect::<Vec<_>>() == ["status", "running"])
            });
        if !running {
            eprintln!(
                "ERROR: the container system is NOT running after the test; start it by hand"
            );
            // A panic inside a drop that runs during unwinding would abort the process.
            if !std::thread::panicking() {
                panic!("the container system did not restart");
            }
        }
    }
}

fn stop() {
    let status = Command::new("container")
        .args(["system", "stop"])
        .stdin(Stdio::null())
        .status()
        .expect("`container` runs");
    assert!(status.success(), "`container system stop` failed");
}

fn run_once(rig: &Rig, env: Option<&str>) -> Value {
    let mut cmd = rig.cmd();
    cmd.env_remove("EXPLOSIVE_SANDBOX_CONTAINER_SERVICE");
    if let Some(v) = env {
        cmd.env("EXPLOSIVE_SANDBOX_CONTAINER_SERVICE", v);
    }
    let mut child = cmd
        .args(["run", "--spec", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let spec = json!({"argv": ["/bin/sh", "-c", "echo hi"], "backend": "apple-container", "files": {"a.txt": "x"}});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    serde_json::from_slice(&out.stdout).expect("stdout is one verdict")
}

#[test]
fn a_stopped_container_system_is_started_only_when_policy_and_variable_both_say_start() {
    if !container_ready("alpine") {
        eprintln!("skipped: Apple container with the alpine image is not available");
        return;
    }
    let rig = Rig::new();
    let _restart = RestartOnDrop;
    let write = |service: Option<&str>| {
        let mut p = policy(&rig.root, &[], "alpine");
        if let Some(s) = service {
            p["containerService"] = json!(s);
        }
        rig.write_policy(&p);
    };

    // Refused: the key is absent, or `refuse`, or the variable says `refuse`; the system stays stopped.
    for (service, env) in [
        (None, None),
        (Some("refuse"), Some("start")),
        (Some("start"), Some("refuse")),
    ] {
        stop();
        write(service);
        let v = run_once(&rig, env);
        assert_eq!(v["verdict"], "refused", "{service:?} {env:?}: {v}");
        assert_eq!(
            v["refusal"]["key"], "containerService",
            "{service:?} {env:?}: {v}"
        );
    }

    // An unknown value is refused naming the variable, whatever the policy says.
    write(Some("start"));
    let v = run_once(&rig, Some("yes"));
    assert_eq!(v["verdict"], "refused", "{v}");
    assert!(
        v["refusal"]["reason"]
            .as_str()
            .unwrap()
            .contains("EXPLOSIVE_SANDBOX_CONTAINER_SERVICE"),
        "{v}"
    );

    // Started: policy `start` with the variable `start` or unset.
    for env in [Some("start"), None] {
        stop();
        write(Some("start"));
        let v = run_once(&rig, env);
        assert_eq!(v["verdict"], "ok", "{env:?}: {v}");
        assert_eq!(v["stdout"], "hi\n", "{env:?}: {v}");
        assert_eq!(v["enforced"]["memory"], "hard", "{env:?}: {v}");
    }
}
