// SPDX-License-Identifier: Apache-2.0
//! The typed verdict of how a run ended, and the precedence that picks its kind.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::policy::Refusal;
use crate::spec::BackendId;

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerdictKind {
    /// Exited 0 with no signal.
    Ok,
    /// Exited non-zero, or died by a signal nothing else explains.
    ExitNonzero,
    /// Killed for exceeding the memory ceiling.
    Oom,
    /// Killed by the host for exceeding the timeout.
    Timeout,
    /// Hit the process-count limit.
    PidLimit,
    /// Never ran: the request exceeded the policy or the backend could not honour it.
    Refused,
}

/// How strongly a limit was enforced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Strength {
    /// Enforced by the kernel or hypervisor.
    Hard,
    /// Observed and acted on, but a process can overshoot.
    Soft,
    /// Not enforced.
    None,
}

/// Whether the network was blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkEnforcement {
    /// No traffic could leave.
    Blocked,
    /// The network was reachable.
    Open,
}

/// How the workdir was isolated from the original project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum FilesystemEnforcement {
    /// A writable APFS clone.
    Clone,
    /// A read-only mount.
    Mount,
}

/// Whether the process tree was contained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TreeEnforcement {
    /// Every descendant is killed with the run.
    Contained,
    /// Descendants may escape.
    BestEffort,
}

/// What the backend actually enforced; a verdict never claims more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Enforced {
    /// Memory ceiling strength.
    pub memory: Strength,
    /// Network blocking.
    pub network: NetworkEnforcement,
    /// Filesystem isolation.
    pub filesystem: FilesystemEnforcement,
    /// Process-count limit strength (`hard` or `none`).
    pub pids: Strength,
    /// Process-tree containment.
    pub tree: TreeEnforcement,
}

/// One file the run changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangedFile {
    /// Path relative to the workdir root.
    pub path: String,
    /// The new content; `None` for a binary file.
    pub content: Option<String>,
    /// The content was cut at the output cap.
    pub truncated: bool,
}

/// What a run returns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Verdict {
    /// How the run ended.
    pub verdict: VerdictKind,
    /// Exit code, if the process exited.
    pub exit_code: Option<i32>,
    /// Terminating signal, if any.
    pub signal: Option<i32>,
    /// Peak memory in MiB, if measured.
    #[serde(rename = "peakMiB")]
    pub peak_mib: Option<u64>,
    /// Run time in milliseconds.
    pub duration_ms: u64,
    /// Time spent queued, in milliseconds.
    pub queued_ms: u64,
    /// Captured standard output.
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
    /// The output cap was hit; never changes `verdict`.
    pub truncated: bool,
    /// Files the run changed.
    pub changed_files: Vec<ChangedFile>,
    /// Set exactly when `verdict` is `refused`.
    pub refusal: Option<Refusal>,
    /// The backend that ran it.
    pub backend: Option<BackendId>,
    /// What that backend enforced; `None` only on a refusal before a backend was chosen.
    pub enforced: Option<Enforced>,
}

/// The facts a backend observed about a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Observations {
    /// The request was refused.
    pub refused: bool,
    /// The host's timeout fired.
    pub timed_out: bool,
    /// The memory ceiling killed the run.
    pub oom_killed: bool,
    /// The process-count limit was hit.
    pub pid_limit_hit: bool,
    /// The exit code, if the process exited.
    pub exit_code: Option<i32>,
    /// The terminating signal, if any.
    pub signal: Option<i32>,
}

/// Picks the verdict kind. Precedence: `refused > timeout > oom > pid_limit > exit_nonzero > ok`.
///
/// `ok` requires `exit_code == Some(0)` and no signal; anything else with no other condition set,
/// including a death by signal or no exit code at all, is `exit_nonzero`.
pub fn decide(o: &Observations) -> VerdictKind {
    if o.refused {
        VerdictKind::Refused
    } else if o.timed_out {
        VerdictKind::Timeout
    } else if o.oom_killed {
        VerdictKind::Oom
    } else if o.pid_limit_hit {
        VerdictKind::PidLimit
    } else if o.exit_code == Some(0) && o.signal.is_none() {
        VerdictKind::Ok
    } else {
        VerdictKind::ExitNonzero
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Set = fn(&mut Observations);

    fn conditions() -> [(VerdictKind, Set); 4] {
        [
            (VerdictKind::Refused, |o| o.refused = true),
            (VerdictKind::Timeout, |o| o.timed_out = true),
            (VerdictKind::Oom, |o| o.oom_killed = true),
            (VerdictKind::PidLimit, |o| o.pid_limit_hit = true),
        ]
    }

    #[test]
    fn each_condition_alone() {
        for (kind, set) in conditions() {
            let mut o = Observations::default();
            set(&mut o);
            assert_eq!(decide(&o), kind);
        }
    }

    #[test]
    fn every_pair_resolves_to_the_higher() {
        let c = conditions();
        for i in 0..c.len() {
            for j in (i + 1)..c.len() {
                let mut o = Observations::default();
                (c[i].1)(&mut o);
                (c[j].1)(&mut o);
                assert_eq!(decide(&o), c[i].0, "{:?} vs {:?}", c[i].0, c[j].0);
            }
        }
    }

    #[test]
    fn nonzero_exit_loses_to_every_condition() {
        for (kind, set) in conditions() {
            let mut o = Observations {
                exit_code: Some(1),
                ..Default::default()
            };
            set(&mut o);
            assert_eq!(decide(&o), kind);
        }
        let o = Observations {
            exit_code: Some(1),
            ..Default::default()
        };
        assert_eq!(decide(&o), VerdictKind::ExitNonzero);
    }

    #[test]
    fn ok_needs_zero_exit_and_no_signal() {
        let ok = Observations {
            exit_code: Some(0),
            ..Default::default()
        };
        assert_eq!(decide(&ok), VerdictKind::Ok);
        let sig = Observations {
            exit_code: Some(0),
            signal: Some(9),
            ..Default::default()
        };
        assert_eq!(decide(&sig), VerdictKind::ExitNonzero);
    }

    #[test]
    fn signal_only_is_exit_nonzero() {
        let o = Observations {
            signal: Some(11),
            ..Default::default()
        };
        assert_eq!(decide(&o), VerdictKind::ExitNonzero);
        assert_eq!(decide(&Observations::default()), VerdictKind::ExitNonzero);
    }
}
