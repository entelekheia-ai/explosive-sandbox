// SPDX-License-Identifier: Apache-2.0
//! The acceptance tests that run a real backend: the CLI and the MCP server return the same verdict
//! for one spec, and a masked file never reaches a run. They need signed launchers (built and signed
//! here through `setup --launchers`) and Apple `container` with the `alpine` image; the container ones
//! are skipped without them. Native runs share a per-user lock, so they serialise across tests.
#![cfg(feature = "integration")]

mod common;

use common::{Rig, container_ready, policy, without_timings};
use serde_json::{Value, json};

fn spec(project: &std::path::Path, backend: &str, script: &str) -> Value {
    json!({
        "argv": ["/bin/sh", "-c", script],
        "project": project,
        "backend": backend,
        "limits": {"memoryMiB": 256, "timeoutMs": 60000}
    })
}

fn skip_container() -> bool {
    let skip = !container_ready("alpine");
    if skip {
        eprintln!("skipped: Apple container with the alpine image is not available");
    }
    skip
}

fn identical_through_cli_and_mcp(backend: &str) {
    let rig = Rig::new();
    let project = rig.project("p", &[("input.txt", "do not touch")]);
    rig.setup_launchers();
    rig.write_policy(&policy(&rig.root, &[], "alpine"));
    let spec = spec(
        &project,
        backend,
        "echo out; echo err 1>&2; echo made > made.txt",
    );
    let cli = rig.run_cli(&spec);
    let mcp = rig.run_mcp(&spec);
    assert_eq!(cli["verdict"], "ok", "{cli}");
    assert_eq!(cli["backend"], backend);
    assert_eq!(cli["stdout"], "out\n");
    assert_eq!(cli["changedFiles"][0]["path"], "made.txt", "{cli}");
    assert!(cli["enforced"].is_object());
    assert_eq!(without_timings(cli), without_timings(mcp));
    assert_eq!(
        std::fs::read_to_string(project.join("input.txt")).unwrap(),
        "do not touch"
    );
    assert!(
        !project.join("made.txt").exists(),
        "the original was written"
    );
}

#[test]
fn cli_and_mcp_return_the_same_verdict_on_the_container_backend() {
    if skip_container() {
        return;
    }
    identical_through_cli_and_mcp("apple-container");
}

#[test]
fn cli_and_mcp_return_the_same_verdict_on_the_native_backend() {
    identical_through_cli_and_mcp("macos-native");
}

fn masked_file_is_absent(backend: &str) {
    let rig = Rig::new();
    let project = rig.project("p", &[(".env", "SECRET=1"), ("ok.txt", "fine")]);
    rig.setup_launchers();
    rig.write_policy(&policy(&rig.root, &[".env"], "alpine"));
    let v = rig.run_cli(&spec(
        &project,
        backend,
        "if [ -e ok.txt ] && [ ! -e .env ]; then echo CLEAN; else echo LEAK; fi",
    ));
    assert_eq!(v["verdict"], "ok", "{v}");
    assert_eq!(v["stdout"], "CLEAN\n", "{v}");
    assert_eq!(v["changedFiles"], json!([]), "{v}");
    assert_eq!(
        std::fs::read_to_string(project.join(".env")).unwrap(),
        "SECRET=1",
        "the original keeps its file"
    );
}

#[test]
fn a_masked_env_file_is_absent_from_a_container_run() {
    if skip_container() {
        return;
    }
    masked_file_is_absent("apple-container");
}

#[test]
fn a_masked_env_file_is_absent_from_a_native_run() {
    masked_file_is_absent("macos-native");
}
