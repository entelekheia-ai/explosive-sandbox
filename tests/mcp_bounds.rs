// SPDX-License-Identifier: Apache-2.0
//! What a burst of `sandbox_run` calls cannot do to the MCP server: run after being cancelled, starve
//! `sandbox_validate` and `sandbox_status`, or keep the process alive after the client left. Each test holds the only queue
//! slot with `queue-hold`, so the calls under test stand in the queue. They reach it only on a backend
//! that probes, so they need signed launchers (built and signed here through `setup --launchers`).
#![cfg(feature = "integration")]

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::time::Duration;

use common::{McpClient, Rig, bin, policy};
use serde_json::{Value, json};

/// A rig with signed launchers, a one-slot policy and a native spec that fits it.
fn rig_with_one_slot() -> (Rig, Value) {
    let rig = Rig::new();
    let project = rig.project("p", &[("input.txt", "x")]);
    rig.setup_launchers();
    let mut policy = policy(&rig.root, &[], "alpine");
    policy["queue"]["maxConcurrent"] = json!(1);
    rig.write_policy(&policy);
    let spec = json!({
        "argv": ["/bin/sh", "-c", "echo ran"],
        "project": project,
        "backend": "macos-native",
        "limits": {"memoryMiB": 77, "timeoutMs": 60000}
    });
    (rig, spec)
}

/// Holds the rig's only queue slot, reserving 1 MiB, for `hold_ms`; returns once it is held.
fn hold_slot(rig: &Rig, hold_ms: u64) -> Child {
    let mut child = bin()
        .args(["queue-hold", "--dir"])
        .arg(rig.data.join("queue"))
        .args(["--budget-mib", "4096", "--max-concurrent", "1"])
        .args(["--ceiling-mib", "1", "--hold-ms", &hold_ms.to_string()])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.starts_with("acquired"), "{line:?}");
    child
}

/// The ceiling of the entry last written to the queue's only slot; `None` before there is one.
fn slot_ceiling(rig: &Rig) -> Option<u64> {
    let text = std::fs::read_to_string(rig.data.join("queue/slot-0")).ok()?;
    let entry: Value = serde_json::from_str(&text).ok()?;
    entry["data"]["ceilingMiB"].as_u64()
}

#[test]
fn a_cancelled_run_queued_behind_a_held_slot_never_takes_it() {
    let (rig, spec) = rig_with_one_slot();
    let mut holder = hold_slot(&rig, 60_000);
    let mut client = McpClient::start(&rig.data);
    let id = client.send_call("sandbox_run", &spec);
    std::thread::sleep(Duration::from_millis(800));
    client.cancel(id);
    std::thread::sleep(Duration::from_millis(400));
    // Leave the client open past the holder: the slot is then free for a run that still wanted it. A killed
    // holder leaves its entry there, which only a run that takes the slot replaces.
    holder.kill().unwrap();
    holder.wait().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        slot_ceiling(&rig),
        Some(1),
        "the cancelled run took the slot"
    );
    assert!(client.close_and_wait(Duration::from_secs(6)).is_some());
}

#[test]
fn with_the_pending_cap_full_validate_and_status_answer_and_the_extra_run_is_refused() {
    let (rig, spec) = rig_with_one_slot();
    let mut holder = hold_slot(&rig, 20_000);
    let mut client = McpClient::start(&rig.data);
    for _ in 0..4 {
        client.send_call("sandbox_run", &spec);
    }
    std::thread::sleep(Duration::from_millis(500));
    let extra = client.send_call("sandbox_run", &spec);
    let reply = client
        .reply_within(extra, Duration::from_secs(2))
        .expect("the run past the cap was answered at once");
    let verdict = &reply["result"]["structuredContent"];
    assert_eq!(verdict["verdict"], "refused", "{reply}");
    assert!(
        verdict["refusal"]["reason"]
            .as_str()
            .unwrap()
            .contains("pending"),
        "{reply}"
    );
    let validate = client.send_call("sandbox_validate", &spec);
    let reply = client
        .reply_within(validate, Duration::from_secs(2))
        .expect("sandbox_validate was answered while runs were queued");
    assert_eq!(reply["result"]["structuredContent"]["ok"], true, "{reply}");
    let status = client.send_call("sandbox_status", &json!({}));
    let reply = client
        .reply_within(status, Duration::from_secs(2))
        .expect("sandbox_status was answered while runs were queued");
    let document = &reply["result"]["structuredContent"];
    assert_eq!(document["holders"].as_array().unwrap().len(), 1, "{reply}");
    assert_eq!(document["waiters"].as_array().unwrap().len(), 4, "{reply}");
    assert!(client.close_and_wait(Duration::from_secs(8)).is_some());
    holder.kill().unwrap();
    holder.wait().unwrap();
}

#[test]
fn the_server_exits_soon_after_its_input_closes_with_a_call_queued() {
    let (rig, spec) = rig_with_one_slot();
    let mut holder = hold_slot(&rig, 30_000);
    let mut client = McpClient::start(&rig.data);
    client.send_call("sandbox_run", &spec);
    std::thread::sleep(Duration::from_millis(800));
    let took = client
        .close_and_wait(Duration::from_secs(8))
        .expect("the server was still running 8 s after its input closed");
    assert!(took < Duration::from_secs(7), "{took:?}");
    holder.kill().unwrap();
    holder.wait().unwrap();
}

#[test]
fn the_server_exits_soon_after_its_input_closes_with_a_run_in_progress() {
    let (rig, mut spec) = rig_with_one_slot();
    spec["argv"] = json!(["/bin/sh", "-c", "sleep 12"]);
    let mut client = McpClient::start(&rig.data);
    client.send_call("sandbox_run", &spec);
    // The run is past the queue once its slot file records the ceiling.
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while slot_ceiling(&rig) != Some(77) {
        assert!(
            std::time::Instant::now() < end,
            "the run never took the slot"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(500));
    let took = client
        .close_and_wait(Duration::from_secs(10))
        .expect("the server waited for the run it could not stop");
    assert!(took < Duration::from_secs(7), "{took:?}");
}

/// A passed native run of a committed project, and the arguments that save its declaration.
fn a_recorded_run(rig: &Rig) -> (std::path::PathBuf, Value) {
    let project = rig.root.join("repo");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("a"), "1").unwrap();
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "x"],
    ] {
        let done = std::process::Command::new("git")
            .current_dir(&project)
            .args(["-c", "user.name=x", "-c", "user.email=x@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            // No maintenance in the background, which would write in .git while a look at the project lists it.
            .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
            .args(args)
            .status()
            .unwrap();
        assert!(done.success());
    }
    rig.run_cli(
        &json!({"argv": ["/bin/sh", "-c", "true"], "project": project,
        "backend": "macos-native"}),
    );
    let journal = std::fs::read_to_string(rig.data.join("journal/runs.jsonl")).unwrap();
    let line: Value = serde_json::from_str(journal.lines().last().unwrap()).unwrap();
    let arguments = json!({"run": line["data"]["localName"], "repo": project,
        "about": "about", "reading": "reading"});
    (project, arguments)
}

/// Holds the journal's lock, so that a call that keeps an answer stands waiting for it.
fn hold_journal(rig: &Rig) -> std::fs::File {
    let lock = std::fs::File::options()
        .read(true)
        .write(true)
        .open(rig.data.join("journal/journal.lock"))
        .unwrap();
    lock.lock().unwrap();
    lock
}

fn native_rig() -> Rig {
    let rig = Rig::new();
    rig.setup_launchers();
    let mut policy = policy(&rig.root, &[], "alpine");
    policy["verifyNetwork"] = json!("never");
    rig.write_policy(&policy);
    rig
}

#[test]
fn a_verify_or_a_save_past_its_cap_is_refused_at_once_and_validate_answers() {
    let rig = native_rig();
    let (project, save) = a_recorded_run(&rig);
    let verify = json!({"run": save["run"], "repo": project});
    let validate = json!({"argv": ["true"], "project": project, "backend": "macos-native"});
    for (tool, arguments) in [
        ("sandbox_verify", &verify),
        ("sandbox_certificate_save", &save),
    ] {
        let mut client = McpClient::start(&rig.data);
        let held = hold_journal(&rig);
        for _ in 0..2 {
            client.send_call(tool, arguments);
        }
        std::thread::sleep(Duration::from_millis(400));
        let extra = client.send_call(tool, arguments);
        let reply = client
            .reply_within(extra, Duration::from_millis(900))
            .unwrap_or_else(|| panic!("{tool} past the cap was not answered at once"));
        let answer = &reply["result"]["structuredContent"];
        assert!(
            answer["refusal"]["reason"]
                .as_str()
                .unwrap()
                .contains("pending"),
            "{reply}"
        );
        let id = client.send_call("sandbox_validate", &validate);
        let reply = client
            .reply_within(id, Duration::from_millis(900))
            .expect("sandbox_validate was answered while calls were pending");
        assert_eq!(reply["result"]["structuredContent"]["ok"], true, "{reply}");
        drop(held);
        assert!(client.close_and_wait(Duration::from_secs(8)).is_some());
    }
}

#[test]
fn a_cancelled_save_writes_nothing() {
    let rig = native_rig();
    let (project, save) = a_recorded_run(&rig);
    // As the plugin starts it once a person said yes, and ends it when the call is interrupted.
    let start = || {
        let mut command = rig.cmd();
        command.args(["tool", "sandbox_certificate_save", "--certificate-approved"]);
        command
            .arg(&project)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        std::io::Write::write_all(&mut stdin, save.to_string().as_bytes()).unwrap();
        child
    };
    let held = hold_journal(&rig);
    let mut child = start();
    std::thread::sleep(Duration::from_millis(500));
    // SAFETY: no memory is involved, and the child was not reaped yet.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    std::thread::sleep(Duration::from_millis(300));
    drop(held);
    child.wait().unwrap();
    assert!(!project.join(".explosive-sandbox").exists());
    let records = std::fs::read_dir(rig.data.join("certificates"));
    assert_eq!(records.map_or(0, |all| all.count()), 0);
    // Not cancelled, the same call writes one.
    let out = start().wait_with_output().unwrap();
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(answer["certificate"]["file"].is_string(), "{answer}");
}
