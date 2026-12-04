// SPDX-License-Identifier: Apache-2.0
//! The one function that takes a spec to a verdict. The CLI's `run` and the MCP server's `sandbox_run`
//! both call it, so a spec yields the same verdict whichever way it arrives.

use std::ops::Deref;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use crate::backend::Backend;
use crate::backend::container::ContainerBackend;
use crate::backend::native::NativeBackend;
use crate::data;
use crate::policy::{Policy, Refusal, ResolvedRun};
use crate::queue::Queue;
use crate::spec::BackendId;
use crate::stage::Stage;
use crate::verdict::Verdict;

/// Takes spec text to a verdict: reads it, checks it against the policy at `policy_path`, waits for a
/// queue slot, stages the run, probes the backend, runs it, and builds the verdict.
///
/// Never fails: every way a request can end without running is a `refused` verdict whose refusal
/// says why, with `backend` and `enforced` set once the backend was chosen. A policy or data directory
/// that does not exist is refused naming `setup`. `queuedMs` is the queue wait plus, for `macos-native`,
/// the wait for the per-user native lock. Blocks for as long as the run and its queue wait take.
pub fn run_text(text: &str, policy_path: &Path) -> Verdict {
    let (policy, run) = match crate::validate_text(text, policy_path) {
        Ok(ok) => ok,
        Err(refusal) => return Verdict::refused(refusal, None, None),
    };
    let data = match data::data_dir() {
        Ok(d) => data::canonical(&d),
        Err(refusal) => return Verdict::refused(refusal, None, None),
    };
    match run.backend {
        BackendId::MacosNative => {
            let backend = NativeBackend::new(data.clone());
            drive(&backend, &policy, &run, &data, |id| {
                let started = Instant::now();
                let stage = backend.stage(
                    id,
                    run.project.as_deref(),
                    &run.files,
                    run.cwd.as_deref(),
                    run.limits.output_bytes,
                    &policy.masks,
                )?;
                Ok((stage, elapsed_ms(started)))
            })
        }
        BackendId::AppleContainer => {
            let image = run
                .image
                .clone()
                .unwrap_or_else(|| policy.images.default.clone());
            let backend = ContainerBackend::new(image);
            drive(&backend, &policy, &run, &data, |id| {
                let stage = Stage::create_masked(
                    &data::container_root(&data),
                    id,
                    run.project.as_deref(),
                    &run.files,
                    run.cwd.as_deref(),
                    run.limits.output_bytes,
                    &policy.masks,
                )?;
                Ok((Box::new(stage), 0))
            })
        }
    }
}

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A name for one run's directory, unique across processes and calls, and a valid container name.
fn run_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "r{}-{nanos:x}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Probes, queues, stages and runs; every failure is a refused verdict. `make_stage` returns the stage
/// and the milliseconds it spent waiting for a lock, which count as queue time.
fn drive<B, S>(
    backend: &B,
    policy: &Policy,
    run: &ResolvedRun,
    data: &Path,
    make_stage: impl FnOnce(&str) -> Result<(S, u64), Refusal>,
) -> Verdict
where
    B: Backend,
    S: Deref<Target = Stage>,
{
    let enforced = backend.enforced(run);
    let refused = |r: Refusal| Verdict::refused(r, Some(backend.id()), Some(enforced));
    // Before the queue and the stage: a backend that cannot run must not wait, take the native lock,
    // or clone a project.
    if let Err(r) = backend.probe() {
        return refused(r);
    }
    let queue = Queue::new(
        data::queue_dir(data),
        policy.queue.memory_budget_mib,
        policy.queue.max_concurrent,
    );
    let (_slot, queue_ms) = match queue.acquire(run.limits.memory_mib, None) {
        Ok(got) => got,
        Err(e) => return refused(Refusal::unkeyed(e.to_string())),
    };
    let (stage, lock_ms) = match make_stage(&run_id()) {
        Ok(got) => got,
        Err(r) => return refused(r),
    };
    match backend.run(run, &stage) {
        Ok(mut report) => {
            report.outcome.queued_ms = queue_ms.saturating_add(lock_ms);
            Verdict::finished(&report.observations, backend.id(), enforced, report.outcome)
        }
        Err(r) => refused(r),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::backend::RunReport;
    use crate::policy::ResolvedLimits;
    use crate::spec::NetworkProfile;
    use crate::verdict::{
        Enforced, FilesystemEnforcement, NetworkEnforcement, Strength, TreeEnforcement, VerdictKind,
    };

    /// A backend whose probe fails; its `run` must never be reached.
    struct Unprobed;

    impl Backend for Unprobed {
        fn id(&self) -> BackendId {
            BackendId::AppleContainer
        }
        fn probe(&self) -> Result<(), Refusal> {
            Err(Refusal::keyed("setup", "not set up"))
        }
        fn enforced(&self, _: &ResolvedRun) -> Enforced {
            Enforced {
                memory: Strength::Hard,
                network: NetworkEnforcement::Blocked,
                filesystem: FilesystemEnforcement::Clone,
                pids: Strength::Hard,
                tree: TreeEnforcement::Contained,
            }
        }
        fn run(&self, _: &ResolvedRun, _: &Stage) -> Result<RunReport, Refusal> {
            panic!("a backend whose probe failed was run");
        }
    }

    fn resolved() -> ResolvedRun {
        ResolvedRun {
            argv: vec!["true".into()],
            project: None,
            files: BTreeMap::from([("a".into(), "b".into())]),
            cwd: None,
            env: BTreeMap::new(),
            backend: BackendId::AppleContainer,
            network: NetworkProfile::Offline,
            image: Some("alpine".into()),
            limits: ResolvedLimits {
                memory_mib: 64,
                timeout_ms: 1000,
                output_bytes: 1024,
                pids: 8,
                cpus: 1,
            },
        }
    }

    #[test]
    fn a_failed_probe_refuses_before_the_queue_and_the_stage() {
        let t = tempfile::tempdir().unwrap();
        let v = drive(
            &Unprobed,
            &Policy::default(),
            &resolved(),
            t.path(),
            |_| -> Result<(Box<Stage>, u64), Refusal> { panic!("a stage was built") },
        );
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert_eq!(v.refusal.unwrap().key.as_deref(), Some("setup"));
        assert_eq!(v.backend, Some(BackendId::AppleContainer));
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        assert!(!data::queue_dir(t.path()).exists(), "the queue was touched");
    }

    #[test]
    fn a_missing_policy_is_refused_naming_setup_with_no_backend() {
        let t = tempfile::tempdir().unwrap();
        let v = run_text(
            r#"{"argv":["true"],"files":{"a":"b"}}"#,
            &t.path().join("policy.json"),
        );
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert_eq!(v.refusal.unwrap().key.as_deref(), Some("setup"));
        assert_eq!(v.backend, None);
    }
}
