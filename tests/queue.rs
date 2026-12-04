// SPDX-License-Identifier: Apache-2.0
//! Two-process acceptance tests of the queue, through the hidden `queue-hold` subcommand.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// Starts `queue-hold` and waits for its `acquired queued_ms=<n>` line.
/// Returns the child and the reported wait; panics if the process ends without acquiring.
fn hold(dir: &Path, budget: u64, max: u32, ceiling: u64, hold_ms: u64) -> (Child, u64) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_explosive-sandbox"))
        .args(["queue-hold", "--dir"])
        .arg(dir)
        .args(["--budget-mib", &budget.to_string()])
        .args(["--max-concurrent", &max.to_string()])
        .args(["--ceiling-mib", &ceiling.to_string()])
        .args(["--hold-ms", &hold_ms.to_string()])
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn queue-hold");
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().expect("piped stdout"))
        .read_line(&mut line)
        .expect("read line");
    let queued = line
        .trim()
        .strip_prefix("acquired queued_ms=")
        .unwrap_or_else(|| panic!("unexpected output {line:?}"))
        .parse()
        .expect("queued_ms is a number");
    (child, queued)
}

#[test]
fn second_process_waits_for_the_only_slot() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, a_queued) = hold(&dir.path().join("q"), 1000, 1, 100, 1500);
    assert!(a_queued < 1000, "A had a free slot, queued {a_queued}");
    let (mut b, b_queued) = hold(&dir.path().join("q"), 1000, 1, 100, 0);
    assert!(b_queued >= 1000, "B should have waited, queued {b_queued}");
    a.wait().unwrap();
    b.wait().unwrap();
}

#[test]
fn a_killed_holder_releases_its_slot() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, _) = hold(&dir.path().join("q"), 1000, 1, 100, 60_000);
    a.kill().expect("SIGKILL the holder");
    a.wait().unwrap();
    let (mut b, b_queued) = hold(&dir.path().join("q"), 1000, 1, 100, 0);
    assert!(
        b_queued < 1000,
        "B should not have waited, queued {b_queued}"
    );
    b.wait().unwrap();
}

#[test]
fn a_ceiling_over_the_remaining_budget_waits() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, _) = hold(&dir.path().join("q"), 1000, 2, 700, 1500);
    // Fits beside A (700 + 200 <= 1000): acquires at once.
    let (mut c, c_queued) = hold(&dir.path().join("q"), 1000, 2, 200, 0);
    assert!(c_queued < 1000, "C fits beside A, queued {c_queued}");
    c.wait().unwrap();
    // 700 + 600 > 1000: waits for A.
    let (mut b, b_queued) = hold(&dir.path().join("q"), 1000, 2, 600, 0);
    assert!(b_queued >= 1000, "B should have waited, queued {b_queued}");
    a.wait().unwrap();
    b.wait().unwrap();
}
