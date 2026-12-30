// SPDX-License-Identifier: Apache-2.0
//! What a run started from and what it changed, as its line of the journal has it, for a reader that shows it. Nothing is compared
//! here: whether it is the commit's is the answer of `verify`.

use std::os::fd::OwnedFd;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::certificate::{self, Declaration};
use crate::data;
use crate::queue;
use crate::state::{FORMAT_VERSION, MAX_MANAGERS, StoredEntry, is_short_word};

/// The most records of declarations that are looked through for one run.
const MAX_RECORDS: usize = 10_000;
/// The most bytes of the kept answer in a record that is read.
const MAX_ANSWER: u64 = 16 << 20;

/// What a run that ended started from, and what it did to the files. A count of another type than expected is zero.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WhatRan {
    /// The full name of the commit the project was at; `None` when none is known.
    pub commit: Option<String>,
    /// How many files and folders the record has that are not as the commit has them: changed, added or missing, a folder that is listed
    /// as one counted once. Packages, test files and files that are let through are not in it. `None` with no commit, and
    /// when the record has a form that is not known here.
    pub not_the_commits: Option<u64>,
    /// Why `verify` cannot compare the run with a commit of its own, a sentence for a person with no text of the project; `None` when it can be asked.
    pub no_answer: Option<&'static str>,
    /// The folder that ran, as the spec named it.
    pub project: Option<String>,
    /// How many files and links there were; `None` when they were not counted.
    pub files: Option<u64>,
    /// How many of `files` are test files of the spec.
    pub test_files: u64,
    /// The installed packages by their manager, for the first [`MAX_MANAGERS`] with a [short](is_short_word) name.
    pub packages: Vec<PackageCounts>,
    /// How many folders beside the packages were left out of what the run had, since a build does not need them, whichever the manager. No answer
    /// of `verify` says anything of them.
    pub unneeded: u64,
    /// What the run did to the files; `None` when no command ran, or it is not known.
    pub changed: Option<Changes>,
    /// The declarations of the run whose record is on this machine, by their file's name.
    pub declarations: Vec<Declared>,
    /// Whether there are more records on this machine than are looked through, so that `declarations` can lack some.
    pub declarations_cut: bool,
}

/// How the installed packages of one manager compared, as the run started, with what the manager keeps on this machine. The counts are those of
/// [`PackagesFound`](crate::state::PackagesFound).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackageCounts {
    pub manager: String,
    pub intact: u64,
    pub altered: u64,
    pub unconfirmed: u64,
    pub doubted: u64,
    pub loose: u64,
}

/// How many files and links a run changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changes {
    pub created: u64,
    pub modified: u64,
    pub deleted: u64,
    /// Whether the files were read whole after the run: else a change may not be counted.
    pub is_whole: bool,
}

/// A declaration that was written of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    /// The day the run started, in UTC.
    pub tested_at: String,
    /// The name of its file in `.explosive-sandbox/journal/` of the repository. Whether the file is still there is not looked at.
    pub file: String,
}

/// What `entry`, the line of a run that ended, says of what ran, with the records of its declarations under the data directory `data`. One
/// that cannot be read is passed over.
pub fn of(data: &Path, entry: &StoredEntry) -> WhatRan {
    let at = |place: &str| entry.data.pointer(place);
    let count = |place: &str| at(place).and_then(Value::as_u64);
    let none = Vec::new();
    let members = entry.sets.as_ref().and_then(|sets| sets.get("over"));
    let commit = members.and_then(|all| commit_of(all.first()?));
    let (declarations, declarations_cut) =
        declarations(data, entry, commit.as_deref(), MAX_RECORDS);
    WhatRan {
        not_the_commits: commit
            .as_ref()
            .and_then(|_| others(&members.unwrap_or(&none)[1..])),
        no_answer: no_answer(entry, commit.is_some()),
        project: at("/project").and_then(Value::as_str).map(str::to_owned),
        files: count("/files/count"),
        test_files: count("/files/testFiles").unwrap_or_default(),
        packages: packages(at("/packages")),
        unneeded: unneeded(at("/packages")),
        changed: at("/changed").filter(|c| c.is_object()).map(|_| Changes {
            created: count("/changed/created").unwrap_or_default(),
            modified: count("/changed/modified").unwrap_or_default(),
            deleted: count("/changed/deleted").unwrap_or_default(),
            is_whole: at("/changed/incomplete").is_none_or(Value::is_null),
        }),
        declarations,
        declarations_cut,
        commit,
    }
}

/// The commit that `member`, the first of a run's list, names.
fn commit_of(member: &str) -> Option<String> {
    let parsed = ref_id::parse(member).ok().filter(|p| p.status == "ok")?;
    let state = parsed.qualifiers.iter().find(|q| q.key == "state")?;
    let name = state.value.strip_prefix("git:")?;
    let is_hex = name.bytes().all(|b| b.is_ascii_hexdigit());
    (matches!(name.len(), 40 | 64) && is_hex).then(|| name.to_owned())
}

/// How many of `members` are a path that the commit does not have so.
fn others(members: &[String]) -> Option<u64> {
    let mut count = 0;
    for member in members.iter().filter(|m| !m.starts_with("ref:pkg:")) {
        let parsed = ref_id::parse(member).ok().filter(|p| p.status == "ok")?;
        let fragment = parsed.fragment?;
        let kind = fragment.refinements.iter().find(|r| r.key == "kind");
        match kind.map(|kind| &kind.value[..]) {
            None | Some("exec" | "link" | "dir" | "absent") => count += 1,
            Some(
                "test" | "tolerated" | "links" | "intact" | "unasked" | "claimed" | "altered"
                | "unconfirmed",
            ) => {}
            Some(_) => return None,
        }
    }
    Some(count)
}

/// Why `verify` has no answer about `entry` and its own commit, in the order it looks.
fn no_answer(entry: &StoredEntry, has_commit: bool) -> Option<&'static str> {
    let at = |place: &str| entry.data.pointer(place).filter(|v| !v.is_null());
    let word = |place: &str| at(place).and_then(Value::as_str);
    if word("/verdict/verdict") == Some("refused") {
        return Some("The run was refused, so no command ran on any file.");
    }
    if at("/files/root").is_some() || at("/omitted").is_some() {
        return Some("The run was secure: no list of its files was kept.");
    }
    if at("/files/incomplete").is_some() {
        return Some(match word("/files/incomplete") {
            Some("out-of-time") => "Its files were not read whole: the time ran out.",
            Some("too-deep") => "Its files were not read whole: a folder is nested too deep.",
            Some("too-many") => "Its files were not read whole: there are too many.",
            Some("unreadable") => "Its files were not read whole: one cannot be read.",
            Some("collision") => "Its files were not read whole: one is made to pass for another.",
            _ => "Its files were not read whole.",
        });
    }
    if entry.data.get("formatVersion").and_then(Value::as_u64) != Some(FORMAT_VERSION.into()) {
        return Some("Its record is of a form that this version does not read.");
    }
    if entry
        .sets
        .as_ref()
        .is_none_or(|sets| !sets.contains_key("over"))
    {
        return Some(
            "No list of its files was kept: it ended before it had them, or an earlier version recorded it.",
        );
    }
    if has_commit {
        return None;
    }
    Some(match word("/files/noCommit") {
        Some("no-repository") if at("/project").is_none() => {
            "It ran no project, so there is no commit to compare it with."
        }
        Some("no-repository") => "Its folder was in no git repository.",
        Some("no-such-commit") => "Its folder was in no commit yet.",
        Some("out-of-time") => "Its commit could not be read in time.",
        Some("sha256-repository") => {
            "Its repository names its objects by SHA-256, which this version does not read."
        }
        Some("reftable-refs") => {
            "Its repository keeps its references in reftables, which this version does not read."
        }
        _ => "Its commit could not be read.",
    })
}

fn packages(found: Option<&Value>) -> Vec<PackageCounts> {
    let managers = found.and_then(Value::as_object).into_iter().flatten();
    let managers = managers.filter(|(name, one)| is_short_word(name) && one.is_object());
    let counts = managers.map(|(name, one)| {
        let count = |of: &str| one.get(of).and_then(Value::as_u64).unwrap_or_default();
        PackageCounts {
            manager: name.clone(),
            intact: count("intact"),
            altered: count("altered"),
            unconfirmed: count("unconfirmed"),
            doubted: count("doubted"),
            loose: count("loose"),
        }
    });
    counts.take(MAX_MANAGERS).collect()
}

/// How many folders were left out beside the packages of all managers.
fn unneeded(found: Option<&Value>) -> u64 {
    let managers = found.and_then(Value::as_object).into_iter().flatten();
    let counts = managers.filter_map(|(_, one)| one.get("unneeded")?.as_u64());
    counts.fold(0, u64::saturating_add)
}

/// The declarations of the run of `entry`, which started from `commit`, among the first `most` records, and whether there are more records. That a record was changed since is not looked at: `certificate check` does.
fn declarations(
    data: &Path,
    entry: &StoredEntry,
    commit: Option<&str>,
    most: usize,
) -> (Vec<Declared>, bool) {
    /// The one field looked at.
    #[derive(Deserialize)]
    struct Of {
        run: String,
    }
    let Some(commit) = commit.filter(|_| certificate::passed(entry).is_ok()) else {
        return (Vec::new(), false);
    };
    let records = queue::open_queue_dir(&data::certificates_dir(data)).ok();
    let names = records
        .as_ref()
        .and_then(|dir| crate::dirs::list_names(dir).ok());
    let is_digest = |name: &String| name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit());
    let names = names.into_iter().flatten();
    let names = names.filter_map(|name| name.into_string().ok());
    let names: Vec<_> = names.filter(is_digest).collect();
    let is_cut = names.len() > most;
    let mut found: Vec<Declared> = names
        .into_iter()
        .take(most)
        .filter_map(|digest| {
            let record = OwnedFd::from(queue::open(records.as_ref()?, &digest, false).ok()?);
            let read = |name: &str, most: u64| {
                let file = queue::open(&record, name, false).ok()?;
                let size = file.metadata().ok().filter(|m| m.is_file())?.len();
                (size <= most).then_some(std::io::BufReader::new(file))
            };
            let declaration = read("declaration.json", certificate::MAX_BYTES)?;
            let declaration: Declaration = serde_json::from_reader(declaration).ok()?;
            if declaration.commit != commit {
                return None;
            }
            let of: Of = serde_json::from_reader(read("verification.json", MAX_ANSWER)?).ok()?;
            let file = declaration.clone().with_record(&digest).file_name()?;
            (of.run == entry.id).then_some(Declared {
                tested_at: declaration.tested_at,
                file,
            })
        })
        .collect();
    found.sort_by(|a, b| a.file.cmp(&b.file));
    (found, is_cut)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    const COMMIT: &str = "2d00fbf0000000000000000000000000000000ab";
    const ONE: &str =
        "ref:folder:handbook;state=swh:1:cnt:7928e6d0da1af4831fa06b436219823fbc44b130#a";

    /// A run that passed, from a commit, after `change`.
    fn entry(change: impl FnOnce(&mut Value)) -> StoredEntry {
        let mut entry = json!({
            "id": "ref:folder:handbook;when=2026-12-10T14:03:11Z;over=sha256:00",
            "sets": {"over": [format!("ref:folder:handbook;state=git:{COMMIT}")]},
            "data": {
                "formatVersion": 1, "project": "/p/handbook", "verdict": {"verdict": "ok", "exitCode": 0},
                "files": {"count": 12, "testFiles": 1},
                "packages": {"npm": {"intact": 711, "altered": 1, "unconfirmed": 47, "doubted": 2, "loose": 3, "unneeded": 1}, "swift": {"unneeded": 2}},
                "changed": {"created": 1, "modified": 0, "deleted": 1},
            },
        });
        change(&mut entry);
        serde_json::from_value(entry).unwrap()
    }

    fn what(change: impl FnOnce(&mut Value)) -> WhatRan {
        of(&PathBuf::from("/nowhere"), &entry(change))
    }

    #[test]
    fn a_record_says_what_ran() {
        let ran = what(|e| {
            let all = e["sets"]["over"].as_array_mut().unwrap();
            all.push(json!(ONE));
            for kind in [
                "exec",
                "link",
                "dir",
                "absent",
                "test",
                "tolerated",
                "links",
                "claimed",
            ] {
                all.push(json!(format!("{ONE};kind={kind}")));
            }
            all.push(json!("ref:pkg:npm/ms@2.1.3;state=swh:1:dir:62ca6f16a59edd918b154f3c83fea23b4640bc86;corpus=node_modules/ms/package.json"));
        });
        assert_eq!(ran.commit.as_deref(), Some(COMMIT));
        assert_eq!((ran.not_the_commits, ran.no_answer), (Some(5), None));
        assert_eq!(ran.project.as_deref(), Some("/p/handbook"));
        assert_eq!((ran.files, ran.test_files), (Some(12), 1));
        let npm = &ran.packages[0];
        assert_eq!(
            (
                &npm.manager[..],
                npm.intact,
                npm.altered,
                npm.unconfirmed,
                npm.doubted,
                npm.loose
            ),
            ("npm", 711, 1, 47, 2, 3)
        );
        assert_eq!(ran.unneeded, 3);
        let changed = ran.changed.unwrap();
        assert_eq!(
            (changed.created, changed.deleted, changed.is_whole),
            (1, 1, true)
        );
    }

    /// Class: what a later version, or another program, can have written. A count that would not be right is not given.
    #[test]
    fn what_is_not_known_is_left_out() {
        let ran = what(|e| {
            let all = e["sets"]["over"].as_array_mut().unwrap();
            all.push(json!(format!("{ONE};kind=later")));
            e["data"]["packages"] = json!({
                "swift": {"intact": 3, "later": "x"}, "a;b": {"intact": 1}, "npm": 7, "cargo": {"intact": "many"},
            });
            e["data"]["changed"] = json!({"created": 1, "incomplete": "too-many"});
            e["data"]["project"] = json!(3);
        });
        assert_eq!((ran.not_the_commits, ran.project), (None, None));
        let names: Vec<_> = ran
            .packages
            .iter()
            .map(|p| (&p.manager[..], p.intact))
            .collect();
        assert_eq!(names, [("cargo", 0), ("swift", 3)]);
        assert!(!ran.changed.unwrap().is_whole);
        assert_eq!(what(|e| e["data"] = json!(null)).packages, []);
    }

    /// Class: each cause for which no answer can be had about the run's own commit.
    #[test]
    fn why_there_can_be_no_answer_is_said() {
        let no_commit = |e: &mut Value, why: &str| {
            e["sets"]["over"] = json!([ONE]);
            e["data"]["files"]["noCommit"] = json!(why);
        };
        type Change = Box<dyn FnOnce(&mut Value)>;
        let cases: Vec<(&str, Change)> = vec![
            (
                "refused",
                Box::new(|e| e["data"]["verdict"]["verdict"] = json!("refused")),
            ),
            (
                "secure",
                Box::new(|e| e["data"]["files"]["root"] = json!("sha256:00")),
            ),
            ("secure", Box::new(|e| e["data"]["omitted"] = json!({}))),
            (
                "too many",
                Box::new(|e| e["data"]["files"]["incomplete"] = json!("too-many")),
            ),
            (
                "not read whole",
                Box::new(|e| e["data"]["files"]["incomplete"] = json!("later")),
            ),
            ("No list", Box::new(|e| e["sets"] = json!(null))),
            ("form", Box::new(|e| e["data"]["formatVersion"] = json!(2))),
            (
                "no git repository",
                Box::new(move |e| no_commit(e, "no-repository")),
            ),
            (
                "no commit yet",
                Box::new(move |e| no_commit(e, "no-such-commit")),
            ),
            (
                "SHA-256",
                Box::new(move |e| no_commit(e, "sha256-repository")),
            ),
            (
                "could not be read",
                Box::new(move |e| no_commit(e, "later")),
            ),
            (
                "no project",
                Box::new(move |e| {
                    no_commit(e, "no-repository");
                    e["data"]["project"] = json!(null);
                }),
            ),
        ];
        for (word, change) in cases {
            let why = what(change).no_answer.unwrap_or_default();
            assert!(why.contains(word), "{word}: {why:?}");
        }
    }

    /// Of the records on the machine only those of the run are its own, and one that is not a record hides none.
    #[test]
    fn the_declarations_of_a_run_are_found_by_their_records() {
        use std::os::unix::fs::DirBuilderExt;
        let t = tempfile::tempdir().unwrap();
        let dir = data::certificates_dir(t.path());
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let entry = entry(|_| {});
        let record = |digit: &str, run: &str, commit: &str| {
            let dir = dir.join(digit.repeat(64));
            std::fs::create_dir(&dir).unwrap();
            let declaration = json!({
                "commit": commit, "testedAt": "2026-12-10", "about": "a", "reading": "b", "by": "explosive-sandbox 0.3.0", "record": "",
                "enforced": {"memory": "hard", "network": "blocked", "filesystem": "clone", "pids": "hard", "disk": "soft", "tree": "contained"},
            });
            std::fs::write(dir.join("declaration.json"), declaration.to_string()).unwrap();
            std::fs::write(
                dir.join("verification.json"),
                json!({"run": run}).to_string(),
            )
            .unwrap();
        };
        record("a", &entry.id, COMMIT);
        record("b", "ref:folder:other", COMMIT);
        record("c", &entry.id, &"0".repeat(40));
        std::fs::create_dir(dir.join("d".repeat(64))).unwrap();
        std::fs::write(dir.join("e".repeat(64)), "x").unwrap();
        assert_eq!(
            of(t.path(), &entry).declarations,
            [Declared {
                tested_at: "2026-12-10".into(),
                file: "2026-12-10-2d00fbf00000-aaaaaaaa.json".into()
            }]
        );
        let cut = |most| declarations(t.path(), &entry, Some(COMMIT), most).1;
        // Five names have the form of a record.
        assert_eq!((cut(4), cut(5)), (true, false));
    }
}
