// SPDX-License-Identifier: Apache-2.0
//! The acceptance tests that run a real backend: the CLI and the MCP server return the same verdict
//! for one spec, and a masked file never reaches a run. They need signed launchers (built and signed
//! here through `setup --launchers`) and Apple `container` with the `alpine` image; the container ones
//! are skipped without them. Native runs share a per-user lock, so they serialise across tests.
#![cfg(feature = "integration")]

mod common;

use common::{Rig, container_ready, policy, without_timings};
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
    // A tool's answer has the run's name, what is easily missed in words, and no content of a file.
    let (mut cli, mut mcp) = (without_timings(cli), without_timings(mcp));
    let said = mcp.as_object_mut().unwrap();
    assert!(said.remove("run").unwrap().is_string());
    let notes = said.remove("notes").map(|notes| notes.to_string());
    assert_eq!(
        notes.is_some_and(|notes| notes.contains("soft")),
        backend == "apple-container"
    );
    let file = cli["changedFiles"][0].as_object_mut().unwrap();
    assert_eq!(file.remove("content").unwrap(), "made\n");
    assert_eq!(cli, mcp);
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

/// The processor time a live process has used, in milliseconds; `None` when it is gone.
fn cpu_ms(pid: u32) -> Option<u64> {
    let out = Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let (minutes, seconds) = text.trim().rsplit_once(':')?;
    let seconds: f64 = seconds.parse().unwrap();
    Some(minutes.parse::<u64>().unwrap() * 60_000 + (seconds * 1000.0) as u64)
}

/// While the command sleeps, nothing is written and the project is not walked. The run's processor time
/// is read twice a second, and the quietest eight seconds are what counts: they leave out starting and
/// ending the run, whose cost grows with what else the machine does, and a watch that walks all the time
/// has none.
#[test]
fn a_sleeping_run_over_many_files_costs_next_to_no_processor_time() {
    if skip_container() {
        return;
    }
    let rig = Rig::new();
    let project = rig.project("p", &[]);
    for i in 0..20_000 {
        let dir = project.join(format!("d{}", i / 100));
        if i % 100 == 0 {
            std::fs::create_dir(&dir).unwrap();
        }
        std::fs::write(dir.join(format!("f{i}")), "small\n").unwrap();
    }
    rig.write_policy(&policy(&rig.root, &[], "alpine"));
    let spec = spec(&project, "apple-container", "sleep 15");
    let mut child = rig
        .cmd()
        .args(["run", "--spec", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(spec.to_string().as_bytes()).unwrap();
    drop(stdin);

    let mut used: Vec<(Instant, u64)> = Vec::new();
    while child.try_wait().unwrap().is_none() {
        if let Some(ms) = cpu_ms(child.id()) {
            used.push((Instant::now(), ms));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let out = child.wait_with_output().unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).expect("stdout is one verdict");
    assert_eq!(v["verdict"], "ok", "{v}");
    assert_eq!(v["enforced"]["disk"], "soft", "{v}");

    let quietest = used
        .iter()
        .enumerate()
        .filter_map(|(i, (from, before))| {
            let (to, after) = used[i..]
                .iter()
                .find(|(at, _)| at.duration_since(*from) >= Duration::from_secs(8))?;
            Some((after - before) as f64 / to.duration_since(*from).as_millis() as f64 * 100.0)
        })
        .fold(f64::INFINITY, f64::min);
    eprintln!("asleep over 20,000 files: {quietest:.1}% of a core");
    assert!(quietest <= 5.0, "{quietest:.1}% of a core");
}
