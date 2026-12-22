// SPDX-License-Identifier: Apache-2.0
//! The journal as the two entrances write it, through the built binary. The specs here are refused
//! before a backend is chosen; the runs that reach one need signed launchers and are under the
//! `integration` feature.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Output, Stdio};

use common::{McpClient, Rig, bin};
use serde_json::{Value, json};

/// A spec refused on its own, naming `mark` in the refusal's reason and holding it in the command.
fn refused_spec(mark: &str) -> Value {
    json!({
        "argv": ["echo", format!("{mark}-argv")],
        "files": {"a.txt": format!("{mark}-file")},
        "env": {"K": format!("{mark}-env")},
        "cwd": format!("/{mark}-cwd"),
    })
}

/// `run --spec -` with `extra` arguments on `data`, fed `text`.
fn run_text(data: &Path, extra: &[&str], text: &str) -> Output {
    let mut child = bin()
        .args(["run", "--spec", "-"])
        .args(extra)
        .env("EXPLOSIVE_SANDBOX_DATA", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn printed(out: &Output) -> Value {
    assert_eq!(out.status.code(), Some(0));
    serde_json::from_slice(&out.stdout).expect("stdout is one verdict")
}

fn journal_text(data: &Path) -> String {
    std::fs::read_to_string(data.join("journal/runs.jsonl")).unwrap_or_default()
}

/// The journal's lines, each checked against the schema `schema journal-entry` prints.
fn lines(data: &Path) -> Vec<Value> {
    let out = bin().args(["schema", "journal-entry"]).output().unwrap();
    let schema: Value = serde_json::from_slice(&out.stdout).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    journal_text(data)
        .lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).expect("a line is whole JSON");
            assert!(validator.is_valid(&v), "{v}");
            v
        })
        .collect()
}

#[test]
fn a_cli_run_refused_for_its_spec_adds_one_line() {
    let rig = Rig::new();
    let spec = refused_spec("MARK");
    let verdict = printed(&run_text(&rig.data, &[], &spec.to_string()));
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    let data = &lines[0]["data"];
    assert_eq!(data["entry"], "cli");
    assert_eq!(data["argv"], spec["argv"]);
    assert_eq!(data["verdict"], verdict);
    assert_eq!(data["verdict"]["enforced"], Value::Null);
    assert!(data.get("omitted").is_none());
}

#[test]
fn a_spec_that_cannot_be_read_adds_one_line_without_a_command() {
    let rig = Rig::new();
    let verdict = printed(&run_text(&rig.data, &[], "{ nothing"));
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    let data = &lines[0]["data"];
    assert_eq!(data["unnamed"], "unreadable-spec");
    assert!(data.get("argv").is_none());
    assert_eq!(data["verdict"], verdict);
    assert_eq!(data["verdict"]["enforced"], Value::Null);
}

#[test]
fn an_mcp_run_adds_one_line() {
    let rig = Rig::new();
    let verdict = rig.run_mcp(&refused_spec("MARK"));
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["data"]["entry"], "mcp");
    assert_eq!(lines[0]["data"]["verdict"], verdict);
    assert_eq!(lines[0]["data"]["verdict"]["enforced"], Value::Null);
}

#[test]
fn a_run_refused_by_the_pending_cap_adds_a_line_too() {
    let rig = Rig::new();
    let journal = rig.data.join("journal");
    std::fs::create_dir_all(&journal).unwrap();
    std::fs::set_permissions(&journal, std::fs::Permissions::from_mode(0o700)).unwrap();
    // While this is held no run can be recorded, so the first four keep their places.
    let lock = std::fs::File::create(journal.join("journal.lock")).unwrap();
    lock.lock().unwrap();
    let mut client = McpClient::start(&rig.data);
    let ids: Vec<u64> = (0..5)
        .map(|_| client.send_call("sandbox_run", &refused_spec("MARK")))
        .collect();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert_eq!(journal_text(&rig.data), "");
    drop(lock);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while journal_text(&rig.data).lines().count() < ids.len() {
        assert!(std::time::Instant::now() < deadline, "five lines");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    client.finish();
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 5);
    let capped = lines
        .iter()
        .filter(|l| {
            let refusal = &l["data"]["verdict"]["refusal"]["reason"];
            refusal.as_str().unwrap().contains("pending")
        })
        .count();
    assert_eq!(capped, 1);
    for l in &lines {
        assert_eq!(l["data"]["entry"], "mcp");
        assert_eq!(l["data"]["argv"][0], "echo");
        assert_eq!(l["data"]["verdict"]["enforced"], Value::Null);
    }
}

#[test]
fn processes_appending_at_once_leave_whole_lines() {
    let rig = Rig::new();
    let mut spec = refused_spec("MARK");
    spec["argv"] = json!(["echo", "x".repeat(200_000)]);
    let text = spec.to_string();
    std::thread::scope(|s| {
        for _ in 0..24 {
            s.spawn(|| printed(&run_text(&rig.data, &[], &text)));
        }
    });
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 24);
    for l in &lines {
        assert_eq!(l["data"]["argv"], spec["argv"]);
        assert_eq!(l["data"]["verdict"]["enforced"], Value::Null);
    }
}

#[test]
fn a_secure_cli_run_prints_everything_and_records_no_text() {
    let rig = Rig::new();
    let verdict = printed(&run_text(
        &rig.data,
        &["--secure"],
        &refused_spec("MARK").to_string(),
    ));
    let reason = verdict["refusal"]["reason"].as_str().unwrap();
    assert!(reason.contains("MARK"), "the caller's verdict is complete");
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    assert!(!journal_text(&rig.data).contains("MARK"));
    assert_eq!(lines[0]["data"]["omitted"]["stdoutBytes"], 0);
    assert_eq!(lines[0]["data"]["verdict"]["verdict"], "refused");
    assert_eq!(lines[0]["data"]["verdict"]["enforced"], Value::Null);
}

/// `sandbox_run` of `spec` through `mcp --secure`: the structured content of the answer.
fn secure_mcp(data: &Path, spec: &Value) -> Value {
    let mut child = bin()
        .args(["mcp", "--secure"])
        .env("EXPLOSIVE_SANDBOX_DATA", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for message in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}
        }}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "sandbox_run", "arguments": spec}}),
    ] {
        writeln!(stdin, "{message}").unwrap();
    }
    // The input stays open until the answer is read: closing it first can end the server early.
    let answer = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .find(|v| v["id"] == 2)
        .expect("an answer to the call");
    drop(stdin);
    assert!(child.wait().unwrap().success());
    answer["result"]["structuredContent"].clone()
}

#[test]
fn a_secure_server_records_no_text() {
    let rig = Rig::new();
    let verdict = secure_mcp(&rig.data, &refused_spec("MARK"));
    let reason = verdict["refusal"]["reason"].as_str().unwrap();
    assert!(reason.contains("MARK"), "{verdict}");
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    assert!(!journal_text(&rig.data).contains("MARK"));
    assert_eq!(lines[0]["data"]["verdict"]["enforced"], Value::Null);
}

#[test]
fn an_unwritable_journal_leaves_the_verdict_and_the_exit_code() {
    let rig = Rig::new();
    std::fs::create_dir_all(&rig.data).unwrap();
    std::fs::write(rig.data.join("journal"), "a file, not a directory").unwrap();
    let spec = refused_spec("MARK");
    let out = run_text(&rig.data, &[], &spec.to_string());
    let clean = Rig::new();
    assert_eq!(
        printed(&out),
        printed(&run_text(&clean.data, &[], &spec.to_string()))
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("not recorded"), "{stderr}");
    assert_eq!(rig.run_mcp(&spec)["verdict"], "refused");
}

/// The runs that reach a backend, so their verdict has an `enforced`.
#[cfg(feature = "integration")]
mod with_a_backend {
    use super::*;
    use common::{policy, without_timings};

    fn rig() -> (Rig, Value) {
        let rig = Rig::new();
        let project = rig.project("p", &[("input.txt", "x")]);
        rig.setup_launchers();
        rig.write_policy(&policy(&rig.root, &[], "alpine"));
        let spec = json!({
            "argv": ["/bin/sh", "-c",
                "echo MARK-out; echo MARK-err >&2; echo MARK-content > MARK-path.txt"],
            "project": project,
            "backend": "macos-native",
        });
        (rig, spec)
    }

    #[test]
    fn a_run_is_recorded_as_the_caller_received_it_at_both_entrances() {
        let (rig, spec) = rig();
        let cli = rig.run_cli(&spec);
        let mcp = rig.run_mcp(&spec);
        let lines = lines(&rig.data);
        assert_eq!(lines.len(), 2);
        for (line, verdict) in lines.iter().zip([cli, mcp]) {
            assert_eq!(
                verdict["enforced"]["filesystem"], "best-effort",
                "{verdict}"
            );
            assert_eq!(line["data"]["verdict"]["enforced"], verdict["enforced"]);
            assert_eq!(line["data"]["verdict"], verdict);
            assert_eq!(line["data"]["backend"], "macos-native");
        }
    }

    #[test]
    fn a_secure_run_leaves_no_text_of_the_command_or_the_output() {
        let (rig, spec) = rig();
        let cli = printed(&run_text(&rig.data, &["--secure"], &spec.to_string()));
        let mcp = secure_mcp(&rig.data, &spec);
        for verdict in [&cli, &mcp] {
            assert_eq!(
                verdict["changedFiles"][0]["path"], "MARK-path.txt",
                "{verdict}"
            );
        }
        let lines = lines(&rig.data);
        assert_eq!(lines.len(), 2);
        assert!(!journal_text(&rig.data).contains("MARK"));
        for (line, verdict) in lines.iter().zip([cli, mcp]) {
            assert_eq!(
                line["data"]["omitted"],
                json!({"stdoutBytes": 9, "stderrBytes": 9, "changedFiles": 1,
                    "changedFilesBytes": 13})
            );
            assert_eq!(line["data"]["verdict"]["enforced"], verdict["enforced"]);
            assert_eq!(line["data"]["verdict"]["changedFiles"], json!([]));
        }
    }

    #[test]
    fn an_unwritable_journal_leaves_a_run_unchanged() {
        let (rig, spec) = rig();
        let written = rig.run_cli(&spec);
        std::fs::remove_dir_all(rig.data.join("journal")).unwrap();
        std::fs::write(rig.data.join("journal"), "").unwrap();
        let unwritten = rig.run_cli(&spec);
        assert_eq!(unwritten["enforced"], written["enforced"]);
        assert_eq!(without_timings(unwritten), without_timings(written));
    }
}
