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
    /// Killed by the host because the run's writable directory outgrew `diskMiB`, or could not be
    /// measured within the walk's budget.
    DiskLimit,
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
    /// Traffic was blocked for the sandboxed processes, but a process could leave the sandbox
    /// (`macos-native`: an app started through LaunchServices runs unsandboxed).
    BestEffort,
}

/// How the workdir was isolated from the original project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum FilesystemEnforcement {
    /// A writable APFS clone.
    Clone,
    /// A read-only mount.
    Mount,
    /// A clone for the sandboxed processes, but a process could leave the sandbox and reach the
    /// original (`macos-native`: an app started through LaunchServices runs unsandboxed).
    BestEffort,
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
    /// Strength of the `diskMiB` ceiling on the run's writable directory: `soft` when the host
    /// watches the directory's allocated size and a workload can overshoot by what it writes
    /// between two looks, `hard` for a backend whose storage the kernel caps (none does today),
    /// `none` when nothing bounds it.
    pub disk: Strength,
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
    /// Peak allocated size of the run's writable directory in MiB, as the host measured it; `None`
    /// when the backend does not measure it. A lower bound: a poll can miss a spike.
    #[serde(rename = "diskPeakMiB")]
    pub disk_peak_mib: Option<u64>,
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

/// What a run that started measured, beyond the facts in [`Observations`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunOutcome {
    /// Peak memory in MiB, if measured.
    pub peak_mib: Option<u64>,
    /// Peak allocated size of the writable directory in MiB, if measured.
    pub disk_peak_mib: Option<u64>,
    /// Run time in milliseconds.
    pub duration_ms: u64,
    /// Time spent queued, in milliseconds.
    pub queued_ms: u64,
    /// Captured standard output.
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
    /// The output cap was hit.
    pub truncated: bool,
    /// Files the run changed.
    pub changed_files: Vec<ChangedFile>,
}

impl Verdict {
    /// Builds the verdict of a request that never ran: kind `refused`, with `refusal` set.
    ///
    /// `backend` and `enforced` are `None` only for a refusal that happened before a backend was
    /// chosen. Together with [`Verdict::finished`] this is the only way the crate builds a
    /// `Verdict`, so `refusal` is set exactly when `verdict` is `refused`.
    pub fn refused(
        refusal: Refusal,
        backend: Option<BackendId>,
        enforced: Option<Enforced>,
    ) -> Verdict {
        Verdict {
            verdict: VerdictKind::Refused,
            exit_code: None,
            signal: None,
            peak_mib: None,
            disk_peak_mib: None,
            duration_ms: 0,
            queued_ms: 0,
            stdout: String::new(),
            stderr: String::new(),
            truncated: false,
            changed_files: Vec::new(),
            refusal: Some(refusal),
            backend,
            enforced,
        }
    }

    /// Builds the verdict of a run that started: the kind comes from [`decide`], `refusal` is
    /// `None`.
    ///
    /// `o.refused` is ignored: a run that started was not refused, and a refusal needs the reason
    /// only [`Verdict::refused`] takes. A backend that observed a refusal calls that instead.
    pub fn finished(
        o: &Observations,
        backend: BackendId,
        enforced: Enforced,
        run: RunOutcome,
    ) -> Verdict {
        let kind = decide(&Observations {
            refused: false,
            ..*o
        });
        Verdict {
            verdict: kind,
            exit_code: o.exit_code,
            signal: o.signal,
            peak_mib: run.peak_mib,
            disk_peak_mib: run.disk_peak_mib,
            duration_ms: run.duration_ms,
            queued_ms: run.queued_ms,
            stdout: run.stdout,
            stderr: run.stderr,
            truncated: run.truncated,
            changed_files: run.changed_files,
            refusal: None,
            backend: Some(backend),
            enforced: Some(enforced),
        }
    }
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
    /// The writable directory outgrew `diskMiB` (or could not be measured in budget) and the host
    /// killed the run.
    pub disk_limit_hit: bool,
    /// The process-count limit was hit.
    pub pid_limit_hit: bool,
    /// The exit code, if the process exited.
    pub exit_code: Option<i32>,
    /// The terminating signal, if any.
    pub signal: Option<i32>,
}

/// Picks the verdict kind. Precedence:
/// `refused > timeout > oom > disk_limit > pid_limit > exit_nonzero > ok`.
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
    } else if o.disk_limit_hit {
        VerdictKind::DiskLimit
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

    fn enforced() -> Enforced {
        Enforced {
            memory: Strength::Hard,
            network: NetworkEnforcement::Blocked,
            filesystem: FilesystemEnforcement::Clone,
            pids: Strength::Hard,
            disk: Strength::Soft,
            tree: TreeEnforcement::Contained,
        }
    }

    #[test]
    fn a_disk_limit_verdict_serialises_its_kind_peak_and_soft_enforcement() {
        let o = Observations {
            disk_limit_hit: true,
            exit_code: Some(137),
            ..Default::default()
        };
        let run = RunOutcome {
            disk_peak_mib: Some(300),
            ..Default::default()
        };
        let v = Verdict::finished(&o, BackendId::AppleContainer, enforced(), run);
        let json = serde_json::to_value(&v).unwrap();
        assert_eq!(json["verdict"], "disk_limit");
        assert_eq!(json["diskPeakMiB"], 300);
        assert_eq!(json["enforced"]["disk"], "soft");
    }

    #[test]
    fn refused_constructor_sets_refusal_and_kind() {
        let v = Verdict::refused(Refusal::unkeyed("no"), None, None);
        assert_eq!(v.verdict, VerdictKind::Refused);
        assert_eq!(v.refusal.unwrap().reason, "no");
        assert_eq!(v.enforced, None);
    }

    #[test]
    fn finished_constructor_never_sets_refusal_or_refused_kind() {
        for (kind, set) in conditions() {
            let mut o = Observations::default();
            set(&mut o);
            let v = Verdict::finished(
                &o,
                BackendId::AppleContainer,
                enforced(),
                RunOutcome::default(),
            );
            assert_ne!(v.verdict, VerdictKind::Refused, "{kind:?}");
            assert_eq!(v.refusal, None, "{kind:?}");
            assert_eq!(v.enforced, Some(enforced()));
        }
        let o = Observations {
            exit_code: Some(0),
            ..Default::default()
        };
        let v = Verdict::finished(
            &o,
            BackendId::MacosNative,
            enforced(),
            RunOutcome::default(),
        );
        assert_eq!(v.verdict, VerdictKind::Ok);
        assert_eq!(v.exit_code, Some(0));
    }

    fn conditions() -> [(VerdictKind, Set); 5] {
        [
            (VerdictKind::Refused, |o| o.refused = true),
            (VerdictKind::Timeout, |o| o.timed_out = true),
            (VerdictKind::Oom, |o| o.oom_killed = true),
            (VerdictKind::DiskLimit, |o| o.disk_limit_hit = true),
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
