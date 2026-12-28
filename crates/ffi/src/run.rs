// SPDX-License-Identifier: Apache-2.0
//! One run with its command and what it printed, as the app gets it.

use explosive_sandbox_core::run_data::{self, FileText, RunData, Text};

use crate::entry::Entry;
use crate::what_ran::{Answers, WhatRan};

/// One run of the queue or the journal, with the text the status leaves out. That text was written by the
/// caller or the workload: show it as plain text.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Run {
    /// The run as the status gives it.
    pub entry: Entry,
    /// Whether the run is in the queue, holding a slot or waiting, and not ended.
    pub is_live: bool,
    /// Whether the run waits for a slot; false for one that holds a slot, and for one that ended.
    pub is_waiting: bool,
    /// The command, cut to 8 KiB. Absent when it was not stored, as for a run with `--secure`, or an older
    /// version wrote the entry. The `argv` of `entry` can be shorter: show this one.
    pub argv: Option<Vec<String>>,
    /// Whether `argv` is not the whole command.
    pub argv_cut: bool,
    /// Standard output. Absent for a run that has not ended, and for one recorded with `--secure`, whose
    /// sizes are in `never_stored` of `entry`.
    pub stdout: Option<RunText>,
    /// Standard error, as `stdout`.
    pub stderr: Option<RunText>,
    /// The files the run changed. When `stdout` is not whole the run may have left some out.
    pub changed_files: Vec<ChangedFile>,
    /// How many changed files of the entry are not in `changed_files`, for their size.
    pub changed_files_left_out: u64,
    /// What it started from and what it changed; absent for a run that has not ended.
    #[uniffi(default = None)]
    pub what_ran: Option<WhatRan>,
    /// What `verify` answered about it; absent for a run that has not ended. `answers` gives it again.
    #[uniffi(default = None)]
    pub answers: Option<Answers>,
}

/// A text a run printed, at most 1 MiB.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RunText {
    /// The text, from its start.
    pub text: String,
    /// Whether nothing is known to be missing. The run has one mark for all its output, so a cut in one text
    /// makes the other not whole too.
    pub whole: bool,
}

/// A file a run changed.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ChangedFile {
    /// The path, relative to the run's working copy.
    pub path: Option<String>,
    /// The new content, at most 1 MiB; absent for a binary file.
    pub content: Option<String>,
    /// Whether the content is not cut.
    pub whole: bool,
}

impl From<RunData> for Run {
    fn from(run: RunData) -> Self {
        let answers = run_data::Answers {
            standing: run.verification,
            count: run.verifications,
        };
        Run {
            entry: run.entry.into(),
            is_live: run.is_live,
            is_waiting: run.is_waiting,
            argv: run.argv,
            argv_cut: run.argv_cut,
            stdout: run.stdout.map(RunText::from),
            stderr: run.stderr.map(RunText::from),
            changed_files: run
                .changed_files
                .into_iter()
                .map(ChangedFile::from)
                .collect(),
            changed_files_left_out: run.changed_files_left_out,
            what_ran: run.what_ran.map(WhatRan::from),
            answers: (!run.is_live).then(|| answers.into()),
        }
    }
}

impl From<Text> for RunText {
    fn from(Text { text, whole }: Text) -> Self {
        RunText { text, whole }
    }
}

impl From<FileText> for ChangedFile {
    fn from(file: FileText) -> Self {
        let FileText {
            path,
            content,
            whole,
        } = file;
        ChangedFile {
            path,
            content,
            whole,
        }
    }
}
