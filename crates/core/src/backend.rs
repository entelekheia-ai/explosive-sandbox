// SPDX-License-Identifier: Apache-2.0
//! The contract every backend implements. A backend runs one resolved spec inside a stage and
//! reports what it observed; the verdict is built from that report by the caller.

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

pub trait Backend {
    /// The run directory this backend runs in.
    type Stage;

    fn id(&self) -> BackendId;
    /// Refuses, naming `setup`, when the backend cannot run on this machine as configured.
    fn probe(&self) -> Result<(), Refusal>;
    /// What this backend guarantees for this run; copied into the verdict.
    fn enforced(&self, run: &ResolvedRun) -> Enforced;
    /// Runs to completion, enforcing the timeout and the ceiling from the host.
    ///
    /// Refuses only what never ran. From the moment the command may have started, whatever goes wrong
    /// is an `Ok` whose observations carry an `interruption`, with everything that could be measured.
    ///
    /// Calls `started` once, when the command started and its timeout begins to count, and never for a run
    /// whose command only may have started. The call can take a quarter of a second, in which the run is not
    /// watched; that time counts against the timeout.
    fn run(
        &self,
        run: &ResolvedRun,
        stage: &Self::Stage,
        started: &dyn Fn(),
    ) -> Result<RunReport, Refusal>;
    /// What is known of the content `stage` held before its run and holds after it, asked once the run ended or was
    /// refused; `None` for a backend that does not say.
    fn provenance(&self, _stage: &Self::Stage) -> Option<Provenance> {
        None
    }
}
