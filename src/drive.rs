// SPDX-License-Identifier: Apache-2.0
//! One run from its queue slot to its verdict, over any backend.

use std::ops::Deref;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::backend::Backend;
use crate::context::RunContext;
use crate::data;
use crate::policy::{Policy, Refusal, ResolvedRun};
use crate::queue::{Queue, QueueError};
use crate::state::QueueEntry;
use crate::verdict::Verdict;

/// Probes, queues, stages and runs; a failure before the run starts is a refused verdict. `make_stage` returns the stage
/// and the milliseconds it spent waiting for a lock, which count as queue time.
#[allow(clippy::too_many_arguments)]
pub fn drive<B, S>(
    backend: &B,
    policy: &Policy,
    run: &ResolvedRun,
    context: &RunContext,
    data: &Path,
    wait: Duration,
    cancelled: &dyn Fn() -> bool,
    make_stage: impl FnOnce(&str) -> Result<(S, u64), Refusal>,
) -> Verdict
where
    B: Backend,
    S: Deref<Target = B::Stage>,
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
    let entry = QueueEntry::waiting(context, backend.id(), run.limits.memory_mib);
    let deadline = Instant::now() + wait;
    let (_slot, queue_ms) = match queue.acquire_unless(&entry, Some(deadline), cancelled) {
        Ok(got) => got,
        Err(QueueError::TimedOut) => {
            return refused(Refusal::unkeyed(format!(
                "queue wait ended after {:.1} s without a free slot",
                wait.as_secs_f64()
            )));
        }
        Err(e) => return refused(Refusal::unkeyed(e.to_string())),
    };
    if cancelled() {
        return refused(Refusal::unkeyed("cancelled before the stage"));
    }
    let (stage, lock_ms) = match make_stage(&context.local_name) {
        Ok(got) => got,
        Err(r) => return refused(r),
    };
    if cancelled() {
        return refused(Refusal::unkeyed("cancelled before the run"));
    }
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
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::backend::RunReport;
    use crate::policy::ResolvedLimits;
    use crate::spec::{BackendId, NetworkProfile};
    use crate::verdict::{
        Enforced, FilesystemEnforcement, NetworkEnforcement, Strength, TreeEnforcement, VerdictKind,
    };

    fn context() -> RunContext {
        RunContext::mint(crate::state::Entry::Cli, None)
    }

    /// A backend whose probe fails; its `run` must never be reached.
    struct Unprobed;

    impl Backend for Unprobed {
        type Stage = ();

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
                disk: Strength::Soft,
                tree: TreeEnforcement::Contained,
            }
        }
        fn run(&self, _: &ResolvedRun, _: &()) -> Result<RunReport, Refusal> {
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
                disk_mib: 64,
                disk: crate::spec::DiskMode::Soft,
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
            &context(),
            t.path(),
            Duration::from_secs(1),
            &|| false,
            |_| -> Result<(Box<()>, u64), Refusal> { panic!("a stage was built") },
        );
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert_eq!(v.refusal.unwrap().key.as_deref(), Some("setup"));
        assert_eq!(v.backend, Some(BackendId::AppleContainer));
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        assert!(!data::queue_dir(t.path()).exists(), "the queue was touched");
    }

    /// A backend that probes fine and must not run: the tests below end in the queue.
    struct Probed;

    impl Backend for Probed {
        type Stage = ();

        fn id(&self) -> BackendId {
            BackendId::AppleContainer
        }
        fn probe(&self) -> Result<(), Refusal> {
            Ok(())
        }
        fn enforced(&self, r: &ResolvedRun) -> Enforced {
            Unprobed.enforced(r)
        }
        fn run(&self, _: &ResolvedRun, _: &()) -> Result<RunReport, Refusal> {
            panic!("a run that never got a slot was run");
        }
    }

    fn no_stage(_: &str) -> Result<(Box<()>, u64), Refusal> {
        panic!("a stage was built for a run that never got a slot");
    }

    /// Holds the only slot of `dir`'s queue, as another process would.
    fn hold_only_slot(dir: &Path) -> crate::queue::Slot {
        let policy = Policy::default();
        let (slot, _) = Queue::new(data::queue_dir(dir), policy.queue.memory_budget_mib, 1)
            .acquire(
                &QueueEntry::waiting(&context(), BackendId::AppleContainer, 1),
                None,
            )
            .unwrap();
        slot
    }

    /// The stage directory is what ties a run's files to its records.
    #[test]
    fn the_stage_is_named_by_the_runs_local_name() {
        let t = tempfile::tempdir().unwrap();
        let context = context();
        let got = std::cell::RefCell::new(String::new());
        let v = drive(
            &Probed,
            &Policy::default(),
            &resolved(),
            &context,
            t.path(),
            Duration::from_secs(1),
            &|| false,
            |id| -> Result<(Box<()>, u64), Refusal> {
                got.replace(id.to_owned());
                Err(Refusal::unkeyed("enough"))
            },
        );
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        assert_eq!(got.into_inner(), context.local_name);
    }

    fn one_slot_policy() -> Policy {
        let mut policy = Policy::default();
        policy.queue.max_concurrent = 1;
        policy
    }

    #[test]
    fn a_queue_wait_past_its_deadline_is_refused_naming_the_queue() {
        let t = tempfile::tempdir().unwrap();
        let _held = hold_only_slot(t.path());
        let started = Instant::now();
        let v = drive(
            &Probed,
            &one_slot_policy(),
            &resolved(),
            &context(),
            t.path(),
            Duration::from_millis(300),
            &|| false,
            no_stage,
        );
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert!(v.refusal.unwrap().reason.contains("queue"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_cancelled_run_leaves_the_queue_and_never_takes_the_slot() {
        let t = tempfile::tempdir().unwrap();
        let held = hold_only_slot(t.path());
        let flag = std::sync::atomic::AtomicBool::new(false);
        let v = std::thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                drive(
                    &Probed,
                    &one_slot_policy(),
                    &resolved(),
                    &context(),
                    t.path(),
                    Duration::from_secs(60),
                    &|| flag.load(Ordering::Relaxed),
                    no_stage,
                )
            });
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::Relaxed);
            let v = waiter.join().unwrap();
            drop(held);
            v
        });
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert!(v.refusal.unwrap().reason.contains("cancelled"));
        let queue = data::queue_dir(t.path());
        let slot = std::fs::read_to_string(queue.join("slot-0")).unwrap();
        let slot: crate::state::StoredEntry = serde_json::from_str(&slot).unwrap();
        assert_eq!(
            slot.data["ceilingMiB"], 1,
            "the cancelled run wrote its entry"
        );
        let waiting = crate::dirs::names_in(&queue.join("waiting")).unwrap();
        assert!(
            waiting.is_empty(),
            "the cancelled run left {waiting:?} behind"
        );
    }
}
