// SPDX-License-Identifier: Apache-2.0
//! What ran and what vouches for it, as the app gets it: bounded, since a line of the journal is not.

use std::collections::BTreeMap;

use explosive_sandbox_core::state::{self, MAX_MANAGERS, MAX_WORDS, Verification, VerifyResult};
use explosive_sandbox_core::status::truncate;
use explosive_sandbox_core::{run_data, what_ran};

/// The most reasons of an answer that are given.
const MAX_REASONS: usize = 20;
/// The most places of a reason, as many as `verify` writes.
const MAX_PLACES: usize = 10;
/// The most bytes of a name or a path.
const MAX_NAME: usize = 1024;
/// The most bytes of a sentence.
const MAX_SENTENCE: usize = 4096;
/// The words of what vouches for a package, in the order they are given; others come after.
const WORDS: [&str; 6] = [
    "contradicted",
    "signed",
    "published",
    "git-commit",
    "locked",
    "none",
];

/// What a run that ended started from, what it changed, and what `verify` answered. The names and the paths in it are text of the
/// project: show them as plain text.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WhatRan {
    /// The full name of the commit the project was at; absent when none is known.
    pub commit: Option<String>,
    /// How many files and folders are not as the commit has them, packages and test files aside; absent when that is not known.
    pub not_the_commits: Option<u64>,
    /// Why `verify` cannot compare the run with a commit of its own, a sentence for a person; absent when it can be asked.
    pub no_answer: Option<String>,
    /// The folder that ran, as the spec named it.
    pub project: Option<String>,
    /// How many files there were, test files included.
    pub files: Option<u64>,
    pub test_files: u64,
    /// The installed packages, by their manager.
    pub packages: Vec<PackageCounts>,
    /// How many folders beside the packages were left out of what the run had, since a build does not need them. No answer says anything of them.
    #[uniffi(default = 0)]
    pub unneeded: u64,
    /// What the run did to the files; absent when no command ran.
    pub changed: Option<Changes>,
    /// The declarations of the run whose record is on this machine.
    pub declarations: Vec<Declared>,
    /// Whether some records were not looked at, so that `declarations` can lack some.
    #[uniffi(default = false)]
    pub declarations_cut: bool,
}

/// How the installed packages of one manager compared, as the run started, with what the manager keeps on this machine. It is no proof.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PackageCounts {
    pub manager: String,
    /// The same as in the manager's cache.
    pub intact: u64,
    /// Another than in the manager's cache.
    pub altered: u64,
    /// There was nothing at hand to compare them with.
    pub unconfirmed: u64,
    /// Those of any kind whose name, version or source does not agree.
    pub doubted: u64,
    /// What stands in the place of a package and is none.
    pub loose: u64,
}

/// How many files a run changed.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Changes {
    pub created: u64,
    pub modified: u64,
    pub deleted: u64,
    /// Whether every file was read after the run: else a change may not be counted.
    pub is_whole: bool,
}

/// A declaration that was written of the run.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Declared {
    /// The day the run started, in UTC.
    pub tested_at: String,
    /// The name of its file in `.explosive-sandbox/journal/`, which may be there no longer.
    pub file: String,
}

/// The answers of `verify` that are kept about one run.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Answers {
    /// The one that stands for the run, by the core's rule; absent when there is none, or all are about other commits.
    pub standing: Option<Answer>,
    /// How many are kept, those about other commits too.
    pub count: u64,
}

/// What `verify` answered about a run and its own commit.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Answer {
    /// `verified`, `differs`, `unconfirmed`, or `none` when there is no answer.
    pub result: String,
    /// Why there is no answer. With the result `none` and no refusal, a later version answered in a word that this one does not know.
    pub refusal: Option<String>,
    /// When, RFC 3339 in UTC.
    pub at: String,
    /// The version that answered.
    pub by: String,
    /// Whether no registry was asked.
    pub offline: bool,
    /// Why none was: `requested`, `policy` or `not-approved`.
    pub offline_because: Option<String>,
    /// The commit the run was compared with.
    pub commit: Option<String>,
    /// The answer in a sentence of `verify`, cut to 4 KiB.
    pub summary: String,
    /// The first twenty.
    pub reasons: Vec<Reason>,
    pub reasons_left_out: u64,
    /// What vouches for the packages, for the first managers by name.
    pub vouched: Vec<Vouched>,
    pub managers_left_out: u64,
    /// How many packages the commit's lockfile does not name.
    pub outside_lockfile: u64,
    /// How many files were let through with nothing to vouch for them.
    pub excepted: u64,
    /// How many test files ran beside the project.
    pub test_files: u64,
}

/// One reason for which a run is not verified.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Reason {
    /// Its name, which can be one of a later version.
    pub why: String,
    /// The package manager whose packages are counted; absent for a reason that is of none.
    pub manager: Option<String>,
    pub count: u64,
    /// The first ten.
    pub places: Vec<Place>,
    pub places_left_out: u64,
}

/// A path at the project's root, and how much of what is counted is in it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Place {
    pub path: String,
    pub count: u64,
}

/// What vouches for the packages of one manager.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Vouched {
    pub manager: String,
    /// The packages by their highest step, `contradicted` first and those this version knows before others.
    pub steps: Vec<Step>,
    /// How many words are not in `steps`.
    pub steps_left_out: u64,
}

/// How many packages have one word: `signed`, `published`, `git-commit`, `locked`, `none`, `contradicted`, or one of a later version.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Step {
    pub name: String,
    pub count: u64,
}

/// The name of `result`, as `verify` prints it.
pub(crate) fn word(result: VerifyResult) -> &'static str {
    match result {
        VerifyResult::Verified => "verified",
        VerifyResult::Differs => "differs",
        VerifyResult::Unconfirmed => "unconfirmed",
        VerifyResult::None => "none",
    }
}

/// How many of `all` are past the first `most`.
fn left_out(all: usize, most: usize) -> u64 {
    all.saturating_sub(most) as u64
}

fn name(text: &str) -> String {
    truncate(text, MAX_NAME).to_owned()
}

impl From<what_ran::WhatRan> for WhatRan {
    fn from(ran: what_ran::WhatRan) -> Self {
        let packages = ran.packages.into_iter().map(|one| PackageCounts {
            manager: one.manager,
            intact: one.intact,
            altered: one.altered,
            unconfirmed: one.unconfirmed,
            doubted: one.doubted,
            loose: one.loose,
        });
        let declarations = ran.declarations.into_iter().map(|one| Declared {
            tested_at: one.tested_at,
            file: one.file,
        });
        WhatRan {
            commit: ran.commit,
            not_the_commits: ran.not_the_commits,
            no_answer: ran.no_answer.map(str::to_owned),
            project: ran.project,
            files: ran.files,
            test_files: ran.test_files,
            packages: packages.collect(),
            unneeded: ran.unneeded,
            changed: ran.changed.map(|changed| Changes {
                created: changed.created,
                modified: changed.modified,
                deleted: changed.deleted,
                is_whole: changed.is_whole,
            }),
            declarations: declarations.collect(),
            declarations_cut: ran.declarations_cut,
        }
    }
}

impl From<run_data::Answers> for Answers {
    fn from(answers: run_data::Answers) -> Self {
        Answers {
            standing: answers.standing.map(Answer::from),
            count: answers.count,
        }
    }
}

impl From<Verification> for Answer {
    fn from(one: Verification) -> Self {
        let outside = one.outside_lockfile.values();
        Answer {
            result: word(one.result).to_owned(),
            refusal: one
                .refusal
                .map(|why| truncate(&why, MAX_SENTENCE).to_owned()),
            at: name(&one.at),
            by: name(&one.by),
            offline: one.offline,
            offline_because: one.offline_because.as_deref().map(name),
            commit: one.commit.as_deref().map(name),
            summary: truncate(&one.summary, MAX_SENTENCE).to_owned(),
            reasons_left_out: left_out(one.reasons.len(), MAX_REASONS),
            reasons: one
                .reasons
                .iter()
                .take(MAX_REASONS)
                .map(Reason::from)
                .collect(),
            managers_left_out: left_out(one.vouched.len(), MAX_MANAGERS),
            vouched: one.vouched.iter().take(MAX_MANAGERS).map(vouched).collect(),
            outside_lockfile: outside.fold(0, |sum, count| sum.saturating_add(*count)),
            excepted: one.excepted,
            test_files: one.test_files,
        }
    }
}

impl From<&state::VerifyReason> for Reason {
    fn from(reason: &state::VerifyReason) -> Self {
        let places = reason.at.iter().take(MAX_PLACES).map(|place| Place {
            path: name(&place.path),
            count: place.count,
        });
        Reason {
            why: name(&reason.why),
            manager: reason.manager.as_deref().map(name),
            count: reason.count,
            places: places.collect(),
            places_left_out: left_out(reason.at.len(), MAX_PLACES),
        }
    }
}

fn vouched((manager, words): (&String, &BTreeMap<String, u64>)) -> Vouched {
    let known = WORDS.iter().filter_map(|word| words.get_key_value(*word));
    let others = words.iter().filter(|(word, _)| !WORDS.contains(&&word[..]));
    let all: Vec<_> = known
        .chain(others)
        .filter(|(_, count)| **count > 0)
        .collect();
    Vouched {
        manager: name(manager),
        steps_left_out: left_out(all.len(), MAX_WORDS),
        steps: all
            .into_iter()
            .take(MAX_WORDS)
            .map(|(word, count)| Step {
                name: name(word),
                count: *count,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answer(change: impl FnOnce(&mut serde_json::Value)) -> Answer {
        let mut one = json!({
            "formatVersion": 1, "run": "ref:folder:a", "localName": "r1-0-x", "at": "2026-12-27T00:00:00Z", "by": "0.3.0",
            "offline": true, "offlineBecause": "policy", "commit": "2d00fbf", "ownCommit": true, "result": "differs", "summary": "differs: x.",
            "reasons": [{"why": "tracked-differ", "count": 2, "in": [{"path": "src", "count": 2}]}],
            "vouched": {"npm": {"locked": 25, "signed": 117, "none": 0, "contradicted": 1}},
            "outsideLockfile": {"npm": 3, "cargo": 1}, "excepted": 2, "testFiles": 1,
        });
        change(&mut one);
        Answer::from(serde_json::from_value::<Verification>(one).unwrap())
    }

    #[test]
    fn an_answer_arrives_with_the_worst_first() {
        let one = answer(|_| {});
        assert_eq!(
            (&one.result[..], one.offline_because.as_deref()),
            ("differs", Some("policy"))
        );
        assert_eq!(
            (one.outside_lockfile, one.excepted, one.test_files),
            (4, 2, 1)
        );
        assert_eq!(
            one.reasons[0].places,
            [Place {
                path: "src".into(),
                count: 2
            }]
        );
        let steps: Vec<_> = one.vouched[0]
            .steps
            .iter()
            .map(|s| (&s.name[..], s.count))
            .collect();
        assert_eq!(
            steps,
            [("contradicted", 1), ("signed", 117), ("locked", 25)]
        );
        assert_eq!(
            (
                one.reasons_left_out,
                one.managers_left_out,
                one.vouched[0].steps_left_out
            ),
            (0, 0, 0)
        );
    }

    /// Class: a line with more than `verify` writes. What is left out is counted, and what contradicts is never among it.
    #[test]
    fn a_line_over_each_bound_is_cut_and_says_what_is_left_out() {
        let one = answer(|e| {
            // One more than each bound, and only one text that is long: a clone of a value clones its texts.
            let places = vec![json!({"path": "src", "count": 1}); MAX_PLACES + 1];
            e["reasons"] = json!(vec![json!({"why": "later", "count": 1}); MAX_REASONS + 1]);
            e["reasons"][0] = json!({"why": "x".repeat(MAX_NAME + 1), "count": 1, "in": places});
            let mut words: BTreeMap<String, u64> =
                (0..MAX_WORDS).map(|n| (format!("a{n}"), 1)).collect();
            words.insert("contradicted".into(), 1);
            let managers = (0..=MAX_MANAGERS).map(|n| (format!("m{n}"), &words));
            e["vouched"] = json!(managers.collect::<BTreeMap<_, _>>());
            e["outsideLockfile"] = json!({"a": u64::MAX, "b": 1});
            e["summary"] = json!("x".repeat(MAX_SENTENCE + 1));
        });
        assert_eq!((one.reasons.len(), one.reasons_left_out), (20, 1));
        let first = &one.reasons[0];
        assert_eq!((first.places.len(), first.places_left_out), (10, 1));
        assert_eq!((one.vouched.len(), one.managers_left_out), (8, 1));
        let steps = &one.vouched[0];
        assert_eq!((steps.steps.len(), steps.steps_left_out), (8, 1));
        assert_eq!(steps.steps[0].name, "contradicted");
        assert_eq!((one.summary.len(), first.why.len()), (4096, 1024));
        assert_eq!(one.outside_lockfile, u64::MAX);
    }

    /// A word of a later version is no answer, and has no refusal either.
    #[test]
    fn a_result_of_a_later_version_is_none() {
        let one = answer(|e| e["result"] = json!("attested"));
        assert_eq!((&one.result[..], one.refusal), ("none", None));
    }
}
