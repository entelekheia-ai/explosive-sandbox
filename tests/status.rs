// SPDX-License-Identifier: Apache-2.0
//! The `status` command and the `sandbox_status` tool over the built binary. No sandbox is started: the
//! queue is filled with `queue-hold`, and the journal by runs refused for their project.

mod common;

use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Output, Stdio};
use std::time::{Duration, Instant};

use common::{McpClient, Rig, bin, policy};
use serde_json::{Value, json};

/// Killed when dropped, so a failed test leaves no holder behind.
struct Hold(Child);

impl Drop for Hold {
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
    rig
}

/// A process that asks for the rig's only slot and keeps it for a minute.
fn ask_for_slot(rig: &Rig, ceiling_mib: u64) -> Hold {
    let child = bin()
        .args(["queue-hold", "--dir"])
        .arg(rig.data.join("queue"))
        .args(["--budget-mib", "4096", "--max-concurrent", "1"])
        .args(["--ceiling-mib", &ceiling_mib.to_string()])
        .args(["--hold-ms", "60000"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    Hold(child)
}

/// [`ask_for_slot`], once it has the slot.
fn hold_slot(rig: &Rig) -> Hold {
    let mut hold = ask_for_slot(rig, 512);
    let mut line = String::new();
    BufReader::new(hold.0.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.starts_with("acquired"), "{line:?}");
    hold
}

fn status(rig: &Rig, args: &[&str]) -> Output {
    rig.cmd().arg("status").args(args).output().unwrap()
}

/// Asserts `document` matches what `schema status` prints.
fn assert_valid(document: &Value) {
    let out = bin().args(["schema", "status"]).output().unwrap();
    let schema: Value = serde_json::from_slice(&out.stdout).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let errors: Vec<_> = validator
        .iter_errors(document)
        .map(|e| e.to_string())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn document(rig: &Rig, args: &[&str]) -> Value {
    let out = status(rig, args);
    assert_eq!(out.status.code(), Some(0));
    let document = serde_json::from_slice(&out.stdout).expect("stdout is one document");
    assert_valid(&document);
    document
}

fn refused_run(rig: &Rig, name: &str) {
    let verdict = rig.run_cli(&json!({"argv": [name], "project": "/not/allowed"}));
    assert_eq!(verdict["verdict"], "refused");
    assert_eq!(verdict["enforced"], Value::Null);
}

#[test]
fn a_held_slot_a_waiter_and_the_last_runs_are_printed() {
    let rig = rig();
    refused_run(&rig, "older");
    refused_run(&rig, "newer");
    let _holder = hold_slot(&rig);
    let _waiter = ask_for_slot(&rig, 256);
    let end = Instant::now() + Duration::from_secs(10);
    let first = loop {
        let seen = document(&rig, &[]);
        if seen["waiters"] != json!([]) {
            break seen;
        }
        assert!(Instant::now() < end, "no waiter appeared");
        std::thread::sleep(Duration::from_millis(20));
    };
    let budget = json!({"memoryBudgetMiB": 4096, "maxConcurrent": 1, "heldMiB": 512});
    assert_eq!(first["budget"], budget);
    assert_eq!(first["holders"].as_array().unwrap().len(), 1);
    let id = first["holders"][0]["envelope"]["id"].as_str().unwrap();
    assert!(
        id.contains("by=ref:url:entelekheia.ai/p/explosive-sandbox@"),
        "{id}"
    );
    assert_eq!(first["waiters"].as_array().unwrap().len(), 1);
    assert_eq!(first["waiters"][0]["envelope"]["data"]["ceilingMiB"], 256);
    let commands = |d: &Value| -> Vec<Value> {
        let recent = d["recent"].as_array().unwrap();
        recent
            .iter()
            .map(|e| e["envelope"]["data"]["argv"][0].clone())
            .collect()
    };
    assert_eq!(commands(&first), ["newer", "older"]);

    std::thread::sleep(Duration::from_millis(5));
    let second = document(&rig, &["--recent", "1"]);
    let elapsed = |d: &Value| d["holders"][0]["elapsedMs"].as_u64().unwrap();
    assert!(elapsed(&second) > elapsed(&first));
    assert_eq!(commands(&second), ["newer"]);
}

#[test]
fn a_state_that_cannot_be_read_is_a_refusal_and_exit_code_2() {
    let rig = rig();
    let refusal = |args: &[&str]| {
        let out = status(&rig, args);
        assert_eq!(out.status.code(), Some(2));
        let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(answer["ok"], false);
        answer["refusal"].clone()
    };
    let too_many = refusal(&["--recent", "101"]);
    assert!(too_many["reason"].as_str().unwrap().contains("at most 100"));
    std::fs::set_permissions(&rig.data, std::fs::Permissions::from_mode(0o770)).unwrap();
    let open = refusal(&[]);
    assert_eq!(open["key"], "setup");
    assert!(open["reason"].as_str().unwrap().contains("mode 0770"));
}

#[test]
fn the_tool_answers_with_the_same_document() {
    let rig = rig();
    refused_run(&rig, "a");
    let _holder = hold_slot(&rig);
    let mut client = McpClient::start(&rig.data);
    // The moment, and what is counted from it, differ between two reads.
    let timeless = |mut d: Value| {
        d["takenAt"] = Value::Null;
        d["holders"][0]["elapsedMs"] = Value::Null;
        d["recent"][0]["elapsedMs"] = Value::Null;
        d
    };
    let answer = client.call("sandbox_status", &json!({}));
    assert_valid(&answer);
    assert_eq!(timeless(answer), timeless(document(&rig, &[])));
    let none = client.call("sandbox_status", &json!({"recent": 0}));
    assert_eq!(none["recent"], json!([]));
    let refused = client.call("sandbox_status", &json!({"recent": 101}));
    assert_eq!(refused["ok"], false, "{refused}");
    client.finish();
}

/// Class: a process that stops while it holds the queue's lock. Every caller is answered, the calls do not
/// take a thread each, and the server recovers when the lock is free.
#[test]
fn the_tool_answers_while_the_queues_lock_is_held() {
    let rig = rig();
    drop(hold_slot(&rig));
    let lock = std::fs::File::open(rig.data.join("queue/queue.lock")).unwrap();
    lock.lock().unwrap();
    let mut client = McpClient::start(&rig.data);
    let idle = client.threads();
    let calls: Vec<u64> = (0..8)
        .map(|_| client.send_call("sandbox_status", &json!({})))
        .collect();
    std::thread::sleep(Duration::from_secs(1));
    let stuck = client.threads();
    assert!(stuck < idle + 4, "{idle} threads grew to {stuck}");
    let end = Instant::now() + Duration::from_secs(10);
    for _ in &calls {
        assert!(Instant::now() < end);
        let answer = client.next_result();
        assert_eq!(answer["ok"], false, "{answer}");
    }
    drop(lock);
    let answer = client.call("sandbox_status", &json!({}));
    assert_valid(&answer);
    client.finish();
}
