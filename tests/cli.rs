// SPDX-License-Identifier: Apache-2.0
//! The `schema` and `validate` subcommands, through the built binary.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_explosive-sandbox"))
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).expect("stdout is one JSON object")
}

fn write_policy(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("policy.json");
    let policy = serde_json::json!({
        "memoryMiB": {"default": 512, "max": 2048},
        "timeoutMs": {"default": 30000, "max": 300000},
        "outputBytes": {"default": 1048576, "max": 8388608},
        "pids": {"default": 256, "max": 1024},
        "cpus": {"default": 2, "max": 4},
        "backends": {"default": "apple-container", "allowed": ["apple-container"]},
        "networks": ["offline"],
        "images": {"default": "alpine", "allowed": ["alpine"]},
        "nativePaths": [],
        "queue": {"memoryBudgetMiB": 4096, "maxConcurrent": 1}
    });
    std::fs::write(&path, policy.to_string()).unwrap();
    path
}

fn validate(spec: &str, policy: &Path) -> Output {
    let mut child = bin()
        .args(["validate", "--spec", "-", "--policy"])
        .arg(policy)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(spec.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn schema_prints_each_document() {
    for (name, needle) in [
        ("run-spec", "argv"),
        ("verdict", "exitCode"),
        ("policy", "nativePaths"),
    ] {
        let out = bin().args(["schema", name]).output().unwrap();
        assert!(out.status.success(), "{name}");
        let schema = json(&out);
        assert!(
            schema["properties"][needle].is_object(),
            "{name} lacks {needle}"
        );
    }
}

#[test]
fn validate_accepts_a_spec_and_prints_the_resolved_run() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let out = validate(r#"{"argv":["true"],"files":{"a":"b"}}"#, &policy);
    assert_eq!(out.status.code(), Some(0));
    let v = json(&out);
    assert_eq!(v["ok"], true);
    assert_eq!(v["resolved"]["limits"]["memoryMiB"], 512);
    assert_eq!(v["resolved"]["image"], "alpine");
}

#[test]
fn validate_refuses_a_loosening_with_its_key() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let out = validate(
        r#"{"argv":["true"],"files":{"a":"b"},"limits":{"memoryMiB":99999}}"#,
        &policy,
    );
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    assert_eq!(v["ok"], false);
    assert_eq!(v["refusal"]["key"], "memoryMiB.max");
}

#[test]
fn validate_names_the_instance_path_of_a_schema_error() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let out = validate(
        r#"{"argv":["true"],"files":{"a":"b"},"limits":{"memoryMiB":"lots"}}"#,
        &policy,
    );
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    assert_eq!(v["refusal"]["key"], serde_json::Value::Null);
    assert!(
        v["refusal"]["reason"]
            .as_str()
            .unwrap()
            .contains("/limits/memoryMiB")
    );
}

#[test]
fn validate_without_a_policy_file_refuses_with_setup() {
    let d = tempfile::tempdir().unwrap();
    let out = validate(
        r#"{"argv":["true"],"files":{"a":"b"}}"#,
        &d.path().join("none.json"),
    );
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(json(&out)["refusal"]["key"], "setup");
}

#[test]
fn validate_reads_the_policy_from_the_data_dir() {
    let d = tempfile::tempdir().unwrap();
    write_policy(d.path());
    let mut spec = tempfile::NamedTempFile::new().unwrap();
    spec.write_all(br#"{"argv":["true"],"files":{"a":"b"}}"#)
        .unwrap();
    let out = bin()
        .env("EXPLOSIVE_SANDBOX_DATA", d.path())
        .args(["validate", "--spec"])
        .arg(spec.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
}
