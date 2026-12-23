// SPDX-License-Identifier: Apache-2.0
//! The contract every backend implements. A backend runs one resolved spec inside a stage and
//! reports what it observed; the verdict is built from that report by the caller.

mod capture;
pub mod container;
pub mod native;
pub mod openfiles;

use crate::policy::{Refusal, ResolvedRun};
use crate::spec::BackendId;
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
    fn run(&self, run: &ResolvedRun, stage: &Self::Stage) -> Result<RunReport, Refusal>;
}
