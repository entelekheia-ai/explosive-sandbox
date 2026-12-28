// SPDX-License-Identifier: Apache-2.0
//! One run from its queue slot to its verdict, over any backend.

use std::cell::Cell;
use std::fs::File;
use std::ops::Deref;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::admission::{Machine, WaitsFor};
use crate::backend::{Backend, Caller, RunReport, Stop, Used};
use crate::context::{RunContext, Timestamp};
use crate::data;
use crate::policy::{Policy, Refusal, ResolvedRun};
use crate::queue::{Queue, QueueError, Slot};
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

/// Probes, queues, stages and runs; a failure before the run starts is a refused verdict. The queue asks `machine` whether there is room.
/// `make_stage` gets the file of [`Backend::lock_first`], locked, and returns the stage and the milliseconds it spent waiting for what an
/// earlier run left, which count as queue time. `stop` says who wants the run to end; one that
/// ends before its command is refused, whatever else went wrong by then.
#[allow(clippy::too_many_arguments)]
pub fn drive<B, S>(
    backend: &B,
    policy: &Policy,
    run: &ResolvedRun,
    context: &RunContext,
    data: &Path,
    machine: fn() -> Option<Machine>,
    wait: Duration,
    stop: &dyn Fn() -> Option<Stop>,
    make_stage: impl FnOnce(&str, Option<File>) -> Result<(S, u64), Refusal>,
) -> Ended
where
    B: Backend,
    S: Deref<Target = B::Stage>,
{
    let enforced = backend.enforced(run);
    let refused = |r: Refusal| Ended::from(Verdict::refused(r, Some(backend.id()), Some(enforced)));
    // What failed because the run was being stopped says that first.
    let said = |r: Refusal| match stop() {
        Some(who) => who.refusal_of(r),
        None => r,
    };
    // Before the queue and the stage: a backend that cannot run must not wait, take the native lock,
    // or clone a project.
    let first = match backend.probe().and_then(|()| backend.lock_first()) {
        Ok(first) => first,
        Err(r) => return refused(r),
    };
    let queue = Queue::new(data::queue_dir(data), &policy.queue, machine);
    let entry = QueueEntry::of_run(context, run);
    let deadline = Instant::now() + wait;
    let cancelled = || stop().is_some();
    let entered = queue.acquire_unless(&entry, first.as_ref(), Some(deadline), &cancelled);
    let (slot, queue_ms) = match entered {
        Ok(got) => got,
        Err(QueueError::TimedOut(what)) => {
            return refused(Refusal::unkeyed(format!(
                "queue wait ended after {:.1} s {}",
                wait.as_secs_f64(),
                missed(what)
            )));
        }
        Err(e) => return refused(stop().map_or(Refusal::unkeyed(e.to_string()), Stop::refusal)),
    };
    if let Some(who) = stop() {
        return refused(who.refusal());
    }
    let (stage, lock_ms) = match make_stage(&context.local_name, first) {
        Ok(got) => got,
        Err(r) => return refused(said(r)),
    };
    let ended = if let Some(who) = stop() {
        refused(who.refusal())
    } else {
        let holder = Holder {
            slot: &slot,
            at: Cell::new(None),
            stop,
        };
        match backend.run(run, &stage, &holder) {
            Ok(mut report) => {
                report.outcome.queued_ms = queue_ms.saturating_add(lock_ms);
                let RunReport {
                    observations,
                    outcome,
                } = report;
                Verdict::finished(&observations, backend.id(), enforced, outcome).into()
            }
            Err(r) => refused(said(r)),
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

/// What a run that waited for `what` did not get, as the end of a sentence.
fn missed(what: Option<WaitsFor>) -> &'static str {
    match what {
        None | Some(WaitsFor::Slot) => "without a free slot",
        Some(WaitsFor::Budget) => {
            "without room in the policy's `queue.memoryBudgetMiB` beside the runs at work"
        }
        Some(WaitsFor::Memory) => {
            "without enough memory: what the machine had available did not cover this run and what the ones at work may still take"
        }
        Some(WaitsFor::Pressure) => {
            "without enough memory: the system said that the machine was short of it"
        }
        Some(WaitsFor::Native) => {
            "without its turn: native runs go one at a time, and another was at work or before it"
        }
    }
}

/// The run in its slot, as its backend sees its caller.
struct Holder<'a> {
    slot: &'a Slot,
    /// When the command started, from the first time that is said.
    at: Cell<Option<Timestamp>>,
    stop: &'a dyn Fn() -> Option<Stop>,
}

impl Caller for Holder<'_> {
    fn started(&self) -> bool {
        let first = self.at.get().is_none();
        let at = self.at.get().unwrap_or_else(Timestamp::now);
        self.at.set(Some(at));
        self.slot.started(at, first)
    }

    fn stop(&self) -> Option<Stop> {
        (self.stop)()
    }

    fn uses(&self, used: Used) {
        self.slot.uses(used);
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

    /// A machine with room for all that a test starts.
    fn roomy() -> Option<Machine> {
        Some(Machine {
            memory_mib: 65536,
            available_mib: 60000,
            pressure: crate::admission::Pressure::Normal,
            processors: 16,
        })
    }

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
        fn run(&self, _: &ResolvedRun, _: &(), _: &dyn Caller) -> Result<RunReport, Refusal> {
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
        fn run(&self, _: &ResolvedRun, _: &(), _: &dyn Caller) -> Result<RunReport, Refusal> {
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
                folder: None,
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
            roomy,
            Duration::from_secs(5),
            &|| None,
            |_, _| Ok((Box::new(()), 0)),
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
            roomy,
            Duration::from_secs(1),
            &|| None,
            |_, _| -> Result<(Box<()>, u64), Refusal> { panic!("a stage was built") },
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
        fn run(&self, _: &ResolvedRun, _: &(), _: &dyn Caller) -> Result<RunReport, Refusal> {
            panic!("a run that never got a slot was run");
        }
    }

    fn no_stage(_: &str, _: Option<File>) -> Result<(Box<()>, u64), Refusal> {
        panic!("a stage was built for a run that never got a slot");
    }

    /// Holds the only slot of `dir`'s queue, as another process would.
    fn hold_only_slot(dir: &Path) -> crate::queue::Slot {
        let (slot, _) = Queue::new(data::queue_dir(dir), &Policy::default().queue, || None)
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
            roomy,
            Duration::from_secs(1),
            &|| None,
            |id, _| -> Result<(Box<()>, u64), Refusal> {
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
        fn run(&self, _: &ResolvedRun, _: &(), caller: &dyn Caller) -> Result<RunReport, Refusal> {
            self.look();
            assert!(caller.started());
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

    /// The stage is made with the slot held, and can take a while: the command has not started.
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
            roomy,
            Duration::from_secs(1),
            &|| None,
            |_, _| {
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
                caller: &dyn Caller,
            ) -> Result<RunReport, Refusal> {
                self.0.lock().unwrap();
                let at = Instant::now();
                assert!(!caller.started());
                let took = at.elapsed();
                assert!(took >= Duration::from_millis(250), "{took:?}");
                let at = Instant::now();
                assert!(!caller.started(), "asked again, and still not free");
                assert!(at.elapsed() < Duration::from_millis(100), "it waits once");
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
            roomy,
            Duration::from_secs(1),
            &|| None,
            |_, _| Ok((Box::new(()), 0)),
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
        policy.queue.max_concurrent = Some(1);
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
            roomy,
            Duration::from_millis(300),
            &|| None,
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
                    roomy,
                    Duration::from_secs(60),
                    &|| flag.load(Ordering::Relaxed).then_some(Stop::User),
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
        assert!(v.refusal.unwrap().reason.contains("the user stopped it"));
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

    /// The start is written once the mutex is free, with the moment it was at.
    #[test]
    fn a_start_that_could_not_be_written_is_written_on_a_later_turn() {
        let t = tempfile::tempdir().unwrap();
        let queue = data::queue_dir(t.path());
        let slot = hold_only_slot(t.path());
        let holder = Holder {
            slot: &slot,
            at: Cell::new(None),
            stop: &|| None,
        };
        let mutex = std::fs::File::open(queue.join("queue.lock")).unwrap();
        mutex.lock().unwrap();
        assert!(!holder.started());
        let at = holder.at.get().unwrap().rfc3339();
        mutex.unlock().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert!(holder.started());
        let slot = std::fs::read_to_string(queue.join("slot-0")).unwrap();
        assert!(slot.contains(&format!("\"startedAt\":\"{at}\"")), "{slot}");
    }

    /// Whatever failed because the run was being stopped, the refusal says who stopped it.
    #[test]
    fn a_run_stopped_while_it_is_prepared_says_who_stopped_it() {
        let t = tempfile::tempdir().unwrap();
        let flag = Cell::new(None);
        let v = drive(
            &Probed,
            &Policy::default(),
            &resolved(),
            &context(),
            t.path(),
            roomy,
            Duration::from_secs(1),
            &|| flag.get(),
            |_, _| -> Result<(Box<()>, u64), Refusal> {
                flag.set(Some(Stop::CallerGone));
                Err(Refusal::unkeyed("the clone failed"))
            },
        )
        .verdict;
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert_eq!(v.enforced.unwrap().memory, Strength::Hard);
        let reason = v.refusal.unwrap().reason;
        assert!(
            reason.contains("the process that started it ended"),
            "{reason}"
        );
    }
}
