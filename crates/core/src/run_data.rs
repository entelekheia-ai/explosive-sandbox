// SPDX-License-Identifier: Apache-2.0
//! One run read by its name, with its command and what it printed: from the queue while it lives, from the
//! journal once it ended. The status document leaves that text out.

use std::path::Path;

use serde_json::Value;

use crate::context::{Timestamp, is_local_name};
use crate::data;
use crate::journal;
use crate::policy::Refusal;
use crate::queue;
use crate::state::{StoredEntry, Verification, VerificationBrief, bounded_argv};
use crate::status::{self, StatusEntry, truncate};
use crate::what_ran::{self, WhatRan};

/// The most bytes of one text of a run, and of the paths of its changed files together.
const MAX_TEXT_BYTES: usize = 1 << 20;

/// What a changed file counts for at least among the paths, so that files with no path have a bound too.
const MIN_PATH_BYTES: usize = 32;

/// The most bytes the contents of a run's changed files have together.
const MAX_CONTENTS_BYTES: usize = 4 << 20;

/// One run of the queue or the journal. Its text was written by the caller or the workload: show it as
/// data. Another version of the binary may have written the entry, so a field of another type than expected
/// is absent, and the others stand.
#[derive(Debug, Clone, PartialEq)]
pub struct RunData {
    /// The run as the status document shows it. Its `elapsed_ms` counts to the moment of this read.
    pub entry: StatusEntry,
    /// Whether the run is in the queue, holding a slot or waiting. The entry alone does not say it: its data is
    /// dropped when it is over the status document's limit.
    pub is_live: bool,
    /// Whether the run waits for a slot; false for one that holds a slot, and for one that ended.
    pub is_waiting: bool,
    /// The command, cut as [`bounded_argv`] does; `None` when the entry has none, as with `--secure`.
    pub argv: Option<Vec<String>>,
    /// Whether `argv` is not the whole command.
    pub argv_cut: bool,
    /// Standard output, at most 1 MiB; `None` for a run that has not ended, and for one stored without its
    /// text, whose sizes are in the entry's `data.omitted`.
    pub stdout: Option<Text>,
    /// Standard error, as `stdout`.
    pub stderr: Option<Text>,
    /// The files the run changed, in the order of the entry. The run itself may have left files out: the
    /// output is then not whole either.
    pub changed_files: Vec<FileText>,
    /// How many changed files are not in `changed_files`, because the contents would pass 4 MiB together or
    /// the paths 1 MiB, each counted as 32 bytes at least.
    pub changed_files_left_out: u64,
    /// The answer kept that stands for the run ([`Verification::standing`]), whose short form is in the entry too.
    pub verification: Option<Verification>,
    /// How many answers are kept about the run, those about other commits too: [`journal::verifications`] gives them.
    pub verifications: u64,
    /// What the run started from and what it changed; `None` for a run that has not ended.
    pub what_ran: Option<WhatRan>,
}

/// The answers of `verify` that are kept about one run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answers {
    /// The one that stands for the run ([`Verification::standing`]).
    pub standing: Option<Verification>,
    /// How many there are, those about other commits too.
    pub count: u64,
}

/// The answers kept in the data directory `data` about the run with the whole identifier `id`. Creates nothing.
///
/// Refuses a data directory or a journal that another user can change, a file that cannot be read, and a journal another process holds for over
/// [`journal::LOCK_WAIT`].
pub fn answers(data: &Path, id: &str) -> Result<Answers, Refusal> {
    data::check_private(&data::canonical(data))?;
    let all = journal::verifications(data, &[id]).map_err(status::no_journal)?;
    let all: Vec<_> = all.into_values().flatten().collect();
    Ok(Answers {
        standing: Verification::standing(&all).cloned(),
        count: all.len() as u64,
    })
}

/// A text a run printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    /// The text, from its start.
    pub text: String,
    /// Whether nothing is missing: not cut here, and the run's output did not pass its cap.
    pub whole: bool,
}

/// A file a run changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
    /// The path, relative to the run's working copy.
    pub path: Option<String>,
    /// The new content, from its start; `None` for a binary file.
    pub content: Option<String>,
    /// Whether the content is not cut, neither here nor by the run's output cap.
    pub whole: bool,
}

/// The run of the data directory `data` whose local name is `local_name`: a holder or a waiter of the queue,
/// else its line in the journal, else `None`. Creates nothing in a directory that has no queue and no
/// journal.
///
/// A run lets go of its slot just before its line is written, so for that moment it is in neither, and this
/// gives `None`: a caller that saw the run in the queue asks again.
///
/// Refuses a `local_name` that is not the name of a run before it reads anything, a data directory, a queue or a journal that
/// another user can change, a file that cannot be read, and a journal another process holds for over
/// [`journal::LOCK_WAIT`].
pub fn read(data: &Path, local_name: &str) -> Result<Option<RunData>, Refusal> {
    if !is_local_name(local_name) {
        return Err(Refusal::unkeyed("this is not the name of a run"));
    }
    data::check_private(&data::canonical(data))?;
    let named =
        |e: &StoredEntry| e.data.get("localName").and_then(Value::as_str) == Some(local_name);
    // The queue first: a run that ends between the two reads is then found in one of them.
    let queue_dir = data::queue_dir(data);
    let queue = queue::snapshot(&queue_dir).map_err(status::no_queue)?;
    if let Some(entry) = queue.holders.into_iter().flatten().find(named) {
        let usage = queue::usage(&queue_dir, &entry, &Timestamp::now());
        let mut run = live_run(entry, false);
        run.entry.usage = usage;
        return Ok(Some(run));
    }
    if let Some(entry) = queue.waiters.into_iter().find(named) {
        return Ok(Some(live_run(entry, true)));
    }
    let ended = journal::find(data, local_name).map_err(status::no_journal)?;
    let Some(ended) = ended else {
        return Ok(None);
    };
    let Answers { standing, count } = answers(data, &ended.id).unwrap_or_default();
    let what_ran = what_ran::of(data, &ended);
    let mut run = ended_run(ended);
    run.entry.verification = standing.as_ref().map(VerificationBrief::from);
    run.verification = standing;
    run.verifications = count;
    run.what_ran = Some(what_ran);
    Ok(Some(run))
}

fn live_run(entry: StoredEntry, is_waiting: bool) -> RunData {
    let (argv, argv_cut) = command(&entry.data);
    RunData {
        entry: status::queued(Some(entry), &Timestamp::now(), status::Reader::Person),
        is_live: true,
        is_waiting,
        argv,
        argv_cut,
        stdout: None,
        stderr: None,
        changed_files: Vec::new(),
        changed_files_left_out: 0,
        verification: None,
        verifications: 0,
        what_ran: None,
    }
}

fn ended_run(entry: StoredEntry) -> RunData {
    let (argv, argv_cut) = command(&entry.data);
    let stored = entry.data.get("omitted").is_none_or(Value::is_null);
    let verdict = entry.data.get("verdict").filter(|_| stored);
    // Anything but a `false` leaves in doubt whether the output is whole.
    let whole = |of: &Value| of.get("truncated") == Some(&Value::Bool(false));
    // What was cut is named since 0.3.0; before, one word stood for all of it.
    let is_whole = |verdict: &Value, name: &str| match verdict.get("cut").and_then(Value::as_array)
    {
        Some(cut) => !cut.is_empty() && cut.iter().all(|one| one.is_string() && one != name),
        None => whole(verdict),
    };
    let printed = |name: &str| {
        let verdict = verdict?;
        let (text, cut) = shortened(verdict.get(name)?.as_str()?);
        Some(Text {
            text,
            whole: is_whole(verdict, name) && !cut,
        })
    };
    let mut changed_files = Vec::new();
    let mut left_out = 0;
    let (mut contents, mut paths) = (0, 0);
    let files = verdict.and_then(|v| v.get("changedFiles")?.as_array());
    for file in files.into_iter().flatten() {
        let path = file.get("path").and_then(Value::as_str);
        let content = file.get("content").and_then(Value::as_str).map(shortened);
        let with_path = paths + path.map_or(0, str::len).max(MIN_PATH_BYTES);
        let with_content = contents + content.as_ref().map_or(0, |(text, _)| text.len());
        if with_path > MAX_TEXT_BYTES || with_content > MAX_CONTENTS_BYTES {
            left_out += 1;
            continue;
        }
        (paths, contents) = (with_path, with_content);
        let (content, cut) = content.unzip();
        changed_files.push(FileText {
            path: path.map(str::to_owned),
            content,
            whole: whole(file) && cut != Some(true),
        });
    }
    let (stdout, stderr) = (printed("stdout"), printed("stderr"));
    RunData {
        entry: status::ended(entry, &Timestamp::now()),
        is_live: false,
        is_waiting: false,
        argv,
        argv_cut,
        stdout,
        stderr,
        changed_files,
        changed_files_left_out: left_out,
        verification: None,
        verifications: 0,
        what_ran: None,
    }
}

/// The command in an entry's `data`, bounded, and whether it is not whole. `None` when any item is not text,
/// since without that item it would be another command.
fn command(data: &Value) -> (Option<Vec<String>>, bool) {
    let argv = || -> Option<Vec<&str>> {
        data.get("argv")?
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect()
    };
    let Some((argv, cut)) = argv().map(|argv| bounded_argv(&argv)) else {
        return (None, false);
    };
    (
        Some(argv),
        cut || data.get("argvCut") == Some(&Value::Bool(true)),
    )
}

/// `text` cut to [`MAX_TEXT_BYTES`] at a character, and whether it was.
fn shortened(text: &str) -> (String, bool) {
    let kept = truncate(text, MAX_TEXT_BYTES);
    (kept.to_owned(), kept.len() < text.len())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use crate::context::RunContext;
    use crate::policy::Policy;
    use crate::queue::{Queue, Slot};
    use crate::state::{Entry, QueueEntry};

    const NAME: &str = "r4242-7-20261210T140311123456789Z";

    fn data() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("data")).unwrap();
        let policy = serde_json::to_string(&Policy::default()).unwrap();
        std::fs::write(data::policy_path(&data), policy).unwrap();
        (t, data)
    }

    fn fixture(name: &str) -> Value {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/run-state");
        serde_json::from_str(&std::fs::read_to_string(dir.join(name)).unwrap()).unwrap()
    }

    /// The entry of a run that ended, named [`NAME`], after `change`.
    fn line(change: impl FnOnce(&mut Value)) -> Value {
        let mut line = fixture("journal-ok.json");
        line["data"]["localName"] = json!(NAME);
        change(&mut line["data"]);
        line
    }

    fn write_journal(data: &Path, file: &str, lines: &[Value]) {
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(data.join("journal").join(file), text).unwrap();
        std::fs::write(data.join("journal/journal.lock"), "").unwrap();
    }

    /// The run [`NAME`] of a journal that holds only it.
    fn ended(change: impl FnOnce(&mut Value)) -> RunData {
        let (_t, data) = data();
        write_journal(&data, "runs.jsonl", &[line(change)]);
        read(&data, NAME).unwrap().expect("a run")
    }

    /// Class: answers that say nothing of the run, about another commit or another run. They are counted or not there, and none stands.
    #[test]
    fn an_answer_about_another_commit_is_counted_and_stands_for_nothing() {
        let (_t, data) = data();
        let line = line(|_| {});
        let id = line["id"].as_str().unwrap().to_owned();
        write_journal(&data, "runs.jsonl", &[line]);
        let answer = |run: &str, own: bool| {
            json!({"formatVersion": 1, "run": run, "localName": NAME, "at": "2026-12-10T14:05:00Z", "by": "0.3.0",
                "offline": false, "commit": "c", "ownCommit": own, "result": "verified"})
        };
        let all = [answer(&id, false), answer("ref:folder:other", true)];
        write_journal(&data, "verifications.jsonl", &all);
        let run = read(&data, NAME).unwrap().unwrap();
        assert_eq!(
            (run.verification, run.entry.verification, run.verifications),
            (None, None, 1)
        );
        let one = answers(&data, &id).unwrap();
        assert_eq!((one.standing, one.count), (None, 1));
        write_journal(
            &data,
            "verifications.jsonl",
            &[answer(&id, true), answer(&id, false)],
        );
        let one = answers(&data, &id).unwrap();
        assert_eq!(
            (one.standing.map(|v| v.own_commit), one.count),
            (Some(true), 2)
        );
    }

    fn hold(data: &Path) -> Slot {
        let run = RunContext::mint(Entry::Cli, None, false);
        let entry = QueueEntry::waiting(&run, crate::spec::BackendId::AppleContainer, 1);
        let queue = Queue::new(
            data::queue_dir(data),
            &crate::policy::Policy::default().queue,
            || None,
        );
        queue.acquire(&entry, None).unwrap().0
    }

    /// `entry` without what is counted to the moment it was read.
    fn timeless(entry: &StatusEntry) -> StatusEntry {
        StatusEntry {
            elapsed_ms: None,
            ..entry.clone()
        }
    }

    #[test]
    fn a_holder_and_a_waiter_are_found_with_their_command() {
        let (_t, data) = data();
        let _slot = hold(&data);
        let mut entry = fixture("queue-holder-started.json");
        entry["data"]["localName"] = json!(NAME);
        std::fs::write(data.join("queue/slot-0"), entry.to_string()).unwrap();
        let held = read(&data, NAME).unwrap().unwrap();
        assert_eq!(held.argv, Some(vec!["cargo".into(), "test".into()]));
        assert!(!held.argv_cut);
        assert_eq!((&held.stdout, &held.stderr), (&None, &None));
        assert_eq!(
            (held.changed_files.len(), held.changed_files_left_out),
            (0, 0)
        );
        let status = status::read_for(status::Reader::Person, &data, 0, || None).unwrap();
        assert_eq!(timeless(&held.entry), timeless(&status.holders[0]));
        // Another reader has nothing of the command.
        let others = status::read(&data, 0).unwrap();
        assert!(!serde_json::to_string(&others).unwrap().contains("cargo\""));

        let mut entry = fixture("queue-waiter-cut-command.json");
        let live = format!("r{}-0-20261210T140311123456789Z", std::process::id());
        entry["data"]["localName"] = json!(live);
        let file = data.join(format!("queue/waiting/{live}.json"));
        std::fs::write(&file, entry.to_string()).unwrap();
        // As the run that waits does.
        let lock = std::fs::File::open(&file).unwrap();
        lock.lock().unwrap();
        let waiting = read(&data, &live).unwrap().unwrap();
        assert_eq!(waiting.argv.unwrap().len(), 3);
        assert!(waiting.argv_cut, "the entry says that it is cut");
        assert!(held.is_live && waiting.is_live);
        assert!(!held.is_waiting && waiting.is_waiting);
    }

    /// The entry 0.2.0 writes has no command, no timeout and no start.
    #[test]
    fn a_live_run_of_0_2_0_is_found_without_a_command() {
        let (_t, data) = data();
        let _slot = hold(&data);
        let entry = fixture("queue-holder.json");
        std::fs::write(data.join("queue/slot-0"), entry.to_string()).unwrap();
        let name = entry["data"]["localName"].as_str().unwrap();
        let run = read(&data, name).unwrap().unwrap();
        assert_eq!((run.argv, run.argv_cut), (None, false));
        assert_eq!(serde_json::to_value(run.entry.envelope).unwrap(), entry);
    }

    #[test]
    fn a_run_that_ended_is_found_in_either_file_and_one_that_is_in_none_is_not() {
        let (_t, data) = data();
        assert_eq!(read(&data, NAME), Ok(None), "an empty journal");
        let other = |n: u32| {
            line(|d| {
                d["localName"] = json!(format!("r1-{n}-20261210T140311123456789Z"));
                // A line is the run's by its field, whatever its text says.
                d["argv"] = json!(["echo", NAME, format!("\"localName\":\"{NAME}\"")]);
            })
        };
        write_journal(&data, "runs.1.jsonl", &[other(0), other(1)]);
        write_journal(&data, "runs.jsonl", &[other(2), other(3)]);
        assert_eq!(read(&data, NAME), Ok(None));
        let wanted = line(|d| d["argv"] = json!(["wanted"]));
        for file in ["runs.jsonl", "runs.1.jsonl"] {
            write_journal(&data, "runs.1.jsonl", &[other(0), other(1)]);
            write_journal(&data, "runs.jsonl", &[other(2), other(3)]);
            write_journal(&data, file, &[other(4), wanted.clone(), other(5)]);
            let run = read(&data, NAME).unwrap().expect(file);
            assert_eq!(run.argv, Some(vec!["wanted".into()]), "{file}");
        }
        // Lines that are no entry, a cut last one included, are passed over.
        let text =
            format!("not json\n{{\"data\":7}}\n\n{wanted}\n{{\"data\":{{\"localName\":\"{NAME}\"");
        std::fs::write(data.join("journal/runs.jsonl"), text).unwrap();
        assert!(read(&data, NAME).unwrap().is_some());
    }

    /// Between letting go of its slot and being recorded a run is in neither; before that the queue has it,
    /// though the journal may have it too.
    #[test]
    fn a_run_in_both_is_the_one_in_the_queue() {
        let (_t, data) = data();
        let _slot = hold(&data);
        let mut entry = fixture("queue-holder-started.json");
        entry["data"]["localName"] = json!(NAME);
        std::fs::write(data.join("queue/slot-0"), entry.to_string()).unwrap();
        write_journal(&data, "runs.jsonl", &[line(|_| {})]);
        assert_eq!(read(&data, NAME).unwrap().unwrap().stdout, None);
    }

    #[test]
    fn a_run_that_ended_has_the_entry_of_the_status_and_its_output_beside_it() {
        let (_t, data) = data();
        let line = line(|d| {
            d["verdict"]["stdout"] = json!("SECRET out");
            d["verdict"]["stderr"] = json!("SECRET err");
            d["verdict"]["changedFiles"] = json!([
                {"path": "SECRET-a", "content": "SECRET", "truncated": false},
                {"path": "b", "content": null, "truncated": false},
                {"path": "c", "content": "SEC", "truncated": true},
            ]);
        });
        write_journal(&data, "runs.jsonl", std::slice::from_ref(&line));
        let run = read(&data, NAME).unwrap().unwrap();
        let status = status::read(&data, 1).unwrap();
        assert_eq!(timeless(&run.entry), timeless(&status.recent[0]));
        assert!(
            !serde_json::to_string(&run.entry)
                .unwrap()
                .contains("SECRET")
        );
        assert!(!run.entry.clipped);
        assert_eq!(run.entry.omitted.unwrap().changed_files, 3);
        let whole = |text: &str| {
            Some(Text {
                text: text.into(),
                whole: true,
            })
        };
        assert_eq!(
            (run.stdout, run.stderr),
            (whole("SECRET out"), whole("SECRET err"))
        );
        let file = |path: &str, content: Option<&str>, whole| FileText {
            path: Some(path.into()),
            content: content.map(str::to_owned),
            whole,
        };
        assert_eq!(
            run.changed_files,
            [
                file("SECRET-a", Some("SECRET"), true),
                file("b", None, true),
                file("c", Some("SEC"), false),
            ]
        );
        assert_eq!(run.changed_files_left_out, 0);
    }

    /// Class: a text at the bound, one byte past it, with a character across it, and one the run had cut.
    #[test]
    fn a_text_is_cut_at_1_mib_and_says_so() {
        let max = MAX_TEXT_BYTES;
        for (text, truncated, len, whole) in [
            ("a".repeat(max), false, max, true),
            ("a".repeat(max + 1), false, max, false),
            ("é".repeat(max), false, max, false),
            (format!("a{}", "é".repeat(max)), false, max - 1, false),
            (format!("a{}", "𝄞".repeat(max)), false, max - 3, false),
            ("\0".repeat(max), false, max, true),
            (String::new(), false, 0, true),
            ("a".into(), true, 1, false),
        ] {
            let run = ended(|d| {
                let v = &mut d["verdict"];
                (v["stdout"], v["stderr"]) = (json!(text), json!(text));
                v["truncated"] = json!(truncated);
                v["changedFiles"] = json!([{"path": "a", "content": text, "truncated": truncated}]);
            });
            let file = &run.changed_files[0];
            for (got, says) in [
                (
                    &run.stdout.as_ref().unwrap().text,
                    run.stdout.as_ref().unwrap().whole,
                ),
                (
                    &run.stderr.as_ref().unwrap().text,
                    run.stderr.as_ref().unwrap().whole,
                ),
                (file.content.as_ref().unwrap(), file.whole),
            ] {
                assert_eq!((got.len(), says), (len, whole));
                assert!(text.starts_with(got.as_str()));
            }
        }
    }

    #[test]
    fn the_contents_of_the_files_are_4_mib_together_and_the_rest_is_counted() {
        let of = |path: String, bytes: usize| json!({"path": path, "content": "a".repeat(bytes), "truncated": false});
        let mut files: Vec<Value> = (0..3).map(|i| of(i.to_string(), 2 << 20)).collect();
        files.push(of("almost".into(), MAX_TEXT_BYTES - 1));
        files.push(of("over by one".into(), 2));
        files.push(of("the last byte".into(), 1));
        files.push(json!({"path": "binary", "content": null, "truncated": false}));
        files.push(of("nothing left".into(), 1));
        let run = ended(|d| d["verdict"]["changedFiles"] = json!(files));
        let paths: Vec<_> = run
            .changed_files
            .iter()
            .map(|f| f.path.as_deref().unwrap())
            .collect();
        assert_eq!(paths, ["0", "1", "2", "almost", "the last byte", "binary"]);
        assert_eq!(run.changed_files_left_out, 2);
        let content = |f: &FileText| f.content.as_ref().map_or(0, String::len);
        assert_eq!(
            run.changed_files.iter().map(content).sum::<usize>(),
            MAX_CONTENTS_BYTES
        );
        assert!(!run.changed_files[0].whole && run.changed_files[3].whole);

        // Files with nothing in them are bounded by their paths.
        let long = json!({"path": "p".repeat(1000), "content": "", "truncated": false});
        let run = ended(|d| d["verdict"]["changedFiles"] = json!(vec![long; 2000]));
        assert_eq!(run.changed_files.len(), MAX_TEXT_BYTES / 1000);
        assert_eq!(
            run.changed_files.len() as u64 + run.changed_files_left_out,
            2000
        );
        let run = ended(|d| d["verdict"]["changedFiles"] = json!(vec![json!({}); 40_000]));
        assert_eq!(run.changed_files.len(), MAX_TEXT_BYTES / MIN_PATH_BYTES);
        assert_eq!(run.changed_files_left_out, 40_000 - 32_768);
    }

    /// Nothing was printed and nothing was stored are not the same.
    #[test]
    fn a_secure_run_has_sizes_and_no_text() {
        let (_t, data) = data();
        let mut line = fixture("journal-secure.json");
        line["data"]["localName"] = json!(NAME);
        write_journal(&data, "runs.jsonl", std::slice::from_ref(&line));
        let run = read(&data, NAME).unwrap().unwrap();
        assert_eq!((run.argv, run.argv_cut), (None, false));
        assert_eq!((run.stdout, run.stderr), (None, None));
        assert!(run.changed_files.is_empty());
        let shown = run.entry.envelope.unwrap().data;
        assert_eq!(shown["omitted"], line["data"]["omitted"]);
    }

    #[test]
    fn the_command_of_an_ended_run_is_bounded_as_that_of_a_live_one() {
        let long = vec!["é".repeat(10_000)];
        let run = ended(|d| d["argv"] = json!(long));
        assert_eq!((run.argv, run.argv_cut), {
            let (argv, cut) = bounded_argv(&long);
            (Some(argv), cut)
        });
        assert!(run.argv_cut);
    }

    /// Class: a field missing or of another type. It is absent and the others stand.
    #[test]
    fn a_field_of_another_type_is_absent_and_alone() {
        let full = |d: &mut Value| {
            d["argv"] = json!(["sh"]);
            d["verdict"]["stdout"] = json!("out");
            d["verdict"]["stderr"] = json!("err");
            d["verdict"]["changedFiles"] =
                json!([{"path": "a", "content": "x", "truncated": false}]);
        };
        let whole = ended(full);
        type Clear = fn(&mut RunData);
        let not_whole: Clear = |r| {
            r.stdout.as_mut().unwrap().whole = false;
            r.stderr.as_mut().unwrap().whole = false;
        };
        let cases: [(&str, Clear); 9] = [
            ("/argv", |r| r.argv = None),
            ("/argv/0", |r| r.argv = None),
            ("/verdict/stdout", |r| r.stdout = None),
            ("/verdict/stderr", |r| r.stderr = None),
            ("/verdict/truncated", not_whole),
            ("/verdict/changedFiles", |r| r.changed_files.clear()),
            ("/verdict/changedFiles/0/path", |r| {
                r.changed_files[0].path = None
            }),
            ("/verdict/changedFiles/0/content", |r| {
                r.changed_files[0].content = None
            }),
            ("/verdict/changedFiles/0/truncated", |r| {
                r.changed_files[0].whole = false
            }),
        ];
        for (place, clear) in cases {
            for wrong in [json!(null), json!(7), json!({"x": 1})] {
                let mut got = ended(|d| {
                    full(d);
                    *d.pointer_mut(place).unwrap() = wrong.clone();
                });
                let mut expected = whole.clone();
                clear(&mut expected);
                // What the entry shows of an odd field is the status's matter.
                got.entry = expected.entry.clone();
                assert_eq!(got, expected, "{place} = {wrong}");
            }
        }
        let run = ended(|d| d["verdict"] = json!("ok"));
        assert_eq!((run.stdout, run.changed_files.len()), (None, 0));
    }

    /// The name is refused before anything is read: here nothing could be.
    #[test]
    fn what_is_not_a_runs_name_is_refused_first() {
        let (_t, data) = data();
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o770)).unwrap();
        for name in [
            "",
            "slot-0",
            "../journal/runs",
            "r1-0-../../x",
            "r1-0-20261210T140311123456789Z/x",
            "r1-0-20261210T140311123456789Z\0",
            "r1-0-20261210T140311123456789",
            "r+1-0-20261210T140311123456789Z",
        ] {
            let e = read(&data, name).unwrap_err();
            assert!(
                e.reason.contains("not the name of a run"),
                "{name:?}: {}",
                e.reason
            );
        }
        // Both forms of a name get as far as the directory, which others can change.
        for name in [NAME, "r12-189f3c6a5b7d1e00-0"] {
            assert_eq!(read(&data, name).unwrap_err().key.as_deref(), Some("setup"));
        }
    }

    #[test]
    fn a_queue_or_a_journal_others_can_change_is_refused_and_an_absent_directory_has_no_run() {
        for (part, says) in [("queue", "the queue"), ("journal", "the journal")] {
            let (_t, data) = data();
            let mode = std::fs::Permissions::from_mode(0o770);
            std::fs::set_permissions(data.join(part), mode).unwrap();
            assert!(read(&data, NAME).unwrap_err().reason.contains(says));
        }
        let t = tempfile::tempdir().unwrap();
        assert_eq!(read(&t.path().join("absent"), NAME), Ok(None));
        assert!(!t.path().join("absent").exists());
    }
}
