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
    /// Started, or may have started, and the host lost sight of it before it could tell how it ended:
    /// the sandbox was stopped from outside, or a step after the start failed. `interruption` says
    /// what happened.
    ///
    /// What the run printed and changed is kept as far as it could be read, `exitCode` and `signal`
    /// are `null`, and `peakMiB` is `null` when nobody could read it. A limit the host had already
    /// seen hit is reported as that limit instead.
    ///
    /// A limit it had not seen is not excluded: when the container's counters were lost, the run may
    /// have hit the memory or the process limit first, and nothing says whether the workload had a
    /// part in the loss. No attempt from inside a container to end its VM or to make the counters
    /// unreadable has worked, but processes that cannot be killed for longer than the host waits would
    /// do it. Never read this kind as a run that would have been `ok`.
    Interrupted,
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

/// What of a run's text was cut at the output cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Cut {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
    /// The files the run changed: the content of one, or files that are not listed.
    Files,
}

impl Cut {
    /// Those of the three that were cut.
    pub fn of(stdout: bool, stderr: bool, files: bool) -> Vec<Cut> {
        let all = [
            (stdout, Cut::Stdout),
            (stderr, Cut::Stderr),
            (files, Cut::Files),
        ];
        all.iter()
            .filter(|(cut, _)| *cut)
            .map(|one| one.1)
            .collect()
    }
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
    /// How many bytes the file has, a link its target; absent when an older version wrote this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// What a run returns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Verdict {
    /// How the run ended.
    pub verdict: VerdictKind,
    /// Exit code, if the process exited; `None` when `verdict` is `interrupted`.
    pub exit_code: Option<i32>,
    /// Terminating signal, if any; `None` when `verdict` is `interrupted`.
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
    /// The output cap was hit; never changes `verdict`. `cut` says by what.
    pub truncated: bool,
    /// What was cut when `truncated` is true; absent when nothing was, and when an older version wrote this.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cut: Vec<Cut>,
    /// Files the run changed.
    pub changed_files: Vec<ChangedFile>,
    /// Set exactly when `verdict` is `refused`.
    pub refusal: Option<Refusal>,
    /// What interrupted the run, a sentence for a person. Set when `verdict` is `interrupted`, and beside a limit when
    /// the sandbox could not be ended in time after it; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruption: Option<String>,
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
    /// What was cut at the output cap.
    pub cut: Vec<Cut>,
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
            cut: Vec::new(),
            changed_files: Vec::new(),
            refusal: Some(refusal),
            interruption: None,
            backend,
            enforced,
        }
    }

    /// Builds the verdict of a run that started: the kind comes from [`decide`], `refusal` is
    /// `None`. `interruption` is set when the kind is `interrupted`, and beside a limit only by `o.outlived`; `exit_code` and
    /// `signal` are `None` for an `interrupted` one: with the sandbox gone they can be those of the host's own client
    /// rather than the command's.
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
            ..o.clone()
        });
        let interrupted = kind == VerdictKind::Interrupted;
        Verdict {
            verdict: kind,
            exit_code: o.exit_code.filter(|_| !interrupted),
            signal: o.signal.filter(|_| !interrupted),
            peak_mib: run.peak_mib,
            disk_peak_mib: run.disk_peak_mib,
            duration_ms: run.duration_ms,
            queued_ms: run.queued_ms,
            stdout: run.stdout,
            stderr: run.stderr,
            truncated: !run.cut.is_empty(),
            cut: run.cut,
            changed_files: run.changed_files,
            refusal: None,
            interruption: match (
                o.interruption.as_deref().filter(|_| interrupted),
                &o.outlived,
            ) {
                (None, None) => None,
                (Some(why), None) => Some(printable(why)),
                (None, Some(outlived)) => Some(printable(outlived)),
                (Some(why), Some(outlived)) => Some(printable(&format!("{why}; {outlived}"))),
            },
            backend: Some(backend),
            enforced: Some(enforced),
        }
    }
}

/// The most characters of an `interruption`.
const INTERRUPTION_MAX: usize = 1024;

/// `why` as one line of at most [`INTERRUPTION_MAX`] characters: it can quote what a tool printed. Each run
/// of white space and control characters becomes one space, and what is too long loses its middle, because
/// the end is where a reason says what could not be ruled out.
fn printable(why: &str) -> String {
    const CUT: &str = " [...] ";
    let blank = |c: char| c.is_control() || c.is_whitespace();
    let words: Vec<&str> = why.split(blank).filter(|w| !w.is_empty()).collect();
    let line: Vec<char> = words.join(" ").chars().collect();
    if line.is_empty() {
        return "no reason was given".to_owned();
    }
    if line.len() <= INTERRUPTION_MAX {
        return line.into_iter().collect();
    }
    let kept = INTERRUPTION_MAX - CUT.len();
    let (head, tail) = (kept / 2, kept - kept / 2);
    let (head, tail) = (&line[..head], &line[line.len() - tail..]);
    head.iter()
        .chain(&CUT.chars().collect::<Vec<_>>())
        .chain(tail)
        .collect()
}

/// The facts a backend observed about a run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
    /// What kept the host from seeing the run to its end, when something did.
    pub interruption: Option<String>,
    /// Why the sandbox was up for longer than the host wanted it, when it was. Told beside a limit too, which does not
    /// explain it.
    pub outlived: Option<String>,
    /// The exit code, if the process exited.
    pub exit_code: Option<i32>,
    /// The terminating signal, if any.
    pub signal: Option<i32>,
}

/// Picks the verdict kind. Precedence:
/// `refused > timeout > oom > disk_limit > pid_limit > interrupted > exit_nonzero > ok`.
///
/// A limit somebody observed explains the end better than the interruption that followed it, and an
/// exit code beside a lost measurement is not the whole story.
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
    } else if o.interruption.is_some() || o.outlived.is_some() {
        VerdictKind::Interrupted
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

    fn conditions() -> [(VerdictKind, Set); 6] {
        [
            (VerdictKind::Refused, |o| o.refused = true),
            (VerdictKind::Timeout, |o| o.timed_out = true),
            (VerdictKind::Oom, |o| o.oom_killed = true),
            (VerdictKind::DiskLimit, |o| o.disk_limit_hit = true),
            (VerdictKind::PidLimit, |o| o.pid_limit_hit = true),
            (VerdictKind::Interrupted, |o| {
                o.interruption = Some("the VM is gone".into())
            }),
        ]
    }

    /// The reason can quote a tool: no control character of it reaches a terminal or a line of the
    /// journal, and its size is bounded with both ends kept, since the last words say what is unknown.
    #[test]
    fn an_interruption_is_one_bounded_line_of_printable_text() {
        let told = |why: String| {
            let o = Observations {
                interruption: Some(why),
                ..Default::default()
            };
            let run = RunOutcome::default();
            Verdict::finished(&o, BackendId::AppleContainer, enforced(), run)
                .interruption
                .unwrap()
        };
        assert_eq!(
            told("a\u{1b}[31mb\r\n\tc\u{0}\u{9b}d".into()),
            "a [31mb c d"
        );
        assert_eq!(
            told("é".repeat(INTERRUPTION_MAX)),
            "é".repeat(INTERRUPTION_MAX)
        );
        let long = told(format!("first {} last", "é".repeat(70_000)));
        assert_eq!(long.chars().count(), INTERRUPTION_MAX, "{long}");
        assert!(long.starts_with("first é") && long.ends_with("é last"));
        assert!(long.contains(" [...] "));
        assert!(!told("\n".into()).is_empty(), "a reason is never blank");
    }

    /// What lost sight of the run stands beside `interrupted` and nothing else, and the exit code and signal of a
    /// run nobody saw end are never passed on; a limit the host saw keeps them.
    #[test]
    fn an_interruption_is_told_only_when_nothing_explains_the_end_better() {
        let lost = Observations {
            interruption: Some("the VM is gone".into()),
            exit_code: Some(137),
            signal: Some(9),
            ..Default::default()
        };
        let verdict = |o: &Observations| {
            Verdict::finished(
                o,
                BackendId::AppleContainer,
                enforced(),
                RunOutcome {
                    stdout: "partial".into(),
                    duration_ms: 37_000,
                    ..Default::default()
                },
            )
        };
        let v = verdict(&lost);
        assert_eq!(v.verdict, VerdictKind::Interrupted);
        assert_eq!(v.interruption.as_deref(), Some("the VM is gone"));
        assert_eq!((v.exit_code, v.signal, v.peak_mib), (None, None, None));
        assert_eq!((v.stdout.as_str(), v.duration_ms), ("partial", 37_000));
        assert_eq!(v.enforced, Some(enforced()));
        let json = serde_json::to_value(&v).unwrap();
        assert_eq!(json["verdict"], "interrupted");
        assert_eq!(json["interruption"], "the VM is gone");

        let v = verdict(&Observations {
            timed_out: true,
            ..lost
        });
        assert_eq!(v.verdict, VerdictKind::Timeout);
        assert_eq!(v.interruption, None);
        assert_eq!((v.exit_code, v.signal), (Some(137), Some(9)));
        assert_eq!(v.enforced, Some(enforced()));
        let json = serde_json::to_value(&v).unwrap();
        assert!(json.get("interruption").is_none(), "{json}");
        assert!(json["peakMiB"].is_null(), "{json}");

        // A sandbox that could not be ended is told whatever ended the command.
        let outlived = |timed_out| {
            verdict(&Observations {
                timed_out,
                exit_code: Some(0),
                outlived: Some("it is still up".into()),
                ..Default::default()
            })
        };
        for (timed_out, kind) in [
            (true, VerdictKind::Timeout),
            (false, VerdictKind::Interrupted),
        ] {
            let v = outlived(timed_out);
            assert_eq!(v.verdict, kind);
            assert_eq!(v.interruption.as_deref(), Some("it is still up"));
            assert_eq!(v.enforced, Some(enforced()));
        }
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
