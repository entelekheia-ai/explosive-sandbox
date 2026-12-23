// SPDX-License-Identifier: Apache-2.0
//! Runs recorded over real repositories, compared with their commits.

use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

use super::*;
use crate::compose::tests::{Rig, git};
use crate::context::RunContext;
use crate::state::{Entry, FilesRead, JournalEntry, Provenance};
use crate::verdict::Verdict;

const FILES: &[(&str, &str)] = &[
    ("a", "1"),
    ("src/b", "2"),
    ("src/c", "3"),
    ("src/deep/d", "4"),
    (".env", "s"),
];

/// Records a run over `p` as it is now, and gives its identifier.
fn record(rig: &Rig, masks: &[&str], secure: bool) -> String {
    let members = rig.members_of(&rig.at("p"), masks);
    let run = RunContext::mint(Entry::Cli, None, secure);
    let refused = Verdict::refused(Refusal::unkeyed("x"), None, None);
    let entry = if secure {
        JournalEntry::ended_without_text(&run, None, &refused)
    } else {
        JournalEntry::ended(&run, None, refused)
    };
    let entry = entry.with_provenance(Provenance {
        stage_ms: 0,
        members: Some(members.list),
        files: FilesRead::default(),
        changed: None,
    });
    let dir = rig.at("data/journal");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700).create(&dir).unwrap();
    std::fs::write(dir.join("journal.lock"), "").unwrap();
    let lines = std::fs::read_to_string(dir.join("runs.jsonl")).unwrap_or_default();
    std::fs::write(
        dir.join("runs.jsonl"),
        format!("{lines}{}\n", entry.to_line().unwrap()),
    )
    .unwrap();
    for file in ["journal.lock", "runs.jsonl"] {
        let mode = PermissionsExt::from_mode(0o600);
        std::fs::set_permissions(dir.join(file), mode).unwrap();
    }
    run.id
}

fn check(rig: &Rig, run: &str, commit: &str) -> Result<Report, Refusal> {
    verify(&rig.at("data"), run, &rig.at("p"), commit)
}

/// The report's lists: differing, missing, folders and untracked.
fn lists(report: &Report) -> [Vec<&str>; 4] {
    [
        &report.differing,
        &report.missing,
        &report.folders,
        &report.untracked,
    ]
    .map(|l| l.paths.iter().map(String::as_str).collect())
}

#[test]
fn a_clean_checkout_verifies_however_the_run_and_the_commit_are_named() {
    let rig = Rig::new(FILES);
    git(&rig.at("p"), &["tag", "-a", "v1", "-m", "x"]);
    let run = record(&rig, &[], false);
    let head = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    let full = journal::find(&rig.at("data"), &run).unwrap().unwrap();
    let local = full.data["localName"].as_str().unwrap();
    for name in [&run, &full.id, local] {
        let report = check(&rig, name, "HEAD").unwrap();
        assert!(report.verified);
        assert_eq!((report.matched, &report.commit), (5, &head));
        assert_eq!(report.run_commit.as_ref(), Some(&head));
        assert_eq!(lists(&report), [const { Vec::<&str>::new() }; 4]);
        assert!(report.summary.contains(".git is not covered"));
    }
    for commit in [
        "main",
        "refs/heads/main",
        "v1",
        &head,
        &head[..8],
        &head[..8].to_uppercase(),
    ] {
        assert!(check(&rig, &run, commit).unwrap().verified, "{commit}");
    }
    git(&rig.at("p"), &["gc", "-q", "--prune=now"]);
    for commit in ["main", "v1", &head[..8]] {
        assert!(check(&rig, &run, commit).unwrap().verified, "{commit}");
    }
    for commit in ["", "none", "v2", "0000000", "HEAD~1", "../HEAD", &head[..6]] {
        assert!(check(&rig, &run, commit).is_err(), "{commit}");
    }
}

#[test]
fn what_a_run_had_otherwise_is_listed_by_what_it_is() {
    let rig = Rig::new(FILES);
    rig.write(&[
        ("src/b", "edited"),
        ("src/new", "n"),
        ("target/debug/x", "o"),
        (
            "node_modules/left/package.json",
            r#"{"name":"left","version":"1.0.0"}"#,
        ),
        ("odd;kind=link%\n", "x"),
    ]);
    std::fs::remove_dir_all(rig.at("p/src/deep")).unwrap();
    std::fs::set_permissions(rig.at("p/a"), PermissionsExt::from_mode(0o755)).unwrap();
    let run = record(&rig, &[".env"], false);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert!(!report.verified);
    assert_eq!(report.matched, 1);
    assert_eq!(
        lists(&report),
        [
            vec!["a", "src/b"],
            vec![".env", "src/deep/d"],
            vec![],
            vec!["node_modules/left", "odd;kind=link%\n", "src/new", "target"],
        ]
    );
}

/// A run is compared with commits other than its own, before and after it.
#[test]
fn a_run_is_compared_with_a_later_and_an_earlier_commit() {
    let rig = Rig::new(FILES);
    rig.write(&[("notes/x", "1"), ("notes/y", "2"), ("a", "later")]);
    let run = record(&rig, &[], false);
    // Committed as the run had it: the folder it saw untracked is the commit's.
    rig.commit();
    let report = check(&rig, &run, "HEAD").unwrap();
    assert!(report.verified, "{report:?}");
    assert_eq!(report.matched, 7);
    // Changed since: the folder was recorded as one, so no file of it can be named.
    rig.write(&[("notes/y", "3"), ("src/b", "9")]);
    std::fs::remove_file(rig.at("p/src/c")).unwrap();
    rig.commit();
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!(
        lists(&report),
        [vec!["src/b"], vec![], vec!["notes"], vec!["src/c"]]
    );
    // A run at a later commit, against the first one.
    let later = record(&rig, &[], false);
    let first = git(&rig.at("p"), &["rev-list", "--max-parents=0", "HEAD"]);
    let report = check(&rig, &later, &first).unwrap();
    assert_eq!(
        lists(&report),
        [vec!["a", "src/b"], vec!["src/c"], vec![], vec!["notes"]]
    );
}

#[test]
fn a_run_outside_any_repository_is_compared_by_its_folders() {
    let rig = Rig::bare();
    rig.write(FILES);
    let run = record(&rig, &[], false);
    git(&rig.at("p"), &["init", "-q", "-b", "main"]);
    rig.commit();
    let report = check(&rig, &run, "main").unwrap();
    assert!(report.verified, "{report:?}");
    assert_eq!((report.matched, report.run_commit), (5, None));
    rig.write(&[("src/b", "x")]);
    rig.commit();
    let report = check(&rig, &run, "main").unwrap();
    assert_eq!(lists(&report), [vec![], vec![], vec!["src"], vec![]]);
}

/// Class: a run or a repository of which too little is there to compare, taken for one that agrees.
#[test]
fn what_cannot_be_told_is_refused() {
    let rig = Rig::new(FILES);
    let says = |run: &str| check(&rig, run, "HEAD").unwrap_err().reason;
    let secure = record(&rig, &[], true);
    assert!(says(&secure).contains("secure"));
    assert!(says("r1-1-20261210T140311123456789Z").contains("no such run"));
    // The commit the run started from is not in the repository.
    let other = Rig::new(&[("a", "other")]);
    let away = record(&other, &[], false);
    let at = |project: &Path| verify(&other.at("data"), &away, project, "HEAD");
    assert!(
        at(&rig.at("p"))
            .unwrap_err()
            .reason
            .contains("the run started from")
    );
    assert!(
        at(&other.at("data"))
            .unwrap_err()
            .reason
            .contains("no git repository")
    );
    // A member taken out of the line.
    let run = record(&rig, &[".env"], false);
    let path = rig.at("data/journal/runs.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let cut = text.replace(r##","ref:folder:x;state=none#.env;kind=absent""##, "");
    assert_ne!(text, cut);
    std::fs::write(&path, cut).unwrap();
    assert!(says(&run).contains("not the one"));
}

/// Class: a commit whose folders are nested so deep that reading them ends the process.
#[test]
fn a_commit_nested_without_end_is_refused() {
    let rig = Rig::new(&[("a", "1")]);
    let run = record(&rig, &[], false);
    let mut input = b"blob\nmark :1\ndata 1\nx\ncommit refs/heads/deep\ncommitter x <x@example.com> 0 +0000\ndata 0\nM 100644 :1 ".to_vec();
    input.extend("d/".repeat(1500).bytes());
    input.extend(b"f\n\n");
    let mut child = std::process::Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(rig.at("p"))
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), &input).unwrap();
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    let reason = check(&rig, &run, "deep").unwrap_err().reason;
    assert!(reason.contains("a folder of the repository"), "{reason}");
}
