// SPDX-License-Identifier: Apache-2.0
//! The contract every backend implements. A backend runs one resolved spec inside a stage and
//! reports what it observed; the verdict is built from that report by the caller.

use std::fs::File;
use std::time::Duration;

use crate::policy::{Refusal, ResolvedRun};
use crate::spec::BackendId;
use crate::state::Provenance;
use crate::verdict::{Enforced, Observations, RunOutcome};

/// What one run produced: the facts `decide()` reads, and the outcome the verdict carries.
#[derive(Debug)]
pub struct RunReport {
    pub observations: Observations,
    pub outcome: RunOutcome,
}

/// The memory a run takes at one moment, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Used {
    /// What the workload uses; `None` when it could not be asked.
    pub memory: Option<u64>,
    /// What the host gives for it, as the host measures it.
    pub host: u64,
}

/// How often a backend tells its caller what a run uses.
pub const USED_EVERY: Duration = Duration::from_secs(2);

/// Who asked that a run end before its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The one who started it, who no longer wants it: an interrupted call, or a key in the terminal.
    Caller,
    /// The user, by `stop` or in the app.
    User,
    /// Nobody: the process that started it is gone.
    CallerGone,
}

impl Stop {
    /// Who, as the subject of a sentence.
    fn who(self) -> &'static str {
        match self {
            Stop::Caller => "its caller interrupted it",
            Stop::User => "the user stopped it",
            Stop::CallerGone => "the process that started it ended",
        }
    }

    /// The `interruption` of a run whose command this ended.
    pub fn interruption(self) -> String {
        format!("stopped before its end: {}", self.who())
    }

    /// The refusal of a run this ended before its command.
    pub fn refusal(self) -> Refusal {
        Refusal::unkeyed(format!("stopped before its command ran: {}", self.who()))
    }

    /// [`refusal`](Self::refusal) of a run that `failed` while it was being stopped, which it keeps: that can say what is left of it.
    pub fn refusal_of(self, failed: Refusal) -> Refusal {
        let own = self.refusal();
        match failed.reason.starts_with(&own.reason) {
            true => failed,
            false => Refusal::unkeyed(format!("{}; {}", own.reason, failed.reason)),
        }
    }
}

/// The caller of a backend's run, as the run sees it. A closure is one that only wants to know of the start.
pub trait Caller {
    /// The command started, and its timeout begins to count. Asked again on every turn until it is `true`, which says that the
    /// start is known where it has to be. The first call can take a quarter of a second, in which the run is not watched; that
    /// time counts against the timeout.
    fn started(&self) -> bool;

    /// Who wants the run to end now, if anyone does. Asked on every turn, and before the command.
    fn stop(&self) -> Option<Stop> {
        None
    }

    /// What the run uses now. Told every [`USED_EVERY`] while the command runs, and not at all for a run that is shorter.
    fn uses(&self, _used: Used) {}
}

impl<F: Fn()> Caller for F {
    fn started(&self) -> bool {
        self();
        true
    }
}

pub trait Backend {
    /// The run directory this backend runs in.
    type Stage;

    fn id(&self) -> BackendId;
    /// Refuses, naming `setup`, when the backend cannot run on this machine as configured.
    fn probe(&self) -> Result<(), Refusal>;
    /// The file whose lock a run of this backend holds, before it has a slot, until it ends; `None` when such runs do not wait
    /// for each other. It is given open and not locked.
    fn lock_first(&self) -> Result<Option<File>, Refusal> {
        Ok(None)
    }
    /// What this backend guarantees for this run; copied into the verdict.
    fn enforced(&self, run: &ResolvedRun) -> Enforced;
    /// Runs to completion, enforcing the timeout and the ceiling from the host.
    ///
    /// Refuses only what never ran. From the moment the command may have started, whatever goes wrong
    /// is an `Ok` whose observations carry an `interruption`, with everything that could be measured.
    ///
    /// Tells `caller` of the start when the command started, and never for a run whose command only may have started. A run
    /// that `caller` stops is refused while its command has not run, and else ended as one past its timeout is, with an
    /// `interruption` that says who asked.
    fn run(
        &self,
        run: &ResolvedRun,
        stage: &Self::Stage,
        caller: &dyn Caller,
    ) -> Result<RunReport, Refusal>;
    /// What is known of the content `stage` held before its run and holds after it, asked once the run ended or was
    /// refused; `None` for a backend that does not say.
    fn provenance(&self, _stage: &Self::Stage) -> Option<Provenance> {
        None
    }
}
