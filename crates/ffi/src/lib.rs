// SPDX-License-Identifier: Apache-2.0
//! The core as the macOS app calls it, through UniFFI, and the command line, which its executable is when it is started as
//! `explosive-sandbox`.
//!
//! Every function but [`is_run_name`], [`most_at_once`], [`check_certificate_texts`] and [`data_dir`] blocks: on the disk, and [`status`], [`run`] and [`answers`] on the
//! locks of the queue and the journal too, [`container_program`] on the check of a signature. The doc comments are copied into the Swift source.

mod command;
mod entry;
mod run;
mod what_ran;

use std::path::Path;

use explosive_sandbox_core::{
    admission, certificate, context, data, document, policy, program, run_data,
    status as core_status,
};

pub use entry::{Enforcement, Entry, Omitted, Usage, WaitsFor};
pub use run::{ChangedFile, Run, RunText};
pub use what_ran::{
    Answer, Answers, Changes, Declared, PackageCounts, Place, Reason, Step, Vouched, WhatRan,
};

uniffi::setup_scaffolding!();

/// Why a function returned nothing.
#[derive(Debug, Clone, PartialEq, uniffi::Error)]
pub enum CoreError {
    /// The core refused the request.
    Refused {
        /// The policy key it is about, or `policy` or `setup`; absent when it is about none.
        key: Option<String>,
        /// One sentence for a person.
        reason: String,
    },
}

impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let CoreError::Refused { reason, .. } = self;
        f.write_str(reason)
    }
}

impl std::error::Error for CoreError {}

impl From<policy::Refusal> for CoreError {
    fn from(refusal: policy::Refusal) -> Self {
        CoreError::Refused {
            key: refusal.key,
            reason: refusal.reason,
        }
    }
}

/// The queue and the last runs at one moment.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Status {
    /// The version of the status document.
    pub format_version: u32,
    /// When the state was read, RFC 3339 in UTC.
    pub taken_at: String,
    /// What the policy lets the queue admit, and how much of it is taken.
    pub budget: Budget,
    /// The machine's memory; absent when it cannot be read.
    #[uniffi(default = None)]
    pub machine: Option<Machine>,
    /// One per held slot, in slot order.
    pub holders: Vec<Entry>,
    /// The runs that wait for a slot, in no meaningful order.
    pub waiters: Vec<Entry>,
    /// The last runs that ended, newest first.
    pub recent: Vec<Entry>,
}

/// The queue's admission budget and its use.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Budget {
    /// Total memory, in MiB, that concurrent runs may hold.
    pub memory_budget_mib: u64,
    /// The most runs that can be at work at once: by the policy, the processors of the machine, and four at the most.
    pub max_concurrent: u32,
    /// Whether the policy gives no number of its own.
    #[uniffi(default = false)]
    pub automatic: bool,
    /// The memory the holders reserve, in MiB. A holder whose ceiling cannot be told counts as the whole
    /// budget, so this can be above `memory_budget_mib`.
    pub held_mib: u64,
}

/// The memory of the machine.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Machine {
    pub memory_mib: u64,
    /// What a new process could take, in MiB.
    pub available_mib: u64,
    pub pressure: Pressure,
    /// How many more runs that ask for no ceiling and no backend of their own would enter now.
    pub room_for: u32,
}

/// How short of memory macOS says that the machine is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Pressure {
    Normal,
    Warning,
    Critical,
}

/// The text of a policy file, and why it is not a valid policy.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PolicyText {
    /// The file's text, whether or not it is valid.
    pub text: String,
    /// Why the policy is refused; absent for a valid one.
    pub refusal: Option<Refusal>,
}

/// Why a policy file that was read is not a valid policy.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Refusal {
    /// The policy key it is about, or `policy`; absent when it is about none.
    pub key: Option<String>,
    /// One sentence for a person.
    pub reason: String,
}

/// `path`, refused with key `setup` when it is not absolute: a relative one is read from the working
/// directory, where another user's policy can be.
fn absolute(path: &str) -> Result<&Path, CoreError> {
    let path = Path::new(path);
    if path.is_absolute() {
        return Ok(path);
    }
    Err(CoreError::Refused {
        key: Some("setup".into()),
        reason: format!("{:?} must be an absolute path", path.display().to_string()),
    })
}

/// The path of this process's data directory, whether or not it exists. Reads the environment only, and so does
/// not block.
///
/// Refuses with key `setup` when the environment names none, or one that is not absolute or not UTF-8.
#[uniffi::export]
pub fn data_dir() -> Result<String, CoreError> {
    data::data_dir()?
        .into_os_string()
        .into_string()
        .map_err(|path| CoreError::Refused {
            key: Some("setup".into()),
            reason: format!("the data directory {} is not UTF-8", path.display()),
        })
}

/// The absolute path of `container`, looked for only where Apple's installer and Homebrew put it. Its signature is checked
/// before the first answer, and again when the file has changed.
///
/// Refuses with key `setup` when there is none, when the signature of the one found is not valid, and when that could not
/// be told. Blocks for ten seconds at most.
#[uniffi::export]
pub fn container_program() -> Result<String, CoreError> {
    let program = program::container()?;
    Ok(program
        .path
        .to_str()
        .expect("the places are UTF-8")
        .to_owned())
}

/// The status of the data directory `data_dir`, with at most `recent` runs that ended.
///
/// Refuses when `data_dir` is not absolute, when `recent` is over 250, when another user can change the data directory, the queue or the
/// journal, when the policy is missing or invalid, or when the queue or the journal cannot be read.
#[uniffi::export]
pub fn status(data_dir: String, recent: u32) -> Result<Status, CoreError> {
    // On every target this is built for, a `u32` fits; what does not is over the limit anyway.
    let recent = usize::try_from(recent).unwrap_or(usize::MAX);
    let data = absolute(&data_dir)?;
    let person = core_status::Reader::Person;
    let status = core_status::read_for(person, data, recent, explosive_sandbox::machine)?;
    let entries = |of: Vec<_>| of.into_iter().map(Entry::from).collect();
    Ok(Status {
        format_version: status.format_version,
        taken_at: status.taken_at,
        budget: Budget {
            memory_budget_mib: status.budget.memory_budget_mib,
            max_concurrent: status.budget.max_concurrent,
            automatic: status.budget.automatic,
            held_mib: status.budget.held_mib,
        },
        machine: status.machine.map(|m| Machine {
            memory_mib: m.memory_mib,
            available_mib: m.available_mib,
            pressure: match m.pressure {
                admission::Pressure::Normal => Pressure::Normal,
                admission::Pressure::Warning => Pressure::Warning,
                admission::Pressure::Critical => Pressure::Critical,
            },
            room_for: m.room_for,
        }),
        holders: entries(status.holders),
        waiters: entries(status.waiters),
        recent: entries(status.recent),
    })
}

/// The most runs that are at work at once, whatever the policy says and however large the machine is. Does not block.
#[uniffi::export]
pub fn most_at_once() -> u32 {
    admission::MOST_AT_ONCE
}

/// The run of the data directory `data_dir` named `local_name`, with its command and what it printed: a run that
/// holds a slot or waits, else one that ended and is still in the journal, else nothing.
///
/// A run that ends is for a moment in neither, after it let go of its slot and before it is recorded: ask again
/// before showing a run that was live as gone.
///
/// Refuses when `data_dir` is not absolute, when `local_name` is not the name of a run, when another user can
/// change the data directory, the queue or the journal, or when the queue or the journal cannot be read.
#[uniffi::export]
pub fn run(data_dir: String, local_name: String) -> Result<Option<Run>, CoreError> {
    Ok(run_data::read(absolute(&data_dir)?, &local_name)?.map(Run::from))
}

/// The answers of `verify` kept in the data directory `data_dir` about the run with the identifier `id`, its whole one. It reads no run: `run` gives
/// the same with one.
///
/// Refuses when `data_dir` is not absolute, when another user can change it or the journal, or when the journal cannot be read.
#[uniffi::export]
pub fn answers(data_dir: String, id: String) -> Result<Answers, CoreError> {
    Ok(run_data::answers(absolute(&data_dir)?, &id)?.into())
}

/// Refuses, saying why, what `certificate save` does not take as the two texts of a declaration: an empty one, one that is too long, and one with a
/// line break or another character that is not seen as it is. Does not block.
#[uniffi::export]
pub fn check_certificate_texts(about: String, reading: String) -> Result<(), CoreError> {
    Ok(certificate::Request { about, reading }.check()?)
}

/// Whether `name` has the form of a run's `local_name`, of this version or an older one. It does not say that
/// there is such a run. Such a name has only ASCII letters, digits and `-`. Does not block.
#[uniffi::export]
pub fn is_run_name(name: String) -> bool {
    context::is_local_name(&name)
}

/// What a run of `spec`, the JSON text of a run spec, resolves to under the policy at `policy_path`, as
/// JSON text. Starts nothing.
///
/// Refuses a `policy_path` that is not absolute, a spec that is malformed or asks for more than the policy allows, and a policy that is missing or
/// invalid, naming the policy key it is about. A run of a spec accepted here can still be refused, for its
/// data directory or because its backend is not available.
#[uniffi::export]
pub fn validate(spec: String, policy_path: String) -> Result<String, CoreError> {
    let (_, resolved) = document::validate_text(&spec, absolute(&policy_path)?)?;
    Ok(serde_json::to_string(&resolved).expect("a resolved run is always JSON"))
}

/// The policy file at `path`, to show or edit. One that is not valid is returned with its refusal.
///
/// Refuses with key `setup` when `path` is not absolute or the file does not exist, and with key `policy` when it is a link, is not
/// the user's own, can be written by others, is over 1 MiB or is not UTF-8.
#[uniffi::export]
pub fn read_policy(path: String) -> Result<PolicyText, CoreError> {
    let policy = document::read_policy(absolute(&path)?)?;
    Ok(PolicyText {
        text: policy.text,
        refusal: policy.refusal.map(|r| Refusal {
            key: r.key,
            reason: r.reason,
        }),
    })
}

/// The policy that `text` holds, as JSON text with every key: one that `text` leaves out has the value that applies
/// without it. Does not block, and touches no file.
///
/// Refuses, with key `policy`, what `write_policy` refuses in a text.
#[uniffi::export]
pub fn check_policy(text: String) -> Result<String, CoreError> {
    let policy = document::check_policy(&text)?;
    Ok(serde_json::to_string(&policy).expect("a policy is always JSON"))
}

/// Makes `text` the policy file at the absolute `path`, whole or not at all.
///
/// Refuses text that is not a valid policy, a directory others can write, a link in place of the file, and
/// a write that fails; the old file is then as it was.
#[uniffi::export]
pub fn write_policy(path: String, text: String) -> Result<(), CoreError> {
    Ok(document::write_policy(absolute(&path)?, &text)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Class: every function that takes a path. A relative one would be read from the working directory,
    /// where a policy can be planted.
    #[test]
    fn a_path_that_is_not_absolute_is_refused() {
        let spec = r#"{"argv":["true"],"files":{"a":"b"}}"#;
        for path in ["", ".", "data", "../data", "policy.json"] {
            let p = || path.to_owned();
            for (what, refused) in [
                ("status", status(p(), 1).err()),
                (
                    "run",
                    run(p(), "r1-0-20261210T140311123456789Z".into()).err(),
                ),
                ("answers", answers(p(), "ref:folder:a".into()).err()),
                ("validate", validate(spec.into(), p()).err()),
                ("read_policy", read_policy(p()).err()),
                ("write_policy", write_policy(p(), valid_policy()).err()),
            ] {
                let Some(CoreError::Refused { key, reason }) = refused else {
                    panic!("{what} accepted {path:?}");
                };
                assert_eq!(key.as_deref(), Some("setup"), "{what} {path:?}: {reason}");
                assert!(reason.contains("absolute"), "{what} {path:?}: {reason}");
            }
        }
    }

    /// Class: what a link can carry in place of a name, beside a run's name of both forms.
    #[test]
    fn only_the_name_of_a_run_is_one() {
        let run = explosive_sandbox_core::context::RunContext::mint(
            explosive_sandbox_core::state::Entry::Cli,
            None,
            false,
        );
        for name in [run.local_name.as_str(), "r4242-18a3f-7"] {
            assert!(is_run_name(name.into()), "{name}");
        }
        let name = "r4242-0-20261210T140311123456789Z";
        assert!(is_run_name(name.into()));
        for part in [
            "/", "?", "#", "%", "@", ":", ".", " ", "\n", "\0", "/..", "\u{301}",
        ] {
            for bad in [format!("{name}{part}"), format!("{part}{name}")] {
                assert!(!is_run_name(bad.clone()), "{bad:?}");
            }
        }
        for bad in [
            "",
            "r",
            "r1",
            "slot-0",
            "..",
            "r+1-0-20261210T140311123456789Z",
        ] {
            assert!(!is_run_name(bad.into()), "{bad:?}");
        }
    }

    #[test]
    fn a_checked_policy_has_the_keys_its_text_leaves_out() {
        let mut policy: serde_json::Value = serde_json::from_str(&valid_policy()).unwrap();
        policy.as_object_mut().unwrap().remove("diskMiB");
        let checked = check_policy(policy.to_string()).unwrap();
        let checked: serde_json::Value = serde_json::from_str(&checked).unwrap();
        assert_eq!(checked["diskMiB"]["max"], 8192);

        policy["memoryMiB"]["default"] = 4096.into();
        let Err(CoreError::Refused { key, reason }) = check_policy(policy.to_string()) else {
            panic!("a default over its max was accepted");
        };
        assert_eq!(key.as_deref(), Some("policy"));
        assert!(reason.contains("memoryMiB"), "{reason}");
    }

    fn valid_policy() -> String {
        serde_json::to_string(&policy::Policy::default()).unwrap()
    }
}
