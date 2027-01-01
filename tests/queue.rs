// SPDX-License-Identifier: Apache-2.0
//! Two-process acceptance tests of the queue, through the hidden `queue-hold` subcommand.

mod common;

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Starts `queue-hold` without waiting for it to acquire.
fn spawn(dir: &Path, budget: u64, max: u32, ceiling: u64, hold_ms: u64) -> Child {
    common::bin()
        .args(["queue-hold", "--dir"])
        .arg(dir)
        .args(["--budget-mib", &budget.to_string()])
        .args(["--max-concurrent", &max.to_string()])
        .args(["--ceiling-mib", &ceiling.to_string()])
        .args(["--hold-ms", &hold_ms.to_string()])
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn queue-hold")
}

/// Waits for the `acquired queued_ms=<n>` line of `child` and returns the wait; panics if the process
/// ends without acquiring.
fn acquired(child: &mut Child) -> u64 {
    let mut line = String::new();
    BufReader::new(child.stdout.as_mut().expect("piped stdout"))
        .read_line(&mut line)
        .expect("read line");
    line.trim()
        .strip_prefix("acquired queued_ms=")
        .unwrap_or_else(|| panic!("unexpected output {line:?}"))
        .parse()
        .expect("queued_ms is a number")
}

/// [`spawn`] followed by [`acquired`].
fn hold(dir: &Path, budget: u64, max: u32, ceiling: u64, hold_ms: u64) -> (Child, u64) {
    let mut child = spawn(dir, budget, max, ceiling, hold_ms);
    let queued = acquired(&mut child);
    (child, queued)
}

/// Once `b` waits in the queue at `dir`, lets a second pass and ends `a`, and gives how long `b` waited. What ends the wait is `a`'s end, not
/// a hold that a slow machine could see out before `b` has even started.
fn waited_for(a: Child, b: Child, dir: &Path) -> u64 {
    let (mut a, mut b) = (Reaped(a), Reaped(b));
    waiter_entry(dir);
    std::thread::sleep(Duration::from_millis(1100));
    a.0.kill().unwrap();
    let queued = acquired(&mut b.0);
    b.0.wait().unwrap();
    queued
}

/// Kills the child when dropped, so a failed test leaves no holder behind.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn waiting_files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("waiting"))
        .map(|d| d.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default()
}

/// The entry of the only waiter, polled until its file is there.
fn waiter_entry(dir: &Path) -> (PathBuf, Value) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let found = waiting_files(dir)
            .into_iter()
            .find(|p| p.extension().is_some_and(|e| e == "json"));
        if let Some(path) = found {
            let text = std::fs::read_to_string(&path).unwrap();
            return (path, serde_json::from_str(&text).unwrap());
        }
        assert!(Instant::now() < deadline, "no waiting file appeared");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_holder_and_a_waiter_are_seen_on_disk() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("q");
    let a = Reaped(hold(&dir, 1000, 1, 100, 60_000).0);
    let mut b = Reaped(spawn(&dir, 1000, 1, 200, 0));
    let slot: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("slot-0")).unwrap()).unwrap();
    assert_eq!(slot["data"]["pid"], a.0.id());
    assert_eq!(slot["data"]["ceilingMiB"], 100);
    assert!(slot["data"]["heldSince"].is_string());
    let (_, waiter) = waiter_entry(&dir);
    assert_eq!(waiter["data"]["pid"], b.0.id());
    assert_eq!(waiter["data"]["ceilingMiB"], 200);
    assert!(waiter["data"].get("heldSince").is_none());

    drop(a);
    acquired(&mut b.0);
    assert!(
        waiting_files(&dir).is_empty(),
        "admitted, yet still waiting"
    );
}

#[test]
fn a_killed_waiters_file_is_swept_by_the_next_admission() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("q");
    let a = Reaped(hold(&dir, 1000, 1, 100, 60_000).0);
    let b = Reaped(spawn(&dir, 1000, 1, 100, 0));
    let (file, _) = waiter_entry(&dir);
    drop(b);
    assert!(file.exists(), "a killed process removes nothing");
    drop(a);
    let mut c = Reaped(spawn(&dir, 1000, 1, 100, 0));
    acquired(&mut c.0);
    assert!(waiting_files(&dir).is_empty());
}

#[test]
fn second_process_waits_for_the_only_slot() {
    let dir = tempfile::tempdir().unwrap();
    let q = dir.path().join("q");
    let (a, a_queued) = hold(&q, 1000, 1, 100, 60_000);
    assert!(a_queued < 1000, "A had a free slot, queued {a_queued}");
    let b = spawn(&q, 1000, 1, 100, 0);
    let b_queued = waited_for(a, b, &q);
    assert!(b_queued >= 1000, "B should have waited, queued {b_queued}");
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
    // Each virtual machine takes 128 MiB of the budget beside its ceiling.
    let q = dir.path().join("q");
    let (a, _) = hold(&q, 1256, 2, 700, 60_000);
    // Fits beside A (828 + 328 <= 1256): acquires at once.
    let (mut c, c_queued) = hold(&q, 1256, 2, 200, 0);
    assert!(c_queued < 1000, "C fits beside A, queued {c_queued}");
    c.wait().unwrap();
    // 828 + 429 > 1256: waits for A.
    let b = spawn(&q, 1256, 2, 301, 0);
    let b_queued = waited_for(a, b, &q);
    assert!(b_queued >= 1000, "B should have waited, queued {b_queued}");
}
