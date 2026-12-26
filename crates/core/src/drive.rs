// SPDX-License-Identifier: Apache-2.0
//! One run from its queue slot to its verdict, over any backend.

use std::ops::Deref;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::backend::{Backend, RunReport};
use crate::context::RunContext;
use crate::data;
use crate::policy::{Policy, Refusal, ResolvedRun};
use crate::queue::{Queue, QueueError};
use crate::state::{Filled, Provenance, QueueEntry};
use crate::verdict::Verdict;

/// How a run ended.
#[derive(Debug)]
pub struct Ended {
    pub verdict: Verdict,
    /// `None` when the run ended before it had a stage.
    pub provenance: Option<Provenance>,
}

impl From<Verdict> for Ended {
    fn from(verdict: Verdict) -> Ended {
        Ended {
            verdict,
            provenance: None,
        }
    }
}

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
) -> Ended
where
    B: Backend,
    S: Deref<Target = B::Stage>,
{
    let enforced = backend.enforced(run);
    let refused = |r: Refusal| Ended::from(Verdict::refused(r, Some(backend.id()), Some(enforced)));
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
    let entry = QueueEntry::of_run(context, run);
    let deadline = Instant::now() + wait;
    let (slot, queue_ms) = match queue.acquire_unless(&entry, Some(deadline), cancelled) {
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
    let ended = if cancelled() {
        refused(Refusal::unkeyed("cancelled before the run"))
    } else {
        match backend.run(run, &stage, &|| slot.started()) {
            Ok(mut report) => {
                report.outcome.queued_ms = queue_ms.saturating_add(lock_ms);
                let RunReport {
                    observations,
                    outcome,
                } = report;
                Verdict::finished(&observations, backend.id(), enforced, outcome).into()
            }
            Err(r) => refused(r),
        }
    };
    let filled = Filled {
        network: run.network,
        limits: run.limits.clone(),
        masks: policy.masks.clone(),
    };
    let provenance = backend.provenance(&stage).map(|p| Provenance {
        filled: Some(filled),
        ..p
    });
    Ended {
        provenance,
        ..ended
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
        RunContext::mint(crate::state::Entry::Cli, None, false)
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
        fn run(&self, _: &ResolvedRun, _: &(), _: &dyn Fn()) -> Result<RunReport, Refusal> {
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

    /// A backend that runs and says that it has something to record.
    struct Recorded;

    impl Backend for Recorded {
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
        fn run(&self, _: &ResolvedRun, _: &(), _: &dyn Fn()) -> Result<RunReport, Refusal> {
            Err(Refusal::unkeyed("no"))
        }
        fn provenance(&self, _: &()) -> Option<Provenance> {
            Some(Provenance {
                stage_ms: 1,
                members: None,
                files: Default::default(),
                packages: None,
                changed: None,
                container_signed_by_apple: None,
                image: None,
                filled: None,
                spec_hash: None,
            })
        }
    }

    /// The journal says what the policy chose for the run, whatever the backend.
    #[test]
    fn what_the_policy_filled_in_is_in_the_provenance() {
        let t = tempfile::tempdir().unwrap();
        let policy = Policy {
            masks: vec!["*.pem".into()],
            ..Policy::default()
        };
        let ended = drive(
            &Recorded,
            &policy,
            &resolved(),
            &context(),
            t.path(),
            Duration::from_secs(5),
            &|| false,
            |_| Ok((Box::new(()), 0)),
        );
        let filled = ended.provenance.unwrap().filled.expect("filled");
        assert_eq!(filled.network, NetworkProfile::Offline);
        assert_eq!(filled.limits, resolved().limits);
        assert_eq!(filled.masks, ["*.pem"]);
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
        )
        .verdict;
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
        fn run(&self, _: &ResolvedRun, _: &(), _: &dyn Fn()) -> Result<RunReport, Refusal> {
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
        )
        .verdict;
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        assert_eq!(got.into_inner(), context.local_name);
    }

    /// A backend whose command starts as soon as it is run, and that looks at the queue around it.
    struct Starting<'a> {
        data: &'a Path,
        seen: std::cell::RefCell<Vec<serde_json::Value>>,
    }

    impl Starting<'_> {
        fn look(&self) {
            let queue = crate::queue::snapshot(&data::queue_dir(self.data)).unwrap();
            let held = queue.holders.into_iter().map(|h| h.expect("readable").data);
            self.seen.borrow_mut().extend(held);
        }
    }

    impl Backend for Starting<'_> {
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
        fn run(&self, _: &ResolvedRun, _: &(), started: &dyn Fn()) -> Result<RunReport, Refusal> {
            self.look();
            started();
            self.look();
            Ok(RunReport {
                observations: crate::verdict::Observations {
                    exit_code: Some(0),
                    ..Default::default()
                },
                outcome: Default::default(),
            })
        }
    }

    /// The stage of a native run waits for the per-user lock, with the slot held: the command has not started.
    #[test]
    fn a_run_has_its_start_in_the_queue_only_once_its_command_started() {
        let t = tempfile::tempdir().unwrap();
        let backend = Starting {
            data: t.path(),
            seen: Default::default(),
        };
        let v = drive(
            &backend,
            &Policy::default(),
            &resolved(),
            &context(),
            t.path(),
            Duration::from_secs(1),
            &|| false,
            |_| {
                backend.look();
                Ok((Box::new(()), 0))
            },
        )
        .verdict;
        assert_eq!(v.verdict, VerdictKind::Ok);
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        let seen = backend.seen.into_inner();
        let [staged, prepared, started] = &seen[..] else {
            panic!("{seen:?}")
        };
        for entry in [staged, prepared] {
            assert!(entry["heldSince"].is_string() && entry.get("startedAt").is_none());
            assert_eq!(
                (&entry["timeoutMs"], &entry["argv"][0]),
                (&1000.into(), &"true".into())
            );
        }
        let moment = |of: &str| started[of].as_str().unwrap().to_owned();
        assert!(moment("startedAt") > moment("heldSince"));
        let mut rest = started.clone();
        rest.as_object_mut().unwrap().remove("startedAt");
        assert_eq!(&rest, staged, "nothing else of the entry changed");
        let slot = std::fs::read(data::queue_dir(t.path()).join("slot-0")).unwrap();
        assert!(slot.is_empty(), "the command stayed after the run");
    }

    /// Class: another process holds the queue's mutex from the moment the run has its slot. The run is as it
    /// would have been, and the two waits are bounded.
    #[test]
    fn a_mutex_held_by_another_process_never_fails_a_run_and_delays_it_a_little() {
        struct Blocked(std::fs::File);
        impl Backend for Blocked {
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
            fn run(
                &self,
                _: &ResolvedRun,
                _: &(),
                started: &dyn Fn(),
            ) -> Result<RunReport, Refusal> {
                self.0.lock().unwrap();
                let at = Instant::now();
                started();
                let took = at.elapsed();
                assert!(took >= Duration::from_millis(250), "{took:?}");
                assert!(took < Duration::from_millis(900), "{took:?}");
                Ok(RunReport {
                    observations: crate::verdict::Observations {
                        exit_code: Some(0),
                        ..Default::default()
                    },
                    outcome: Default::default(),
                })
            }
        }
        let t = tempfile::tempdir().unwrap();
        drop(hold_only_slot(t.path()));
        let queue = data::queue_dir(t.path());
        let mutex = || std::fs::File::open(queue.join("queue.lock")).unwrap();
        let backend = Blocked(mutex());
        let at = Instant::now();
        let v = drive(
            &backend,
            &Policy::default(),
            &resolved(),
            &context(),
            t.path(),
            Duration::from_secs(1),
            &|| false,
            |_| Ok((Box::new(()), 0)),
        )
        .verdict;
        let took = at.elapsed();
        assert!(took < Duration::from_secs(3), "{took:?}");
        assert_eq!((v.verdict, v.exit_code), (VerdictKind::Ok, Some(0)));
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        let slot = std::fs::read_to_string(queue.join("slot-0")).unwrap();
        assert!(!slot.contains("startedAt"), "written without the mutex");
        // Not emptied without the mutex either: a reader could take it for a holder of everything.
        assert!(slot.contains("argv"));
        assert!(
            std::fs::File::open(queue.join("slot-0"))
                .unwrap()
                .try_lock()
                .is_ok()
        );
        drop(backend);
        drop(hold_only_slot(t.path()));
        assert_eq!(std::fs::read(queue.join("slot-0")).unwrap(), b"");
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
        )
        .verdict;
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert!(v.refusal.unwrap().reason.contains("queue"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_cancelled_run_leaves_the_queue_and_never_takes_the_slot() {
        let t = tempfile::tempdir().unwrap();
        let held = hold_only_slot(t.path());
        let flag = std::sync::atomic::AtomicBool::new(false);
        let (v, slot) = std::thread::scope(|scope| {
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
                .verdict
            });
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::Relaxed);
            let v = waiter.join().unwrap();
            // Before the holder lets go of it, which empties the file.
            let slot = std::fs::read_to_string(data::queue_dir(t.path()).join("slot-0")).unwrap();
            drop(held);
            (v, slot)
        });
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert!(v.refusal.unwrap().reason.contains("cancelled"));
        let queue = data::queue_dir(t.path());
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
