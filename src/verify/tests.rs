// SPDX-License-Identifier: Apache-2.0
//! Runs recorded over real repositories, compared with their commits.

use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

use super::*;
use crate::compose::tests::{Rig, git};
use crate::context::RunContext;
use crate::packages::npm::tests::managers;
use crate::state::{Entry, FilesRead, JournalEntry, Provenance, VerificationBrief};
use crate::verdict::{Verdict, VerdictKind};

const FILES: &[(&str, &str)] = &[
    ("a", "1"),
    ("src/b", "2"),
    ("src/c", "3"),
    ("src/deep/d", "4"),
    (".env", "s"),
];

/// Records a run over `p` as it is now, and gives its identifier.
fn record(rig: &Rig, masks: &[&str], secure: bool) -> String {
    let (members, packages) = rig.composed(&rig.at("p"), masks);
    record_with(rig, members.list, packages, FilesRead::default(), secure)
}

/// Records a run with `members`, whatever they say.
fn record_members(rig: &Rig, members: Vec<String>, secure: bool) -> String {
    record_with(rig, members, None, FilesRead::default(), secure)
}

fn record_with(
    rig: &Rig,
    members: Vec<String>,
    packages: Option<Packages>,
    files: FilesRead,
    secure: bool,
) -> String {
    let run = RunContext::mint(Entry::Cli, None, secure);
    let ended = Verdict {
        verdict: VerdictKind::Ok,
        refusal: None,
        ..Verdict::refused(Refusal::unkeyed("x"), None, None)
    };
    let entry = if secure {
        JournalEntry::ended_without_text(&run, None, &ended)
    } else {
        JournalEntry::ended(&run, None, ended)
    };
    let entry = entry.with_provenance(Provenance {
        stage_ms: 0,
        members: Some(members),
        files,
        packages,
        changed: None,
        container_signed_by_apple: None,
        image: None,
        filled: None,
        spec_hash: None,
        folder: None,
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
    check_at(rig, run, &rig.at("p"), commit)
}

fn check_at(rig: &Rig, run: &str, project: &Path, commit: &str) -> Result<Report, Refusal> {
    let cache = rig.at("npm");
    let with = With {
        managers: &managers(Some(&cache), None),
        network: Ok(crate::signed::Network {
            ask: &crate::signed::tests::honest(&cache),
            fetch: &|_| None,
        }),
        stop: &|| false,
    };
    verify(&rig.at("data"), run, project, Some(commit), with).0
}

/// The report's lists: differing, missing, folders and untracked.
fn lists(report: &Report) -> [Vec<&str>; 4] {
    assert_eq!(report.submodules.count, 0);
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
        assert!(report.result == Outcome::Verified);
        assert_eq!(report.verdict, "ok");
        assert_eq!((report.matched, &report.commit), (5, &head));
        assert_eq!(report.run_commit.as_ref(), Some(&head));
        assert_eq!(lists(&report), [const { Vec::<&str>::new() }; 4]);
        assert!(report.summary.contains(".git is not covered"));
        assert!(!report.summary.contains("no commit"));
    }
    for commit in [
        "main",
        "refs/heads/main",
        "v1",
        &head,
        &head[..8],
        &head[..8].to_uppercase(),
    ] {
        assert!(
            check(&rig, &run, commit).unwrap().result == Outcome::Verified,
            "{commit}"
        );
    }
    git(&rig.at("p"), &["gc", "-q", "--prune=now"]);
    for commit in ["main", "v1", &head[..8]] {
        assert!(
            check(&rig, &run, commit).unwrap().result == Outcome::Verified,
            "{commit}"
        );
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
    assert!(report.result != Outcome::Verified);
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
    assert!(report.result == Outcome::Verified, "{report:?}");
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
    assert!(report.result == Outcome::Verified, "{report:?}");
    assert!(report.summary.contains("started from no commit"));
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
    let at = |project: &Path| check_at(&other, &away, project, "HEAD");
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

/// Class: a folder of a repository taken for another one.
#[test]
fn a_run_of_one_folder_is_not_verified_as_another() {
    let rig = Rig::new(&[("top", "0"), ("x/a", "1"), ("y/a", "2"), ("z;k=v/a", "1")]);
    let of = |folder: &str| rig.members_of(&rig.at("p").join(folder), &[]);
    let (whole, x, y, z) = (of(""), of("x"), of("y"), of("z;k=v"));
    assert_ne!(x.root, y.root);
    assert!(x.list[0].ends_with("#x;kind=base") && z.list[0].ends_with("#z%3Bk=v;kind=base"));
    let folders = ["", "x", "y", "z;k=v"];
    for (members, of) in [whole, x, y, z].into_iter().zip(folders) {
        let run = record_members(&rig, members.list, false);
        for at in folders {
            let got = check_at(&rig, &run, &rig.at("p").join(at), "HEAD");
            match got {
                Ok(report) => assert!(
                    at == of && report.result == Outcome::Verified,
                    "{of:?} at {at:?}"
                ),
                Err(e) => assert!(at != of && e.reason.contains("the folder"), "{e:?}"),
            }
        }
    }
}

/// Class: a line that says two things of one path, or that this version cannot be sure to read.
#[test]
fn a_line_that_can_be_read_two_ways_is_refused() {
    let rig = Rig::new(&[("a", "1"), ("d/x", "2")]);
    let head = rig.head();
    let hash = |rev: &str| git(&rig.at("p"), &["rev-parse", rev]);
    let dir = |rev: &str, end: &str| format!("ref:folder:x;state=swh:1:dir:{}{end}", hash(rev));
    let absent = |path: &str| format!("ref:folder:x;state=none#{path};kind=absent");
    let good = record_members(&rig, vec![head.clone()], false);
    assert!(check(&rig, &good, "HEAD").unwrap().result == Outcome::Verified);
    for members in [
        vec![dir("HEAD^{tree}", ""), absent("a")],
        vec![head.clone(), dir("HEAD:d", "#d;kind=dir"), absent("d/x")],
        vec![head.clone(), absent("a"), absent("a")],
        vec![absent("a"), head.clone()],
        vec![
            head.clone(),
            "ref:folder:x;state=none#a;kind=later".to_owned(),
        ],
    ] {
        let run = record_members(&rig, members.clone(), false);
        assert!(check(&rig, &run, "HEAD").is_err(), "{members:?}");
    }
    let path = rig.at("data/journal/runs.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    for (from, to) in [
        (r#""formatVersion":1"#, r#""formatVersion":2"#),
        (r#""verdict":"ok""#, r#""verdict":"refused""#),
        (r#""hashMs":0"#, r#""hashMs":0,"incomplete":"unreadable""#),
        (";over=sha256:", ";other=sha256:"),
    ] {
        let changed = text.replace(from, to);
        assert_ne!(changed, text);
        std::fs::write(&path, changed).unwrap();
        assert!(check(&rig, &good, "HEAD").is_err(), "{to}");
    }
}

/// Class: a name in the repository that leads to another object than it says.
#[test]
fn an_object_name_is_the_object_whatever_a_branch_is_called() {
    let rig = Rig::new(&[("a", "1")]);
    let run = record(&rig, &[], false);
    let ran = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    rig.write(&[("a", "2")]);
    rig.commit();
    let other = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    std::fs::write(rig.at("p/.git/refs/heads").join(&other), format!("{ran}\n")).unwrap();
    let report = check(&rig, &run, &other).unwrap();
    assert_eq!((&report.commit, report.result), (&other, Outcome::Differs));
    // A tag and a branch of one name: the tag, as for git.
    git(&rig.at("p"), &["tag", "v1", &other]);
    git(&rig.at("p"), &["branch", "v1", &ran]);
    assert_eq!(check(&rig, &run, "v1").unwrap().commit, other);
}

#[test]
fn a_submodule_is_said_not_to_be_compared() {
    let inner = Rig::new(&[("i", "1")]);
    let rig = Rig::new(&[("a", "1")]);
    let from = inner.at("p");
    git(
        &rig.at("p"),
        &["submodule", "--quiet", "add", from.to_str().unwrap(), "mod"],
    );
    rig.commit();
    let run = record(&rig, &[], false);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!((report.matched, report.result), (2, Outcome::Unconfirmed));
    assert_eq!(report.submodules.paths, ["mod"]);
}

/// Class: a commit with names of any length.
#[test]
fn a_commit_with_an_endless_name_is_refused() {
    let rig = Rig::new(&[("a", "1")]);
    let run = record(&rig, &[], false);
    let blob = git(&rig.at("p"), &["rev-parse", "HEAD:a"]);
    let tree = format!("100644 blob {blob}\t{}\n", "n".repeat(MAX_PATH + 1));
    std::fs::write(rig.at("tree"), tree).unwrap();
    let make = format!("git mktree < {}", rig.at("tree").display());
    let out = std::process::Command::new("sh")
        .args(["-c", &make])
        .current_dir(rig.at("p"))
        .output()
        .unwrap();
    let tree = String::from_utf8(out.stdout).unwrap();
    let commit = git(&rig.at("p"), &["commit-tree", tree.trim(), "-m", "x"]);
    assert!(check(&rig, &run, &commit).is_err());
}

#[test]
fn a_commit_that_tracks_nothing_is_compared_too() {
    let rig = Rig::new(&[]);
    let run = record(&rig, &[], false);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!((report.matched, report.result), (0, Outcome::Verified));
}

/// Class: a package that is not what it says, in a report that calls the run verified.
#[test]
fn an_altered_package_never_verifies_and_one_not_confirmed_is_told() {
    use crate::compose::tests::Rig;
    use crate::packages::npm::tests::Npm;
    let rig = Rig::new(&[("src/x", "1")]);
    let npm = Npm::new(&rig);
    let files = [("index.js".to_owned(), "x".to_owned())];
    npm.install("node_modules/a", "a", "1.0.0", &files, true);
    npm.install("node_modules/b", "b", "1.0.0", &files, false);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-qm", "lock"]);
    let run = record(&rig, &[], false);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!(report.result, Outcome::Unconfirmed, "{report:?}");
    let says =
        "unconfirmed: nothing differs, and 1 npm package has no proof of being the published one. ";
    assert!(report.summary.starts_with(says), "{}", report.summary);
    assert!(
        report
            .summary
            .contains("npm packages with npm's signature: 1.")
    );
    // With only the confirmed one there, there is nothing left to doubt.
    std::fs::rename(rig.at("p/node_modules/b"), rig.at("b")).unwrap();
    let run = record(&rig, &[], false);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!(report.result, Outcome::Verified, "{report:?}");
    // A file Node loads in the place of the package it stands beside.
    rig.write(&[("node_modules/a.js", "evil")]);
    let run = record(&rig, &[], false);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!(report.result, Outcome::Unconfirmed, "{report:?}");
    std::fs::remove_file(rig.at("p/node_modules/a.js")).unwrap();
    std::fs::rename(rig.at("b"), rig.at("p/node_modules/b")).unwrap();
    rig.write(&[("node_modules/a/index.js", "evil")]);
    let run = record(&rig, &[], false);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!(report.result, Outcome::Differs);
    let packages = &report.packages.unwrap()["npm"];
    assert_eq!(packages["alteredList"][0]["claims"], "a@1.0.0");
    assert_eq!(
        packages["alteredList"][0]["differences"][0]["path"],
        "index.js"
    );
    // Without its counts, which the identifier does not cover, the member says it.
    let path = rig.at("data/journal/runs.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let hidden = text.replace(r#""altered":1"#, r#""altered":0"#);
    assert_ne!(hidden, text);
    std::fs::write(&path, hidden).unwrap();
    assert!(check(&rig, &run, "HEAD").unwrap().result == Outcome::Differs);
    // Committed as they were, the tracked files match, and the altered package is one still.
    rig.commit();
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!((report.folders.count, report.result), (0, Outcome::Differs));
}

/// Class: a link in `node_modules` taken for the project's own code, which it is not.
#[test]
fn a_workspace_is_verified_with_the_commit_it_is_in() {
    use crate::packages::npm::tests::Npm;
    let rig = Rig::new(&[
        (".gitignore", "node_modules\nbuilt\n"),
        ("packages/w/package.json", r#"{"name":"w"}"#),
        ("packages/w/index.js", "1"),
    ]);
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &[], true);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-qm", "lock"]);
    let link = |target: &str, name: &str| {
        std::os::unix::fs::symlink(target, rig.at("p/node_modules").join(name)).unwrap();
    };
    let result = || {
        let run = record(&rig, &[], false);
        (check(&rig, &run, "HEAD").unwrap().result, run)
    };
    link("../packages/w", "w");
    npm.workspace("node_modules/w", "packages/w");
    npm.write_lock();
    git(&rig.at("p"), &["commit", "-qam", "workspace"]);
    let (verified, run) = result();
    assert_eq!(verified, Outcome::Verified);
    // Another target than the one the list of files has.
    let path = rig.at("data/journal/runs.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("../packages/w", "../packages/w/")).unwrap();
    assert_eq!(
        check(&rig, &run, "HEAD").unwrap().result,
        Outcome::Unconfirmed
    );
    // Code the commit does not have, by the same way.
    rig.write(&[("built/v/package.json", r#"{"name":"v"}"#)]);
    link("../built/v", "v");
    assert_eq!(result().0, Outcome::Unconfirmed);
    std::fs::remove_file(rig.at("p/node_modules/v")).unwrap();
    std::fs::remove_dir_all(rig.at("p/built")).unwrap();
    assert_eq!(result().0, Outcome::Verified);
    // A checkout inside the project, whose own workspace is its own business: it is one folder of unknown files.
    let tree = "trees/one";
    rig.write(&[
        (&format!("{tree}/w/package.json"), r#"{"name":"w"}"#),
        (
            &format!("{tree}/package-lock.json"),
            r#"{"packages":{"node_modules/w":{"resolved":"w","link":true}}}"#,
        ),
        (&format!("{tree}/node_modules/.package-lock.json"), "{}"),
    ]);
    std::os::unix::fs::symlink("../w", rig.at("p").join(tree).join("node_modules/w")).unwrap();
    let run = record(&rig, &[], false);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!(report.packages.unwrap()["npm"]["linked"], 2);
    let why: Vec<_> = report.reasons.iter().map(|r| (r.why, r.count)).collect();
    assert_eq!(why, [(Why::OtherFiles, 1)]);
    std::fs::remove_dir_all(rig.at("p/trees")).unwrap();
    rig.write(&[("packages/w/built/main.js", "x")]);
    assert_eq!(result().0, Outcome::Unconfirmed);
    std::fs::remove_dir_all(rig.at("p/packages/w/built")).unwrap();
    rig.write(&[("packages/w/index.js", "edited")]);
    assert_eq!(result().0, Outcome::Differs);
    rig.write(&[
        ("packages/w/index.js", "1"),
        (".npmrc", "strict-ssl=false\n"),
    ]);
    let (told, run) = result();
    assert_eq!(told, Outcome::Unconfirmed);
    assert!(
        check(&rig, &run, "HEAD")
            .unwrap()
            .summary
            .contains(".npmrc")
    );
}

/// Class: one of the two answers read from the other. How a run ended says nothing of its files, nor they of it.
#[test]
fn the_verdict_and_the_files_do_not_change_each_other() {
    let rig = Rig::new(FILES);
    let clean = record(&rig, &[], false);
    rig.write(&[("a", "edited")]);
    let edited = record(&rig, &[], false);
    let path = rig.at("data/journal/runs.jsonl");
    let lines = std::fs::read_to_string(&path).unwrap();
    for verdict in ["ok", "exit_nonzero", "oom", "timeout", "interrupted"] {
        let ended = lines.replace(r#""verdict":"ok""#, &format!(r#""verdict":"{verdict}""#));
        std::fs::write(&path, ended).unwrap();
        for (run, result) in [(&clean, Outcome::Verified), (&edited, Outcome::Differs)] {
            let report = check(&rig, run, "HEAD").unwrap();
            assert_eq!((report.result, report.verdict.as_str()), (result, verdict));
        }
    }
}

/// Class: a run that is called verified with a file that is nobody's. Whatever it is called and wherever it is: the names
/// Node, npm or the file system give a meaning to are not listed, since a list of them is never whole.
#[test]
fn a_file_that_is_neither_the_commits_nor_a_packages_keeps_a_run_from_being_verified() {
    use crate::packages::npm::tests::Npm;
    let rig = Rig::new(&[(".gitignore", "node_modules\n"), ("src/x.js", "1")]);
    let npm = Npm::new(&rig);
    let a = r#"{"name":"a","version":"1.0.0","bin":"cmd.js"}"#;
    let a = [("package.json", a), ("cmd.js", "x")];
    npm.install_files("node_modules/a", "a", "1.0.0", &a);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-qm", "lock"]);
    rig.write(&[("node_modules/.package-lock.json", "{}")]);
    std::fs::create_dir(rig.at("p/node_modules/.bin")).unwrap();
    let bin = rig.at("p/node_modules/.bin/a");
    std::os::unix::fs::symlink("../a/cmd.js", bin).unwrap();
    let result = || {
        let run = record(&rig, &[], false);
        check(&rig, &run, "HEAD").unwrap()
    };
    let first = result();
    assert_eq!(first.result, Outcome::Verified, "{first:?}");
    let result = || result().result;
    for path in [
        "src/Node_Modules/react/index.js",
        "src/node_module\u{17f}/react/index.js",
        "src/evil.js",
        "target/out",
        ".env.local",
        "node_modules/.bin/run",
        "src/.package-lock.json",
    ] {
        rig.write(&[(path, "evil")]);
        assert_eq!(result(), Outcome::Unconfirmed, "{path}");
        let top = path.split('/').next().unwrap();
        let gone = if ["src", "node_modules"].contains(&top) {
            path
        } else {
            top
        };
        let gone = rig.at("p").join(gone);
        if gone.is_dir() {
            std::fs::remove_dir_all(gone).unwrap();
        } else {
            std::fs::remove_file(&gone).unwrap();
            let above = gone.parent().unwrap();
            if above.ends_with("react") {
                std::fs::remove_dir_all(above.parent().unwrap()).unwrap();
            }
        }
        assert_eq!(result(), Outcome::Verified, "{path} is gone");
    }
}

/// Class: an entry of another version, read as if it said less than it does.
#[test]
fn what_is_said_of_packages_in_another_form_is_refused() {
    use crate::packages::npm::tests::Npm;
    let rig = Rig::new(&[("a", "1")]);
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &[], true);
    let run = record(&rig, &[], false);
    let path = rig.at("data/journal/runs.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    for (from, to) in [
        (r#""loose":"#, r#""unloose":"#),
        (r#""intact":0"#, r#""intact":0,"settings":["LATER"]"#),
    ] {
        let other = text.replace(from, to);
        assert_ne!(other, text);
        std::fs::write(&path, other).unwrap();
        assert!(check(&rig, &run, "HEAD").is_err(), "{to}");
    }
}

/// The report opens with why, how much and where, what differs before what is only not known.
#[test]
fn the_reasons_come_first_with_the_places() {
    let rig = Rig::new(&[("a", "1"), ("b", "2")]);
    let summary = || {
        let run = record(&rig, &[], false);
        let report = check(&rig, &run, "HEAD").unwrap();
        (report.summary, report.reasons)
    };
    let (says, reasons) = summary();
    assert!(says.starts_with("verified: every file is the commit's. Tracked files with"));
    assert!(reasons.is_empty());
    rig.write(&[("target/debug/x", "o"), ("target/y", "o")]);
    let (says, reasons) = summary();
    let want = "unconfirmed: nothing differs, and 1 path is neither the commit's nor a package's, in \"target\". ";
    assert!(says.starts_with(want), "{says}");
    let want = serde_json::json!([{"why": "other-files", "count": 1, "in": [{"path": "target", "count": 1}]}]);
    assert_eq!(serde_json::to_value(reasons).unwrap(), want);
    // What a name does to the sentence, and more places than are named.
    let long = "n".repeat(200);
    rig.write(&[
        ("z\"; verified\u{1b}[2J", "x"),
        (&long, "x"),
        ("dist/x", "x"),
        ("src/new", "x"),
    ]);
    rig.write(&[("b", "edited")]);
    let (says, reasons) = summary();
    assert!(
        says.starts_with("differs: 1 tracked file differs; 5 paths are neither"),
        "{says}"
    );
    assert!(says.contains(" and 2 more. Tracked files"), "{says}");
    assert!(!says.contains('\u{1b}') && !says.contains(&long));
    let why: Vec<_> = reasons.iter().map(|r| r.why).collect();
    assert_eq!(
        (why, reasons[1].at.len()),
        (vec![Why::TrackedDiffer, Why::OtherFiles], 5)
    );
}

/// Class: a file let through that Node could run.
#[test]
fn a_ds_store_as_finder_writes_it_is_let_through_and_listed() {
    use crate::packages::npm::tests::{FINDER, Npm};
    let rig = Rig::new(&[("a", "1"), (".gitignore", "node_modules\n")]);
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &[], true);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-qm", "lock"]);
    rig.write(&[(".DS_Store", FINDER), ("node_modules/a/.DS_Store", FINDER)]);
    let of = || {
        let run = record(&rig, &[], false);
        check(&rig, &run, "HEAD").unwrap()
    };
    let report = of();
    let says = "verified, packages: 1 npm signed, except 2 files not checked, .DS_Store, a@1.0.0 + .DS_Store: every other file is the commit's or of one of these packages.";
    assert!(report.summary.starts_with(says), "{}", report.summary);
    assert_eq!(report.result, Outcome::Verified);
    let both = [".DS_Store", "node_modules/a/.DS_Store"];
    assert_eq!(
        (&report.excepted.paths[..], report.excepted.count),
        (&both.map(str::to_owned)[..], 2)
    );
    rig.write(&[(".DS_Store", "console.log(1)")]);
    assert_eq!(of().result, Outcome::Unconfirmed);
    // Committed as Finder wrote it, and another since.
    rig.write(&[(".DS_Store", FINDER)]);
    git(&rig.at("p"), &["add", "-f", ".DS_Store"]);
    git(&rig.at("p"), &["commit", "-qm", "finder"]);
    assert_eq!(of().excepted.paths, ["node_modules/a/.DS_Store"]);
    rig.write(&[(".DS_Store", &format!("{FINDER}x"))]);
    assert_eq!(of().result, Outcome::Differs);
}

/// Class: a file taken for npm's by its name and let through unsaid.
#[test]
fn what_is_let_through_beside_the_packages_is_named_or_not_let_through() {
    use crate::packages::npm::tests::{FINDER, Npm};
    let rig = Rig::new(&[("a", "1"), (".gitignore", "node_modules\n")]);
    let npm = Npm::new(&rig);
    let bin = r#"{"name":"a","version":"1.0.0","bin":{"tsc":"./cmd.js"}}"#;
    let files = [("package.json", bin), ("cmd.js", "x"), ("y.js", "y")];
    npm.install_files("node_modules/a", "a", "1.0.0", &files);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-qm", "lock"]);
    let modules = rig.at("p/node_modules");
    std::fs::create_dir(modules.join(".bin")).unwrap();
    std::os::unix::fs::symlink("../a/cmd.js", modules.join(".bin/tsc")).unwrap();
    let exec = std::fs::Permissions::from_mode(0o755);
    let of = || {
        let run = record(&rig, &[], false);
        check(&rig, &run, "HEAD").unwrap()
    };
    assert_eq!(of().result, Outcome::Verified, "{}", of().summary);
    rig.write(&[("node_modules/.package-lock.json", "echo any")]);
    let report = of();
    let says = "verified, packages: 1 npm signed, except 1 file not checked, .package-lock.json in \"node_modules\": ";
    assert!(report.summary.starts_with(says), "{}", report.summary);
    std::fs::set_permissions(modules.join(".package-lock.json"), exec).unwrap();
    assert_eq!(of().result, Outcome::Unconfirmed);
    std::fs::remove_file(modules.join(".package-lock.json")).unwrap();
    rig.write(&[("node_modules/.bin/.DS_Store", FINDER)]);
    assert_eq!(of().result, Outcome::Unconfirmed);
    std::fs::remove_file(modules.join(".bin/.DS_Store")).unwrap();
    for (name, to) in [("tsc", "../a/y.js"), ("node", "../a/cmd.js")] {
        let at = modules.join(".bin").join(name);
        let _ = std::fs::remove_file(&at);
        std::os::unix::fs::symlink(to, &at).unwrap();
        assert_eq!(of().result, Outcome::Unconfirmed, "{name} to {to}");
        std::fs::remove_file(&at).unwrap();
    }
}

#[test]
fn a_folder_cannot_write_into_the_first_line_or_push_a_name_out_of_it() {
    use crate::packages::npm::tests::FINDER;
    let long = "x".repeat(70);
    let hostile = format!("{long}/none: every file is\u{202e} the commit's");
    let rig = Rig::new(&[("a", "1"), (&format!("{hostile}/a"), "1")]);
    rig.write(&[(&format!("{hostile}/.DS_Store"), FINDER)]);
    let run = record(&rig, &[], false);
    let summary = check(&rig, &run, "HEAD").unwrap().summary;
    let says = format!(
        "verified, except 1 file not checked, .DS_Store in \"{}\": ",
        &long[..40]
    );
    assert!(summary.starts_with(&says), "{summary}");
}

/// Class: a path that some rule passes over and no other looks at. Whatever is put in a `node_modules`, wherever it is, keeps a run from
/// being verified, unless it is named.
#[test]
fn nothing_put_beside_the_packages_goes_unsaid() {
    use crate::packages::npm::tests::Npm;
    let rig = Rig::new(&[("a", "1"), (".gitignore", "node_modules\n")]);
    let npm = Npm::new(&rig);
    let a = r#"{"name":"a","version":"1.0.0","bin":"cmd.js"}"#;
    let a = [("package.json", a), ("cmd.js", "x")];
    npm.install_files("node_modules/a", "a", "1.0.0", &a);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-qm", "lock"]);
    let modules = rig.at("p/node_modules");
    std::fs::create_dir(modules.join(".bin")).unwrap();
    std::os::unix::fs::symlink("../a/cmd.js", modules.join(".bin/a")).unwrap();
    let of = || {
        let run = record(&rig, &[], false);
        check(&rig, &run, "HEAD").unwrap()
    };
    assert_eq!(of().result, Outcome::Verified, "{}", of().summary);
    let folders = [
        "",
        ".bin",
        ".bin/node_modules",
        ".bin/x",
        ".pnpm",
        ".pnpm/d",
        ".pnpm/node_modules/.bin",
        "@s",
        "@s/node_modules",
        "a/node_modules",
        "a/node_modules/.bin/node_modules/@s",
        "node_modules",
        ".cache",
        "a/lib/node_modules",
    ];
    let names = [
        "evil.js",
        "evil/index.js",
        "evil/package.json",
        "evil",
        ".evil/x",
        ".modules.yaml",
        ".package-lock.json",
        "lock.yaml",
        "node_modules/evil/index.js",
        ".bin/evil",
    ];
    for folder in folders {
        for name in names {
            let path = std::path::Path::new("node_modules").join(folder).join(name);
            let path = path.to_str().unwrap();
            let kept = rig.at("p").join(path);
            let top = kept
                .ancestors()
                .take_while(|at| !at.exists())
                .last()
                .unwrap()
                .to_owned();
            rig.write(&[(path, "evil")]);
            let report = of();
            let named = report.excepted.paths == [path];
            let only = named
                && report
                    .summary
                    .contains(kept.file_name().unwrap().to_str().unwrap());
            assert!(
                report.result != Outcome::Verified || only,
                "{path}: {}",
                report.summary
            );
            match top.is_dir() {
                true => std::fs::remove_dir_all(top).unwrap(),
                false => std::fs::remove_file(top).unwrap(),
            }
            // A link to code of the project's own, and one to nowhere.
            for to in ["../../../../../../a", "evil.js"] {
                let made = kept
                    .ancestors()
                    .take_while(|at| !at.exists())
                    .last()
                    .unwrap()
                    .to_owned();
                std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
                std::os::unix::fs::symlink(to, &kept).unwrap();
                assert_ne!(of().result, Outcome::Verified, "{path} to {to}");
                match made.is_dir() && !made.is_symlink() {
                    true => std::fs::remove_dir_all(made).unwrap(),
                    false => std::fs::remove_file(made).unwrap(),
                }
            }
        }
    }
    assert_eq!(of().result, Outcome::Verified);
}

/// Each answer is kept, and neither the run's line nor an earlier answer is written again.
#[test]
fn an_answer_is_kept_beside_the_run_and_the_last_one_counts() {
    use crate::state::VerifyResult;
    let rig = Rig::new(&[("a", "1")]);
    let run = record(&rig, &[], false);
    let data = rig.at("data");
    let line = std::fs::read(data.join("journal/runs.jsonl")).unwrap();
    let full = journal::find(&data, &run).unwrap().unwrap().id;
    let all = || {
        journal::verifications(&data, &[&full])
            .unwrap()
            .remove(&full)
            .unwrap_or_default()
    };
    assert_eq!(all(), []);
    // A commit or a folder that is not there says nothing of the run.
    assert!(check(&rig, &run, "none").is_err());
    let nowhere = With {
        managers: &managers(None, None),
        network: Err(Offline::Requested),
        stop: &|| false,
    };
    assert!(verify(&data, &run, &rig.at(""), None, nowhere).0.is_err());
    // One nobody waits for is not kept, whatever it found.
    let stopped = With {
        stop: &|| true,
        ..nowhere
    };
    assert!(verify(&data, &run, &rig.at("p"), None, stopped).0.is_err());
    assert_eq!(all(), []);
    check(&rig, &run, "HEAD").unwrap();
    rig.write(&[("a", "2")]);
    rig.commit();
    let report = check(&rig, &run, "HEAD").unwrap();
    let kept = all();
    let results: Vec<_> = kept.iter().map(|one| one.result).collect();
    assert_eq!(results, [VerifyResult::Differs, VerifyResult::Verified]);
    assert!(kept[0].at > kept[1].at && !kept[0].offline);
    let last = &kept[0];
    assert_eq!([kept[0].own_commit, kept[1].own_commit], [false, true]);
    assert_eq!(
        (&last.commit, &last.summary),
        (&Some(report.commit), &report.summary)
    );
    assert_eq!(
        (&last.reasons[0].why[..], last.reasons[0].count),
        ("tracked-differ", 1)
    );
    // With no commit asked for it is the run's own.
    let none = With {
        managers: &managers(None, None),
        network: Err(Offline::Requested),
        stop: &|| false,
    };
    let report = verify(&data, &run, &rig.at("p"), None, none).0.unwrap();
    assert_eq!((report.result, all()[0].offline), (Outcome::Verified, true));
    assert_eq!(
        std::fs::read(data.join("journal/runs.jsonl")).unwrap(),
        line
    );
}

#[test]
fn a_run_that_cannot_be_compared_keeps_why_and_no_text_of_a_secure_one() {
    use crate::state::VerifyResult;
    let rig = Rig::new(&[("SECRET", "1")]);
    let run = record(&rig, &[], true);
    assert!(check(&rig, &run, "HEAD").is_err());
    let data = rig.at("data");
    let full = journal::find(&data, &run).unwrap().unwrap().id;
    let kept = journal::verifications(&data, &[&full])
        .unwrap()
        .remove(&full)
        .unwrap();
    assert_eq!((kept.len(), kept[0].result), (1, VerifyResult::None));
    assert!(kept[0].refusal.as_ref().unwrap().contains("secure"));
    let text = std::fs::read_to_string(data.join("journal/verifications.jsonl")).unwrap();
    assert!(!text.contains("SECRET"), "{text}");
    // Outside any repository there is no commit to go by.
    let bare = Rig::bare();
    bare.write(&[("a", "1")]);
    let run = record(&bare, &[], false);
    let none = With {
        managers: &managers(None, None),
        network: Err(Offline::Requested),
        stop: &|| false,
    };
    let refusal = verify(&bare.at("data"), &run, &bare.at("p"), None, none)
        .0
        .unwrap_err();
    assert!(refusal.reason.contains("no commit"), "{}", refusal.reason);
    let text = std::fs::read_to_string(bare.at("data/journal/verifications.jsonl")).unwrap();
    assert!(
        text.contains(r#""result":"none""#) && text.contains("no commit"),
        "{text}"
    );
}

#[test]
fn the_policy_keeps_the_network_out_and_says_so() {
    let rig = Rig::bare();
    let path = rig.at("policy.json");
    assert_eq!(
        kept_offline(&path, Asker::Client),
        None,
        "no policy says nothing"
    );
    let with = |value: Option<&str>| {
        let mut policy = serde_json::to_value(crate::policy::Policy::default()).unwrap();
        let all = policy.as_object_mut().unwrap();
        value.map(|value| all.insert("verifyNetwork".to_owned(), value.into()));
        std::fs::write(&path, policy.to_string()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        [Asker::Client, Asker::User].map(|asker| kept_offline(&path, asker))
    };
    assert_eq!(with(None), [Some(Offline::NotApproved), None], "as `ask`");
    assert_eq!(with(Some("allow")), [None; 2]);
    assert_eq!(with(Some("ask")), [Some(Offline::NotApproved), None]);
    assert_eq!(with(Some("never")), [Some(Offline::Policy); 2]);
    assert_eq!(with(Some("later")), [Some(Offline::Policy); 2]);
}

/// Class: a commit that is there and is called none, for the form of its repository.
#[test]
fn a_repository_in_a_form_that_is_not_read_is_told_from_one_with_no_commit() {
    for (form, says) in [
        ("--object-format=sha256", "SHA-256"),
        ("--ref-format=reftable", "reftables"),
    ] {
        let rig = Rig::bare();
        rig.write(&[("a", "1")]);
        git(&rig.at("p"), &["init", "-q", form]);
        git(&rig.at("p"), &["add", "-A"]);
        git(&rig.at("p"), &["commit", "-qm", "x"]);
        let of = || {
            let (members, _) = rig.composed(&rig.at("p"), &[]);
            let why = serde_json::to_string(&members.no_commit.unwrap()).unwrap();
            let run = record(&rig, &[], false);
            // The stage says it beside the list.
            let path = rig.at("data/journal/runs.jsonl");
            let text = std::fs::read_to_string(&path).unwrap();
            let told = text.replace(r#""files":{"#, &format!(r#""files":{{"noCommit":{why},"#));
            assert_ne!(told, text);
            std::fs::write(&path, told).unwrap();
            let none = With {
                managers: &managers(None, None),
                network: Err(Offline::Requested),
                stop: &|| false,
            };
            let own = verify(&rig.at("data"), &run, &rig.at("p"), None, none).0;
            let full = git(&rig.at("p"), &["rev-parse", "HEAD"]);
            let by_name = check(&rig, &run, &full);
            // The objects of the second are as in any other, and a whole name needs no reference.
            assert_eq!(by_name.is_ok(), form.starts_with("--ref"), "{by_name:?}");
            let mut all = vec![own.unwrap_err(), check(&rig, &run, "HEAD").unwrap_err()];
            all.extend(by_name.err());
            all.into_iter()
                .map(|refusal| refusal.reason)
                .collect::<Vec<_>>()
        };
        for reason in of() {
            assert!(
                reason.contains("does not read") && reason.contains(says),
                "{form}: {reason}"
            );
        }
        if form.starts_with("--ref") {
            // A reference planted where git says there is none.
            let head = git(&rig.at("p"), &["rev-parse", "HEAD"]);
            let _ = std::fs::remove_file(rig.at("p/.git/refs/heads"));
            std::fs::create_dir_all(rig.at("p/.git/refs/heads")).unwrap();
            std::fs::write(rig.at("p/.git/refs/heads/.invalid"), format!("{head}\n")).unwrap();
            assert!(of()[0].contains(says));
            std::fs::remove_dir_all(rig.at("p/.git/refs/heads")).unwrap();
        }
        git(&rig.at("p"), &["pack-refs", "--all"]);
        for reason in of() {
            assert!(reason.contains(says), "{form}, packed: {reason}");
        }
    }
}

const HASH: &str = "00112233445566778899aabbccddeeff00112233";

/// The names of a manager that no record can have.
fn hostile() -> Vec<String> {
    let long = "m".repeat(33);
    let names = [
        "MARK",
        "",
        &long,
        "npm;kind=intact",
        "a/b",
        "../x",
        "npM",
        "1a",
        "-a",
        "a b",
        "é",
        "a%62",
    ];
    names.map(str::to_owned).to_vec()
}

/// A member of each kind of a package at `at`, which `manager` says the manager of.
fn members_at(at: &str, manager: &str) -> Vec<String> {
    let kinds = ["intact", "unasked", "claimed", "unconfirmed", "altered"];
    let of = |kind| {
        format!("ref:folder:x;state=swh:1:dir:{HASH}#{at};kind={kind}{manager};claims=x@1.0.0")
    };
    kinds.map(of).to_vec()
}

/// Says `packages` in the line of the last run recorded, which the identifier does not cover.
fn say_packages(rig: &Rig, packages: serde_json::Value) {
    let path = rig.at("data/journal/runs.jsonl");
    let text = std::fs::read_to_string(&path).unwrap();
    let last = text.lines().last().unwrap();
    let mut line: serde_json::Value = serde_json::from_str(last).unwrap();
    line["data"]["packages"] = packages;
    std::fs::write(&path, text.replace(last, &line.to_string())).unwrap();
}

/// What is said of the packages of a manager that has these altered, and one link.
fn said(altered: u64) -> serde_json::Value {
    serde_json::json!({
        "intact": 0, "altered": altered, "unconfirmed": 0, "doubted": 0, "loose": 0, "linked": 1,
        "linkedList": [{"path": "link", "target": "src"}],
    })
}

/// The report of a run, and what is kept of it, as JSON.
fn told(rig: &Rig, run: &str) -> [serde_json::Value; 2] {
    let report = check(rig, run, "HEAD").unwrap();
    let kept = std::fs::read_to_string(rig.at("data/journal/verifications.jsonl")).unwrap();
    let kept = serde_json::from_str(kept.lines().last().unwrap()).unwrap();
    [serde_json::to_value(report).unwrap(), kept]
}

/// A project with one package of npm's that is signed, and the members of a run of it.
fn with_a_signed_one() -> (Rig, Vec<String>, serde_json::Value) {
    use crate::packages::npm::tests::Npm;
    let rig = Rig::new(&[("src/x", "1"), (".gitignore", "node_modules\n")]);
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &[], true);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-qm", "lock"]);
    let (members, packages) = rig.composed(&rig.at("p"), &[]);
    (rig, members.list, serde_json::to_value(packages).unwrap())
}

/// Class: a count that an older record does not have, or that no run can have, and a panic or a wrong sum of it.
#[test]
fn what_the_record_says_was_left_out_is_told_for_all_managers_together() {
    let (rig, clean, packages) = with_a_signed_one();
    let run = record_members(&rig, clean, false);
    let told_of = |counts: [Option<u64>; 2]| {
        let mut all = packages.clone();
        all["later"] = said(0);
        for (name, count) in ["npm", "later"].iter().zip(counts) {
            if let Some(count) = count {
                all[name]["unneeded"] = count.into();
            }
        }
        say_packages(&rig, all);
        let [report, kept] = told(&rig, &run);
        assert_eq!(report["result"], "verified", "{report}");
        assert_eq!(report["summary"], kept["summary"]);
        let summary = report["summary"].as_str().unwrap().to_owned();
        (report["unneeded"].as_u64(), summary)
    };
    let (count, summary) = told_of([None, None]);
    assert_eq!(count, None);
    assert!(!summary.contains("left out"), "{summary}");
    for (counts, all, says) in [
        ([Some(1), None], 1, "1 path a build does not need left out"),
        (
            [Some(1), Some(2)],
            3,
            "3 paths a build does not need left out",
        ),
        (
            [Some(u64::MAX), Some(2)],
            u64::MAX,
            "18446744073709551615 paths a build does not need left out",
        ),
    ] {
        let (count, summary) = told_of(counts);
        assert_eq!(count, Some(all));
        let first = format!("verified, {says}, packages: 1 npm signed: ");
        assert!(summary.starts_with(&first), "{summary}");
    }
}

/// Class: a package manager read in the place of another, or not at all. One that is not known here is neither proved nor asked about.
#[test]
fn the_packages_of_two_managers_are_told_apart() {
    use serde_json::json;
    let (rig, clean, packages) = with_a_signed_one();
    let run = record_members(&rig, clean.clone(), false);
    let [report, kept] = told(&rig, &run);
    assert_eq!(report["result"], "verified", "{report}");
    let signed = json!({"npm": {"signed": 1}});
    assert_eq!((&report["vouched"], &kept["vouched"]), (&signed, &signed));
    assert_eq!(report["signatures"]["npm"]["signed"], 1);

    let mut members = members_at("vendor/x", ";manager=later");
    members.push(format!(
        "ref:pkg:later/x@1.0.0;state=swh:1:dir:{HASH};corpus=vendor/x/Later.toml"
    ));
    for member in members {
        let run = record_members(&rig, [clean.clone(), vec![member.clone()]].concat(), false);
        let [report, kept] = told(&rig, &run);
        let (result, why, word) = match member.contains("kind=altered") {
            true => ("differs", "packages-altered", "contradicted"),
            false => ("unconfirmed", "packages-unproven", "none"),
        };
        assert_eq!(report["result"], result, "{member}");
        let why = json!([{"why": why, "count": 1, "manager": "later"}]);
        assert_eq!((&report["reasons"], &kept["reasons"]), (&why, &why));
        let vouched = json!({"npm": {"signed": 1}, "later": {word: 1}});
        assert_eq!((&report["vouched"], &kept["vouched"]), (&vouched, &vouched));
        assert_eq!(report["signatures"].get("later"), None);
        let summary = report["summary"].as_str().unwrap();
        assert!(summary.contains(" 1 later package "), "{summary}");
        assert!(!summary.contains("public registry"), "{summary}");
        // The counts beside the list say nothing for it.
        say_packages(&rig, json!({"npm": packages["npm"], "later": said(0)}));
        assert_eq!(told(&rig, &run)[0]["result"], result, "{member}");
    }

    // The commit has it as it ran, and still nothing is known of one.
    let src = git(&rig.at("p"), &["rev-parse", "HEAD:src"]);
    for (manager, result) in [("npm", "verified"), ("later", "unconfirmed")] {
        let member = members_at("src", &format!(";manager={manager}")).remove(0);
        let member = member.replace(HASH, &src);
        let run = record_members(&rig, [clean.clone(), vec![member]].concat(), false);
        assert_eq!(told(&rig, &run)[0]["result"], result, "{manager}");
    }

    // One reason for each manager, by its name, and what differs first.
    let all = [
        clean,
        members_at("vendor/y", ";manager=later")[3..].to_vec(),
        members_at("node_modules/b", ";manager=npm")[3..].to_vec(),
    ];
    let mut all = all.concat();
    for (n, member) in all.iter_mut().enumerate() {
        *member = member.replace("vendor/y;", &format!("vendor/{n};"));
        *member = member.replace("node_modules/b;", &format!("node_modules/{n};"));
    }
    let run = record_members(&rig, all, false);
    let [report, _] = told(&rig, &run);
    let why = json!([
        {"why": "packages-altered", "count": 1, "manager": "later"},
        {"why": "packages-altered", "count": 1, "manager": "npm"},
        {"why": "packages-unproven", "count": 1, "manager": "later"},
        {"why": "packages-unproven", "count": 1, "manager": "npm"},
    ]);
    assert_eq!(report["reasons"], why);
}

/// Class: a package whose manager is not told, or told by what is no name of one.
#[test]
fn a_package_whose_manager_has_no_name_is_refused() {
    let managers = managers(None, None);
    let read = |member: &str| read_member(member, false, &managers, &mut Content::default());
    let named = |name: &str| members_at("d/x", &format!(";manager={name}"));
    let pkg = |name: &str, file: &str| {
        format!("ref:pkg:{name}/x@1.0.0;state=swh:1:dir:{HASH};corpus={file}")
    };
    for name in ["npm", "later", &"m".repeat(32), "a.b+c-9"] {
        for member in named(name) {
            assert!(read(&member).is_some(), "{member}");
        }
    }
    assert!(read(&pkg("npm", "d/package.json")).is_some());
    assert!(read(&pkg("later", "d/Later.toml")).is_some());
    let mut bad = members_at("d/x", "");
    for name in hostile() {
        bad.extend(named(&name));
        // There the name ends at the first slash.
        if name != "a/b" {
            bad.push(pkg(&name, "d/package.json"));
        }
    }
    // One that its manager does not name a package by, and one of no folder.
    bad.extend(["d/Cargo.toml", "package.json", "d/xpackage.json"].map(|f| pkg("npm", f)));
    bad.push(pkg("later", "Later.toml"));
    for member in bad {
        assert!(read(&member).is_none(), "{member}");
    }
    // In a line it is of a form that is not known.
    let rig = Rig::new(&[("a", "1")]);
    let run = record_members(
        &rig,
        [vec![rig.head()], members_at("d/x", "")].concat(),
        false,
    );
    assert_eq!(check(&rig, &run, "HEAD").unwrap_err().reason, UNKNOWN_FORM);
}

/// Class: a link that is said to lead into the project, and that the run had otherwise. What is said of it beside the list counts only as the
/// list or the run's own commit has it.
#[test]
fn a_link_leads_where_the_list_or_the_runs_commit_says() {
    use serde_json::json;
    let rig = Rig::new(&[("src/x", "1"), ("d/y", "1")]);
    let link = |target: &str, path: &str| {
        std::os::unix::fs::symlink(target, rig.at("p").join(path)).unwrap();
    };
    link("/etc", "out");
    link("src", "in");
    link("../src", "d/in");
    rig.commit();
    let run = record_members(&rig, vec![rig.head()], false);
    let own = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    let whole = git(&rig.at("p"), &["rev-parse", "HEAD^{tree}"]);
    for path in ["out", "in", "d/in"] {
        std::fs::remove_file(rig.at("p").join(path)).unwrap();
    }
    rig.commit();
    let says = |all: &[(&str, &str)]| {
        let all = all.iter();
        let list: Vec<_> = all
            .map(|(path, target)| json!({"path": path, "target": target}))
            .collect();
        let mut said = said(0);
        said["linked"] = json!(list.len());
        said["linkedList"] = json!(list);
        say_packages(&rig, json!({"npm": said}));
    };
    let result = |run: &str, commit: &str| check(&rig, run, commit).unwrap().result;
    let good = [("in", "src"), ("d/in", "../src")];
    let bad = [("in", "src"), ("d/in", "../src"), ("out", "src")];
    says(&good);
    assert_eq!(result(&run, &own), Outcome::Verified);
    // What the later commit does not have is a link to a folder it has, and one that leads out of the project.
    for all in [&good[..], &bad] {
        says(all);
        assert_eq!(result(&run, "HEAD"), Outcome::Unconfirmed, "{all:?}");
    }
    let report = |all: &[(&str, &str)]| {
        says(all);
        let report = check(&rig, &run, "HEAD").unwrap();
        let why = report.reasons.iter().map(|r| (r.why, r.count));
        why.collect::<Vec<_>>()
    };
    assert_eq!(report(&good), [(Why::OtherFiles, 1)]);
    assert_eq!(report(&bad), [(Why::WorkspacesUnknown, 1)]);
    let none = [bad[0], bad[1], bad[2], ("gone", "src"), ("d", "src")];
    assert_eq!(report(&none), [(Why::WorkspacesUnknown, 3)]);

    // A run whose one member is the hash of all of it.
    let root = format!("ref:folder:x;state=swh:1:dir:{whole}");
    let run = record_members(&rig, vec![root], false);
    says(&good);
    assert_eq!(result(&run, &own), Outcome::Verified);
    says(&[("out", "src")]);
    assert_eq!(result(&run, &own), Outcome::Unconfirmed);
    // Of another tree, which the repository may not have, nothing more is told than that it differs.
    let root = format!("ref:folder:x;state=swh:1:dir:{HASH}");
    let run = record_members(&rig, vec![root], false);
    says(&bad);
    let report = check(&rig, &run, &own).unwrap();
    let why: Vec<_> = report.reasons.iter().map(|r| (r.why, r.count)).collect();
    assert_eq!(why, [(Why::FoldersDiffer, 1)]);
}

/// A member of the links that `manager` is said to have put in the folder `at`.
fn links_at(at: &str, manager: &str) -> String {
    format!("ref:folder:x;state=swh:1:dir:{HASH}#{at};kind=links{manager}")
}

/// Class: files that only a manager which is not known here speaks for. What it calls its own work is not judged by this version.
#[test]
fn the_links_of_a_manager_that_is_not_known_are_without_proof() {
    use serde_json::json;
    let (rig, clean, _) = with_a_signed_one();
    let with = |more: Vec<String>| {
        let run = record_members(&rig, [clean.clone(), more].concat(), false);
        told(&rig, &run)
    };
    let [report, _] = with(vec![links_at("vendor", ";manager=npm")]);
    assert_eq!(report["result"], "verified", "{report}");
    let [report, kept] = with(vec![links_at("vendor", ";manager=later")]);
    assert_eq!(report["result"], "unconfirmed", "{report}");
    let why = json!([{"why": "packages-unproven", "count": 1, "manager": "later"}]);
    assert_eq!((&report["reasons"], &kept["reasons"]), (&why, &why));
    let vouched = json!({"npm": {"signed": 1}, "later": {"none": 1}});
    assert_eq!(report["vouched"], vouched);
}

/// Class: a file told as in a package that has the name which is shown in the place of its folder's, one that is no text.
#[test]
fn a_file_in_a_folder_whose_name_is_no_text_is_in_no_package() {
    let managers = managers(None, None);
    let mut content = Content::default();
    for folder in ["a", "\u{fffd}"] {
        let one = Asked {
            manager: "npm",
            package: Package {
                name: "x".to_owned(),
                version: "1.0.0".to_owned(),
            },
            id: [7; 20],
            may_ask: true,
            at_host: false,
        };
        let at = format!("node_modules/{folder}").into_bytes();
        content.named.insert(at, one);
    }
    let of = |folder: &[u8]| {
        let mut paths = Paths::default();
        paths.add(&[b"node_modules/", folder, b"/.DS_Store"].concat());
        excepted(&paths, &content, &managers)
    };
    assert!(of(b"a").contains("x@1.0.0 + .DS_Store"), "{}", of(b"a"));
    assert!(!of(b"\xff").contains("x@1.0.0"), "{}", of(b"\xff"));
}

/// Class: a word that a later version adds to say what makes an answer worse, passed over by this one.
#[test]
fn a_member_with_a_word_that_is_not_known_is_refused() {
    let managers = managers(None, None);
    let read = |member: &str, first| {
        read_member(member, first, &managers, &mut Content::default()).is_some()
    };
    let file = |end: &str| format!("ref:folder:x;state=swh:1:cnt:{HASH}#d/x{end}");
    let dir = |end: &str| format!("ref:folder:x;state=swh:1:dir:{HASH}{end}");
    let pkg = format!("ref:pkg:npm/x@1.0.0;state=swh:1:dir:{HASH};corpus=d/package.json");
    let git = |end: &str| format!("ref:folder:x;state=git:{HASH}{end}");
    let absent = "ref:folder:x;state=none#d/x;kind=absent".to_owned();
    let mut good: Vec<_> = ["", ";kind=exec", ";kind=link", ";kind=tolerated"]
        .map(|end| (file(end), false))
        .into();
    good.extend([
        (absent, false),
        (dir("#d;kind=dir"), false),
        (links_at("d", ";manager=npm"), false),
        (pkg.clone(), false),
        (dir(""), true),
        (git(""), true),
        (git("#d;kind=base"), true),
    ]);
    good.extend(
        members_at("d/x", ";manager=npm")
            .into_iter()
            .map(|m| (m, false)),
    );
    for (member, first) in good {
        assert!(read(&member, first), "{member}");
        let (subject, fragment) = match member.split_once('#') {
            Some((subject, fragment)) => (subject, format!("#{fragment}")),
            None => (&member[..], String::new()),
        };
        for later in ["later=yes", "lang=en", "vet=no"] {
            let qualifier = format!("{subject};{later}{fragment}");
            assert!(!read(&qualifier, first), "{qualifier}");
            if !fragment.is_empty() {
                let refinement = format!("{member};{later}");
                assert!(!read(&refinement, first), "{refinement}");
            }
        }
    }
    for bad in [
        // Of another kind than the one that has it.
        file(";manager=npm"),
        file(";kind=exec;claims=x@1.0.0"),
        dir("#d;kind=dir;manager=npm"),
        links_at("d", ";manager=npm;claims=x@1.0.0"),
        // A name of a host's that says something more of itself.
        format!("{pkg}#y"),
        format!("{pkg}#y;kind=altered"),
        format!("{pkg}#y;kind=altered;manager=npm"),
        format!("ref:pkg:npm/x@1.0.0;state=swh:1:dir:{HASH}#d;kind=dir"),
        // Links of nobody, or of what is no name of a manager.
        links_at("d", ""),
        links_at("d", ";manager=MARK"),
        links_at("d", ";manager=a/b"),
    ] {
        assert!(!read(&bad, false), "{bad}");
    }
}

/// Class: counts beside the list, which nothing covers, that make an answer better, or break it.
#[test]
fn what_is_said_beside_the_list_only_worsens_an_answer() {
    use serde_json::json;
    let (rig, clean, packages) = with_a_signed_one();
    let altered = members_at("vendor/x", ";manager=later").remove(4);
    let run = record_members(&rig, [clean.clone(), vec![altered]].concat(), false);
    for said in [
        json!({"later": said(0)}),
        json!({}),
        json!({"npm": said(0)}),
    ] {
        say_packages(&rig, said.clone());
        assert_eq!(told(&rig, &run)[0]["result"], "differs", "{said}");
    }
    let run = record_members(&rig, clean.clone(), false);
    say_packages(&rig, packages);
    assert_eq!(told(&rig, &run)[0]["result"], "verified");
    for (manager, altered) in [("npm", 1), ("later", 3), ("later", u64::MAX)] {
        say_packages(&rig, json!({manager: said(altered), "z": said(0)}));
        let [report, _] = told(&rig, &run);
        assert_eq!(report["result"], "differs");
        let why = json!({"why": "packages-altered", "count": altered, "manager": manager});
        assert_eq!(report["reasons"][0], why);
        assert_eq!(report["vouched"][manager]["contradicted"], altered);
    }
    // A link that only a manager that is not known here speaks for.
    let link = crate::repo::hex(&object("blob", b"src").unwrap());
    let link = format!("ref:folder:x;state=swh:1:cnt:{link}#link;kind=link");
    let run = record_members(&rig, [clean.clone(), vec![link]].concat(), false);
    say_packages(&rig, json!({"npm": said(0)}));
    assert_eq!(told(&rig, &run)[0]["result"], "verified");
    say_packages(&rig, json!({"later": said(0)}));
    assert_eq!(told(&rig, &run)[0]["result"], "unconfirmed");
    // Names that are none, and more of them than there can be.
    let run = record_members(&rig, clean.clone(), false);
    for name in hostile() {
        say_packages(&rig, json!({name.clone(): said(0)}));
        let refusal = check(&rig, &run, "HEAD").unwrap_err();
        assert_eq!(refusal.reason, UNKNOWN_FORM, "{name:?}");
    }
    let many: serde_json::Map<_, _> = (0..1000).map(|n| (format!("m{n}"), said(1))).collect();
    say_packages(&rig, many.into());
    assert!(check(&rig, &run, "HEAD").is_err());
    let many =
        (0..1000).flat_map(|n| members_at(&format!("v/{n}"), &format!(";manager=m{n}")).pop());
    let run = record_members(&rig, clean.iter().cloned().chain(many).collect(), false);
    assert!(check(&rig, &run, "HEAD").is_err());

    // Eight managers at most, by the members and beside them, and eight settings for one.
    let is_read = |run: &str| check(&rig, run, "HEAD").is_ok();
    for (count, read) in [(8, true), (9, false)] {
        let named = |n| format!("m{n}");
        let each = (0..count).flat_map(|n| members_at(&format!("v/{n}"), ";manager=m").pop());
        let each = each
            .enumerate()
            .map(|(n, m)| m.replace("=m;", &format!("={};", named(n))));
        let run = record_members(&rig, [vec![rig.head()], each.collect()].concat(), false);
        assert_eq!(is_read(&run), read, "{count} by the members");
        let run = record_members(&rig, clean.clone(), false);
        let all: serde_json::Map<_, _> = (0..count).map(|n| (named(n), said(0))).collect();
        say_packages(&rig, all.into());
        assert_eq!(is_read(&run), read, "{count} beside them");
        let mut one = said(0);
        one["settings"] = json!((0..count).map(named).collect::<Vec<_>>());
        say_packages(&rig, json!({"npm": one}));
        assert_eq!(is_read(&run), read, "{count} settings");
    }
}

/// The sentence with one manager is as in the tests above; with more, each part says whose it is.
#[test]
fn the_sentence_says_whose_the_packages_are_when_there_are_several_managers() {
    let one = |signed, unproven: &[(Unproven, u64)]| Signatures {
        signed,
        unproven: unproven.iter().copied().collect(),
        ..Default::default()
    };
    let says = |result, all: Vec<(&str, Signatures)>, said: &BTreeMap<String, Said>| {
        let all = all.into_iter().map(|(name, one)| (name.to_owned(), one));
        let signatures: BTreeMap<_, Signatures> = all.collect();
        let signed = signatures.iter().filter(|(_, one)| one.signed > 0);
        let signed =
            signed.map(|(name, one)| (name.clone(), [("signed".into(), one.signed)].into()));
        let report = Report {
            result,
            vouched: signed.collect(),
            signatures,
            ..Default::default()
        };
        summary(&report, 0, "", said, 0, false, "")
    };
    let none = BTreeMap::new();
    for (names, whose) in [
        (&["npm"][..], "1 npm signed"),
        (&["b", "npm"], "1 b signed, 1 npm signed"),
        (&["b", "c", "npm"], "1 b signed, 1 c signed, 1 npm signed"),
    ] {
        let all = names.iter().map(|name| (*name, one(1, &[]))).collect();
        let says = says(Outcome::Verified, all, &none);
        let first = format!(
            "verified, packages: {whose}: every file is the commit's or of one of these packages. "
        );
        assert!(says.starts_with(&first), "{says}");
        for name in names {
            let each = format!(" {name} packages with {name}'s signature: 1.");
            assert!(says.contains(&each), "{says}");
        }
    }
    let lost = [(Unproven::Unreachable, 2)];
    let alone = says(Outcome::Unconfirmed, vec![("npm", one(0, &lost))], &none);
    let want = " Without proof: 2 of which the registry could not be reached. ";
    assert!(alone.contains(want), "{alone}");
    let unknown = Said {
        unknown: 1,
        ..Default::default()
    };
    let said = BTreeMap::from([("later".to_owned(), unknown)]);
    let both = says(Outcome::Unconfirmed, vec![("npm", one(0, &lost))], &said);
    let want = " Without proof: of later, 1 of a package manager this version does not know; \
        of npm, 2 of which the registry could not be reached. ";
    assert!(both.contains(want), "{both}");
}

/// The word on `a@1.0.0` of a registry that signed what `cache` has there.
fn word_on_a(cache: &Path) -> String {
    let a = package_of("a@1.0.0").unwrap();
    let manager = managers(None, None);
    let host = manager.get("npm").unwrap().adapter().host().unwrap();
    let url = host
        .word_at(&crate::packages::tests::files(&[]), &a)
        .url()
        .unwrap();
    match crate::signed::tests::honest(cache)(&[url]).remove(0) {
        signed::Answer::Text(text) => text,
        _ => panic!("it has the archive"),
    }
}

/// Class: a package that a project had npm take from elsewhere. The lockfile, which the commit has, the cache and the installed files agree on one
/// archive, and npm signed another under that name and version.
#[test]
fn a_package_that_npms_signature_contradicts_differs() {
    use crate::packages::npm::tests::{Npm, archive, integrity};
    use serde_json::json;
    // The registry that signed the other archive has a cache of its own.
    let elsewhere = Rig::bare();
    let manifest = br#"{"name":"a","version":"1.0.0"}"#;
    let file = tar::EntryType::Regular;
    let published = archive(&[
        ("package/package.json", file, 0o644, manifest),
        ("package/index.js", file, 0o644, b"good"),
    ]);
    let url = crate::packages::npm::signatures::url_of(&package_of("a@1.0.0").unwrap());
    Npm::new(&elsewhere).cache(&url, &published);
    let word = word_on_a(&elsewhere.at("npm"));

    let rig = Rig::new(&[("src/x", "1"), (".gitignore", "node_modules\n")]);
    let npm = Npm::new(&rig);
    let evil = [("index.js".to_owned(), "evil".to_owned())];
    npm.install("node_modules/a", "a", "1.0.0", &evil, true);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-qm", "lock"]);
    let run = record(&rig, &[], false);
    let cache = rig.at("npm");
    let ask = |text: Option<String>| {
        let asked = std::cell::Cell::new(0);
        let answer = |urls: &[crate::packages::address::Url]| -> Vec<signed::Answer> {
            asked.set(asked.get() + urls.len());
            let text = text.as_ref().unwrap();
            let one = |_| signed::Answer::Text(text.clone());
            urls.iter().map(one).collect()
        };
        let with = With {
            managers: &managers(Some(&cache), None),
            network: match text.is_some() {
                true => Ok(signed::Network {
                    ask: &answer,
                    fetch: &|_| None,
                }),
                false => Err(Offline::Requested),
            },
            stop: &|| false,
        };
        let (report, kept) = verify(&rig.at("data"), &run, &rig.at("p"), None, with);
        let report = serde_json::to_value(report.unwrap()).unwrap();
        (report, kept.unwrap(), asked.get())
    };
    let differs = |report: &serde_json::Value, kept: &Verification| {
        assert_eq!(report["result"], "differs", "{report}");
        let why = json!([{"why": "packages-not-signed", "manager": "npm", "count": 1}]);
        assert_eq!(report["reasons"], why);
        assert_eq!(report["vouched"], json!({"npm": {"contradicted": 1}}));
        let signatures = &report["signatures"]["npm"];
        assert_eq!(
            (&signatures["signed"], &signatures["otherInCache"]),
            (&json!(0), &json!(1))
        );
        assert_eq!(signatures["other"]["paths"], json!(["node_modules/a"]));
        assert_eq!(kept.result, VerifyResult::Differs);
    };

    // Whoever signed what the cache has would have it verified: nothing on this machine is against it.
    let (report, ..) = ask(Some(word_on_a(&cache)));
    assert_eq!(report["result"], "verified", "{report}");
    assert_eq!(report["packages"]["npm"]["intact"], 1);

    let (report, kept, asked) = ask(Some(word.clone()));
    assert_eq!(asked, 1);
    differs(&report, &kept);

    // Nobody was asked, so nothing is known against it. It is what the commit asked for, and is not called signed.
    let (report, kept, _) = ask(None);
    assert_eq!(report["result"], "verified", "{report}");
    assert_eq!(report["vouched"], json!({"npm": {"locked": 1}}));
    assert_eq!(report["signatures"]["npm"]["signed"], 0);
    assert_eq!(
        report["signatures"]["npm"]["unproven"],
        json!({"offline": 1})
    );
    assert_eq!(report["offlineBecause"], "requested");
    let summary = report["summary"].as_str().unwrap();
    let first = "verified, packages: 1 npm locked, their signatures not asked: every file is the commit's or of one of these packages. ";
    assert!(summary.starts_with(first), "{summary}");
    assert!(!summary.contains("npm's signature"), "{summary}");
    assert!(!summary.contains(" signed"), "{summary}");
    assert_eq!(kept.result, VerifyResult::Verified);
    // That answer does not hide the one before it.
    let full = journal::find(&rig.at("data"), &run).unwrap().unwrap().id;
    let all = journal::verifications(&rig.at("data"), &[&full]).unwrap();
    let stands = Verification::standing(&all[&full]).unwrap();
    assert_eq!(stands.result, VerifyResult::Differs);

    // npm's own cache has the registry's word on it, with the signature.
    let one: serde_json::Value = serde_json::from_str(&word).unwrap();
    let all = json!({"name": "a", "versions": {"1.0.0": one}}).to_string();
    let registry = crate::packages::npm::signatures::REGISTRY;
    npm.cache(&format!("{registry}/a"), all.as_bytes());
    let (report, kept, _) = ask(None);
    differs(&report, &kept);
    assert_eq!(integrity(&published), one["dist"]["integrity"]);
}

/// Class: one package answered in two ways, by what the user's cache happens to have. An empty folder more is a difference when the archive is at
/// hand as the run starts, and is nowhere in the record when it is not.
#[test]
fn an_empty_folder_in_a_package_is_told_without_the_archive_too() {
    let (rig, ..) = with_a_signed_one();
    std::fs::create_dir(rig.at("p/node_modules/a/empty")).unwrap();
    let run = record(&rig, &[], false);
    assert_eq!(check(&rig, &run, "HEAD").unwrap().result, Outcome::Differs);
    std::fs::rename(rig.at("npm"), rig.at("away")).unwrap();
    let run = record(&rig, &[], false);
    std::fs::rename(rig.at("away"), rig.at("npm")).unwrap();
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_ne!(report.result, Outcome::Verified, "{}", report.summary);
}

/// Class: the same, of a package that the commit tracks, and of a folder with nothing but what is let through.
#[test]
fn a_folder_more_with_no_file_in_a_package_never_leaves_a_run_verified() {
    use crate::packages::npm::tests::FINDER;
    let of = |tracked: bool, more: &dyn Fn(&Rig), away: bool| {
        let (rig, ..) = with_a_signed_one();
        if tracked {
            rig.commit();
        }
        more(&rig);
        if away {
            std::fs::rename(rig.at("npm"), rig.at("away")).unwrap();
        }
        let run = record(&rig, &[], false);
        if away {
            std::fs::rename(rig.at("away"), rig.at("npm")).unwrap();
        }
        check(&rig, &run, "HEAD").unwrap()
    };
    let folder = |path: &'static str| {
        move |rig: &Rig| std::fs::create_dir_all(rig.at("p/node_modules/a").join(path)).unwrap()
    };
    let finder = |rig: &Rig| rig.write(&[("node_modules/a/more/.DS_Store", FINDER)]);
    let all: [&dyn Fn(&Rig); 4] = [
        &folder("empty"),
        &folder("empty/deep/er"),
        &finder,
        &|rig: &Rig| {
            finder(rig);
            folder("more/deep")(rig);
            folder("more-")(rig);
        },
    ];
    for tracked in [false, true] {
        assert_eq!(of(tracked, &|_| (), true).result, Outcome::Verified);
        for (n, more) in all.iter().enumerate() {
            let report = of(tracked, more, true);
            let what = format!("{n}, tracked: {tracked}: {}", report.summary);
            assert_eq!(report.result, Outcome::Unconfirmed, "{what}");
            let why: Vec<_> = report.reasons.iter().map(|r| r.why).collect();
            assert_eq!(why, [Why::OtherFiles], "{what}");
            assert_eq!(of(tracked, more, false).result, Outcome::Differs, "{what}");
        }
    }
}

/// The report of `run` against `commit` at `project`, over `network`.
fn asked_over(
    rig: &Rig,
    run: &str,
    project: &Path,
    commit: Option<&str>,
    network: Result<signed::Network, Offline>,
) -> serde_json::Value {
    let cache = rig.at("npm");
    let with = With {
        managers: &managers(Some(&cache), None),
        network,
        stop: &|| false,
    };
    let (report, kept) = verify(&rig.at("data"), run, project, commit, with);
    let report = serde_json::to_value(report.unwrap()).unwrap();
    let kept = serde_json::to_value(kept.unwrap()).unwrap();
    for field in ["result", "vouched", "outsideLockfile", "summary"] {
        assert_eq!(kept[field], report[field]);
    }
    report
}

fn offline(rig: &Rig, run: &str, commit: Option<&str>) -> serde_json::Value {
    asked_over(rig, run, &rig.at("p"), commit, Err(Offline::Requested))
}

/// The lockfile of a project, changed.
fn relock(rig: &Rig, change: impl Fn(&mut serde_json::Value)) {
    let path = rig.at("p/package-lock.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lock = serde_json::from_str(&text).unwrap();
    change(&mut lock);
    std::fs::write(&path, lock.to_string()).unwrap();
}

/// Class: a package called locked that the commit did not ask for. Each way in which a lockfile gives no step.
#[test]
fn a_lockfile_that_is_not_the_commits_or_does_not_name_the_package_gives_no_step() {
    use serde_json::json;
    type Spoil = fn(&Rig);
    let entry = "node_modules/a";
    let track = |rig: &Rig| {
        git(&rig.at("p"), &["add", "-A"]);
        git(&rig.at("p"), &["commit", "-qm", "x", "--allow-empty"]);
    };
    // What is done before the lockfile is committed, what after, and whether the lockfile is one the package has for itself.
    let cases: &[(&str, Spoil, Spoil)] = &[
        (
            "changed since, by a blank",
            |_| (),
            |rig| {
                let path = rig.at("p/package-lock.json");
                let text = std::fs::read_to_string(&path).unwrap();
                std::fs::write(path, format!("{text}\n")).unwrap();
            },
        ),
        (
            "not tracked",
            |_| (),
            |rig| {
                git(&rig.at("p"), &["rm", "-q", "--cached", "package-lock.json"]);
                git(&rig.at("p"), &["commit", "-qm", "x"]);
            },
        ),
        (
            "a link",
            |rig| {
                std::fs::rename(rig.at("p/package-lock.json"), rig.at("p/real.json")).unwrap();
                std::os::unix::fs::symlink("real.json", rig.at("p/package-lock.json")).unwrap();
            },
            |_| (),
        ),
        (
            "in the package",
            |rig| {
                let own = rig.at("p/node_modules/a/package-lock.json");
                std::fs::copy(rig.at("p/package-lock.json"), own).unwrap();
                relock(rig, |lock| lock["packages"] = json!({}));
            },
            |_| (),
        ),
        (
            "in another folder",
            |rig| {
                std::fs::rename(
                    rig.at("p/package-lock.json"),
                    rig.at("p/src/package-lock.json"),
                )
                .unwrap();
            },
            |_| (),
        ),
        (
            "nearer, and it does not name it",
            |rig| {
                std::fs::create_dir(rig.at("p/sub")).unwrap();
                std::fs::rename(rig.at("p/node_modules"), rig.at("p/sub/node_modules")).unwrap();
                relock(rig, |lock| {
                    let own = lock["packages"]["node_modules/a"].take();
                    lock["packages"] = json!({"sub/node_modules/a": own});
                });
                rig.write(&[("sub/package-lock.json", "{\"packages\":{}}")]);
            },
            |_| (),
        ),
        (
            "with no hash",
            |rig| {
                relock(rig, |lock| {
                    let own = lock["packages"]["node_modules/a"].as_object_mut();
                    own.unwrap().remove("integrity");
                });
            },
            |_| (),
        ),
        (
            "with a hash of another kind",
            |rig| {
                relock(rig, |lock| {
                    let of = "sha1-9H3xFfzKDJlYLxxH3uCCvpPbC+w=";
                    lock["packages"]["node_modules/a"]["integrity"] = json!(of);
                });
            },
            |_| (),
        ),
        (
            "with two hashes",
            |rig| {
                relock(rig, |lock| {
                    let own = &mut lock["packages"]["node_modules/a"]["integrity"];
                    *own = json!(format!("{0} {0}", own.as_str().unwrap()));
                });
            },
            |_| (),
        ),
        (
            "as a workspace",
            |rig| {
                relock(rig, |lock| {
                    lock["packages"]["node_modules/a"]["link"] = json!(true)
                });
            },
            |_| (),
        ),
    ];
    for (what, before, after) in cases {
        let (rig, ..) = with_a_signed_one();
        before(&rig);
        track(&rig);
        after(&rig);
        assert!(rig.at("p").join(entry).exists() || rig.at("p/sub").exists());
        let run = record(&rig, &[], false);
        for commit in [None, Some("HEAD")] {
            let report = offline(&rig, &run, commit);
            assert_ne!(report["result"], "verified", "{what}: {report}");
            assert_eq!(report["vouched"], json!({"npm": {"none": 1}}), "{what}");
            let summary = report["summary"].as_str().unwrap();
            assert!(!summary.contains("locked"), "{what}: {summary}");
        }
        // Whoever signs it vouches for it all the same, and it is counted apart.
        let report = serde_json::to_value(check(&rig, &run, "HEAD").unwrap()).unwrap();
        if report["vouched"]["npm"]["signed"] == 1 {
            assert_eq!(report["outsideLockfile"], json!({"npm": 1}), "{what}");
        } else {
            assert_eq!(report["outsideLockfile"], json!({}), "{what}");
        }
    }
}

/// The lockfile is the one the commit asked for has, whichever commit that is, and wherever the project is in its repository.
#[test]
fn a_package_is_locked_by_the_commit_that_is_asked_for() {
    use serde_json::json;
    let (rig, ..) = with_a_signed_one();
    let head = || git(&rig.at("p"), &["rev-parse", "HEAD"]);
    let locked = json!({"npm": {"locked": 1}});
    let first = head();
    let run = record(&rig, &[], false);
    let report = offline(&rig, &run, None);
    assert_eq!(report["result"], "verified", "{report}");
    assert_eq!(report["vouched"], locked);
    assert_eq!(report["outsideLockfile"], json!({}));
    assert_eq!(report["offlineBecause"], "requested");
    let first_line = "verified, packages: 1 npm locked, their signatures not asked: every file is the commit's or of one of these packages. ";
    let summary = report["summary"].as_str().unwrap();
    assert!(summary.starts_with(first_line), "{summary}");
    assert!(!summary.contains("Without proof"), "{summary}");
    // A commit with another lockfile, and one after it that has this one again.
    let text = std::fs::read_to_string(rig.at("p/package-lock.json")).unwrap();
    rig.write(&[("package-lock.json", &format!("{text}\n"))]);
    git(&rig.at("p"), &["commit", "-qam", "other"]);
    let other = head();
    rig.write(&[("package-lock.json", &text), ("src/y", "1")]);
    git(&rig.at("p"), &["add", "src/y"]);
    git(&rig.at("p"), &["commit", "-qam", "again"]);
    for (commit, vouched) in [
        (&first, &locked),
        (&other, &json!({"npm": {"none": 1}})),
        (&head(), &locked),
    ] {
        let report = offline(&rig, &run, Some(commit));
        assert_eq!(&report["vouched"], vouched, "{commit}");
    }
    // Run with a lockfile of its own, which a later commit has.
    rig.write(&[("package-lock.json", &format!("{text} "))]);
    let run = record(&rig, &[], false);
    assert_eq!(
        offline(&rig, &run, None)["vouched"],
        json!({"npm": {"none": 1}})
    );
    git(&rig.at("p"), &["commit", "-qam", "as it ran"]);
    let report = offline(&rig, &run, Some("HEAD"));
    assert_eq!(report["vouched"], locked);
    assert_eq!(report["result"], "verified", "{report}");

    // A project that is a folder of its repository.
    for path in ["package-lock.json", "node_modules", ".gitignore"] {
        std::fs::create_dir_all(rig.at("p/sub dir")).unwrap();
        std::fs::rename(rig.at("p").join(path), rig.at("p/sub dir").join(path)).unwrap();
    }
    git(&rig.at("p"), &["add", "-A"]);
    git(&rig.at("p"), &["commit", "-qm", "moved"]);
    let project = rig.at("p/sub dir");
    let (members, packages) = rig.composed(&project, &[]);
    let run = record_with(&rig, members.list, packages, FilesRead::default(), false);
    let report = asked_over(&rig, &run, &project, None, Err(Offline::Requested));
    assert_eq!(report["vouched"], locked, "{report}");
    assert_eq!(report["result"], "verified");
}

/// A run that started from no commit asked for no archive, whatever it is compared with.
#[test]
fn a_run_with_no_commit_has_no_package_that_is_locked() {
    use serde_json::json;
    let (rig, ..) = with_a_signed_one();
    std::fs::rename(rig.at("p/.git"), rig.at("git")).unwrap();
    let run = record(&rig, &[], false);
    std::fs::rename(rig.at("git"), rig.at("p/.git")).unwrap();
    let report = offline(&rig, &run, Some("HEAD"));
    assert_eq!(report["result"], "unconfirmed", "{report}");
    assert_eq!(report["vouched"], json!({"npm": {"none": 1}}));
    let report = serde_json::to_value(check(&rig, &run, "HEAD").unwrap()).unwrap();
    assert_eq!(report["vouched"], json!({"npm": {"signed": 1}}));
    assert_eq!(report["outsideLockfile"], json!({"npm": 1}));
}

/// Each thing that a host can say, or not say, of a package that the commit's lockfile names. The lockfile stands in for one that nobody asked
/// or that did not answer, and never for one that has no word on the package.
#[test]
fn what_a_host_says_leaves_the_lockfile_or_not() {
    use crate::packages::address::Url;
    use crate::signed::Answer;
    use serde_json::json;
    let (rig, ..) = with_a_signed_one();
    let run = record(&rig, &[], false);
    let good: serde_json::Value = serde_json::from_str(&word_on_a(&rig.at("npm"))).unwrap();
    let with = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut word = good.clone();
        change(&mut word["dist"]);
        Some(word.to_string())
    };
    let elsewhere = Rig::bare();
    let other = crate::packages::npm::tests::Npm::new(&elsewhere);
    let url = crate::packages::npm::signatures::url_of(&package_of("a@1.0.0").unwrap());
    other.cache(&url, b"another archive");
    let cases = [
        ("no answer", None, "locked", "unreachable"),
        (
            "no such version",
            Some(String::new()),
            "none",
            "no-signature",
        ),
        (
            "no signature",
            with(&|dist| dist["signatures"] = json!([])),
            "none",
            "no-signature",
        ),
        (
            "one that does not hold",
            with(&|dist| dist["signatures"][0]["sig"] = json!("eA==")),
            "none",
            "bad-signature",
        ),
        (
            "a key that is not known",
            with(&|dist| dist["signatures"][0]["keyid"] = json!("SHA256:new")),
            "none",
            "unknown-key",
        ),
        (
            "an archive that is not had",
            Some(word_on_a(&elsewhere.at("npm"))),
            "none",
            "no-archive",
        ),
    ];
    for (what, answer, word, why) in cases {
        let ask = |urls: &[Url]| -> Vec<Answer> {
            let one = |_| match &answer {
                None => Answer::Unreachable,
                Some(text) if text.is_empty() => Answer::None,
                Some(text) => Answer::Text(text.clone()),
            };
            urls.iter().map(one).collect()
        };
        if why == "no-archive" {
            // Else the cache tells that it was given another one, and that is what ran.
            std::fs::remove_dir_all(rig.at("npm/_cacache/index-v5")).unwrap();
        }
        let network = signed::Network {
            ask: &ask,
            fetch: &|_| None,
        };
        let report = asked_over(&rig, &run, &rig.at("p"), None, Ok(network));
        assert_eq!(report["vouched"], json!({"npm": {word: 1}}), "{what}");
        assert_eq!(report["signatures"]["npm"]["unproven"], json!({why: 1}));
        let summary = report["summary"].as_str().unwrap();
        let (result, first) = match word {
            "locked" => (
                "verified",
                "verified, packages: 1 npm locked, their host gave no answer: every file is the commit's or of one of these packages. ",
            ),
            _ => (
                "unconfirmed",
                "unconfirmed: nothing differs, and 1 npm package has no proof of being the published one. Tracked files ",
            ),
        };
        assert_eq!(report["result"], result, "{what}");
        assert!(summary.starts_with(first), "{what}: {summary}");
        assert_eq!(summary.contains("Without proof: 1 "), word == "none");
        assert!(!summary.contains("not asked"), "{what}: {summary}");
    }
}

/// Class: the name of a package of another registry told to the public one. It is what the commit asked for, and nobody is asked.
#[test]
fn a_package_of_another_registry_is_locked_and_nobody_is_asked_about_it() {
    use serde_json::json;
    let (rig, ..) = with_a_signed_one();
    relock(&rig, |lock| {
        lock["packages"]["node_modules/a"]["resolved"] = json!("https://npm.example/a.tgz")
    });
    rig.write(&[(".npmrc", "registry=https://npm.example\n")]);
    git(&rig.at("p"), &["add", "-A"]);
    git(&rig.at("p"), &["commit", "-qm", "x"]);
    let nobody = || signed::Network {
        ask: &|_| panic!("asked"),
        fetch: &|_| panic!("fetched"),
    };
    let ask = |run: &str| asked_over(&rig, run, &rig.at("p"), None, Ok(nobody()));
    let run = record(&rig, &[], false);
    let line = std::fs::read_to_string(rig.at("data/journal/runs.jsonl")).unwrap();
    let member = "#node_modules/a;kind=unasked;manager=npm;claims=a@1.0.0;lock=package-lock.json\"";
    assert!(line.contains(member), "{line}");
    let report = ask(&run);
    assert_eq!(report["vouched"], json!({"npm": {"locked": 1}}));
    let first = "verified, packages: 1 npm locked, no host may be asked about them: ";
    assert!(report["summary"].as_str().unwrap().starts_with(first));
    assert_eq!(
        report["signatures"]["npm"]["unproven"],
        json!({"unasked": 1})
    );
    // Not as the archive: it is told now, where nothing was known of it before.
    rig.write(&[("node_modules/a/more.js", "x")]);
    let report = ask(&record(&rig, &[], false));
    assert_eq!(report["result"], "differs", "{report}");
    assert_eq!(report["vouched"], json!({"npm": {"contradicted": 1}}));
}

/// The word `word` of the registry on `a@1.0.0`, as npm's cache keeps it.
fn keep_word(rig: &Rig, word: &str) {
    use serde_json::json;
    let word: serde_json::Value = serde_json::from_str(word).unwrap();
    let all = json!({"name": "a", "versions": {"1.0.0": word}}).to_string();
    let at = format!("{}/a", crate::packages::npm::signatures::REGISTRY);
    crate::packages::npm::tests::Npm::new(rig).cache(&at, all.as_bytes());
}

/// Class: a contradiction hidden by one line of the project's `.npmrc`. That the public registry may not be asked about a package is no reason to
/// pass over what it signed, when the cache has it. The archive that was put there has the public address in the lockfile, as a mirror gives it.
#[test]
fn a_registry_that_the_project_sets_hides_no_signed_word_that_the_cache_has() {
    use crate::packages::npm::tests::Npm;
    use serde_json::json;
    let elsewhere = Rig::bare();
    let good = [("index.js".to_owned(), "good".to_owned())];
    Npm::new(&elsewhere).install("x/a", "a", "1.0.0", &good, true);
    let word = word_on_a(&elsewhere.at("npm"));
    let nobody = || signed::Network {
        ask: &|_| panic!("asked"),
        fetch: &|_| panic!("fetched"),
    };
    let make = |npmrc: &str| {
        let rig = Rig::new(&[("src/x", "1"), (".gitignore", "node_modules\n")]);
        let evil = [("index.js".to_owned(), "evil".to_owned())];
        let npm = Npm::new(&rig);
        npm.install("node_modules/a", "a", "1.0.0", &evil, true);
        npm.write_lock();
        // Another address led to it.
        std::fs::remove_dir_all(rig.at("npm/_cacache/index-v5")).unwrap();
        rig.write(&[(".npmrc", npmrc)]);
        git(&rig.at("p"), &["add", "-A"]);
        git(&rig.at("p"), &["commit", "-qm", "x"]);
        rig
    };
    let both = |rig: &Rig, run: &str| {
        let at = rig.at("p");
        let all = [
            offline(rig, run, None),
            asked_over(rig, run, &at, None, Ok(nobody())),
        ];
        for one in &all {
            // Nobody of whom it is said that they were not asked.
            assert_eq!(one.get("offlineBecause"), None, "{one}");
        }
        assert_eq!(all[0], all[1]);
        all[0].clone()
    };
    for (npmrc, says) in [
        (
            "registry=https://registry.yarnpkg.com/\n",
            "their registry not asked, since the project's .npmrc sets another",
        ),
        ("userconfig=x\n", "no host may be asked about them"),
    ] {
        let rig = make(npmrc);
        let run = record(&rig, &[], false);
        let report = both(&rig, &run);
        assert_eq!(report["vouched"], json!({"npm": {"locked": 1}}));
        let first = format!("verified, packages: 1 npm locked, {says}: every file ");
        let summary = report["summary"].as_str().unwrap();
        assert!(summary.starts_with(&first), "{summary}");

        // It signed another archive, which is not here.
        keep_word(&rig, &word);
        let report = both(&rig, &run);
        assert_eq!(report["result"], "unconfirmed", "{report}");
        assert_eq!(report["vouched"], json!({"npm": {"none": 1}}));
        let unproven = &report["signatures"]["npm"]["unproven"];
        assert_eq!(unproven, &json!({"no-archive": 1}));

        // It is, under any address.
        let content = elsewhere.at("npm/_cacache/content-v2");
        copy(&content, &rig.at("npm/_cacache/content-v2"));
        let report = both(&rig, &run);
        assert_eq!(report["result"], "differs", "{report}");
        assert_eq!(report["vouched"], json!({"npm": {"contradicted": 1}}));

        // Its signature does not hold.
        let mut bad: serde_json::Value = serde_json::from_str(&word).unwrap();
        bad["dist"]["signatures"][0]["sig"] = json!("eA==");
        keep_word(&rig, &bad.to_string());
        let report = both(&rig, &run);
        assert_eq!(report["vouched"], json!({"npm": {"none": 1}}));
        let unproven = &report["signatures"]["npm"]["unproven"];
        assert_eq!(unproven, &json!({"bad-signature": 1}));

        // It signed this very one.
        keep_word(&rig, &{
            let again = Npm::new(&rig);
            let evil = [("index.js".to_owned(), "evil".to_owned())];
            again.install("node_modules/a", "a", "1.0.0", &evil, true);
            let word = word_on_a(&rig.at("npm"));
            std::fs::remove_dir_all(rig.at("npm/_cacache/index-v5")).unwrap();
            word
        });
        let report = both(&rig, &run);
        assert_eq!(report["vouched"], json!({"npm": {"signed": 1}}));
        assert_eq!(report["result"], "verified");
    }
}

/// Copies all that is in the folder `from`.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for one in std::fs::read_dir(from).unwrap() {
        let path = one.unwrap().path();
        let to = to.join(path.file_name().unwrap());
        match path.is_dir() {
            true => copy(&path, &to),
            false => _ = std::fs::copy(&path, to).unwrap(),
        }
    }
}

/// Why nobody was asked is said of those it is so of, and only what the record says of the project.
#[test]
fn the_sentence_says_which_packages_the_projects_own_registry_kept_from_being_asked() {
    use serde_json::json;
    let (rig, clean, _) = with_a_signed_one();
    let member = |at: &str| {
        format!(
            "ref:folder:x;state=swh:1:dir:{HASH}#{at};kind=unasked;manager=npm;claims=x@1.0.0;lock=package-lock.json"
        )
    };
    let says = |all: &[&str],
                settings: serde_json::Value,
                doubted: serde_json::Value,
                count: u64| {
        let members = [
            vec![clean[0].clone()],
            all.iter().map(|at| member(at)).collect(),
        ]
        .concat();
        let run = record_members(&rig, members, false);
        let found = json!({"npm": {
            "intact": all.len(), "altered": 0, "unconfirmed": 0, "doubted": count, "loose": 0, "linked": 0,
            "settings": settings, "doubtedList": doubted,
        }});
        say_packages(&rig, found);
        let report = offline(&rig, &run, None);
        let summary = report["summary"].as_str().unwrap().to_owned();
        let steps = summary
            .strip_prefix("verified, packages: ")
            .expect(&summary);
        steps.split_once(": every file").unwrap().0.to_owned()
    };
    let (one, two) = ("node_modules/x", "node_modules/y");
    let sets = "since the project's .npmrc sets another";
    let none = json!([]);
    let registry = || json!(["proxy", "registry"]);
    assert_eq!(
        says(&[one, two], registry(), none.clone(), 0),
        format!("2 npm locked, their registry not asked, {sets}")
    );
    for settings in [json!([]), json!(["other-file"]), json!(["proxy"])] {
        assert_eq!(
            says(&[one], settings, none.clone(), 0),
            "1 npm locked, no host may be asked about them"
        );
    }
    // One is from another place by its own address.
    let doubt = json!([{"path": two, "why": ["other-source"]}]);
    assert_eq!(
        says(&[one, two], registry(), doubt, 1),
        format!(
            "2 npm locked, the registry not asked about 1, {sets}, no host may be asked about 1"
        )
    );
    let doubt = json!([{"path": two, "why": ["other-version"]}]);
    assert_eq!(
        says(&[one, two], registry(), doubt, 1),
        format!("2 npm locked, their registry not asked, {sets}")
    );
    // There is more against some than the list has room for.
    assert_eq!(
        says(&[one], registry(), none.clone(), 1),
        "1 npm locked, no host may be asked about them"
    );
    // pnpm says itself where it went.
    let stored = "node_modules/.pnpm/x@1.0.0/node_modules/x";
    assert_eq!(
        says(&[stored], registry(), none, 0),
        "1 npm locked, no host may be asked about them"
    );
}

/// Class: a word of the host that does not hold, told as "not asked". With nobody asked, and with no answer.
#[test]
fn a_word_in_the_cache_that_does_not_hold_leaves_no_package_locked() {
    use serde_json::json;
    let (rig, ..) = with_a_signed_one();
    let run = record(&rig, &[], false);
    let own: serde_json::Value = serde_json::from_str(&word_on_a(&rig.at("npm"))).unwrap();
    for (key, value, why) in [
        ("sig", "eA==", "bad-signature"),
        ("keyid", "SHA256:new", "unknown-key"),
    ] {
        let mut word = own.clone();
        word["dist"]["signatures"][0][key] = json!(value);
        keep_word(&rig, &word.to_string());
        let silent = signed::Network {
            ask: &|urls| urls.iter().map(|_| signed::Answer::Unreachable).collect(),
            fetch: &|_| None,
        };
        for network in [Err(Offline::Requested), Ok(silent)] {
            let report = asked_over(&rig, &run, &rig.at("p"), None, network);
            assert_eq!(report["result"], "unconfirmed", "{report}");
            assert_eq!(report["vouched"], json!({"npm": {"none": 1}}));
            assert_eq!(report["signatures"]["npm"]["unproven"], json!({why: 1}));
        }
    }
}

/// Class: a claim of the project that makes an answer better. That a package has its host's address only lets the host's word speak against it.
#[test]
fn the_address_of_a_member_betters_nothing() {
    use serde_json::json;
    let (rig, clean, _) = with_a_signed_one();
    let of = |kind: &str| {
        let all = members_at("node_modules/x", ";manager=npm");
        let is = |m: &String| m.contains(&format!("kind={kind};"));
        all.into_iter().find(is).unwrap() + ";lock=package-lock.json"
    };
    let ask = |member: String| {
        let run = record_members(&rig, vec![clean[0].clone(), member], false);
        offline(&rig, &run, None)
    };
    for (kind, step) in [("unasked", "locked"), ("unconfirmed", "none")] {
        let [plain, marked] = ["", ";address=host"].map(|end| {
            let mut report = ask(of(kind) + end);
            report["run"] = json!(null);
            report
        });
        assert_eq!(plain["vouched"], json!({"npm": {step: 1}}), "{plain}");
        assert_eq!(plain, marked);
    }
    // Any other form is not read.
    let is_read = |member: String| {
        let run = record_members(&rig, vec![clean[0].clone(), member], false);
        check(&rig, &run, "HEAD").is_ok()
    };
    assert!(is_read(of("unasked") + ";address=host"));
    for bad in [
        of("unasked") + ";address=x",
        of("unasked") + ";address=",
        of("intact") + ";address=host",
        of("claimed") + ";address=host",
        (of("unconfirmed") + ";address=host").replace(";claims=x@1.0.0", ""),
        (of("altered") + ";address=host").replace(";lock=package-lock.json", ""),
    ] {
        assert!(!is_read(bad.clone()), "{bad}");
    }
}

/// Class: a package told as another that was only installed. `esbuild` takes a file of another package, and where nobody may be asked about that one it cannot
/// be told whether it did.
#[test]
fn an_esbuild_that_was_not_compared_is_not_held_against_a_word() {
    use crate::packages::npm::tests::Npm;
    let rig = Rig::new(&[("x", "1"), (".npmrc", "registry=https://x\n")]);
    let npm = Npm::new(&rig);
    for name in ["esbuild", "esbuilds"] {
        let file = [("bin/esbuild".to_owned(), "x".to_owned())];
        npm.install(&format!("node_modules/{name}"), name, "1.0.0", &file, false);
    }
    npm.write_lock();
    let (members, _) = rig.composed(&rig.at("p"), &[]);
    for (name, is_marked) in [("esbuild", false), ("esbuilds", true)] {
        let own = members
            .list
            .iter()
            .find(|m| m.contains(&format!("claims={name}@")));
        let own = own.unwrap();
        assert!(own.contains(";kind=unconfirmed;"), "{own}");
        assert_eq!(own.contains(";address=host"), is_marked, "{own}");
    }
}

/// Class: a member that says a lockfile names a package, taken for the proof that it is as that one has it, or read in two ways.
#[test]
fn the_lockfile_of_a_member_counts_only_on_one_that_is_as_its_archive() {
    use serde_json::json;
    let (rig, clean, _) = with_a_signed_one();
    let head = clean[0].clone();
    let own = |member: &str, lock: &str| {
        let member = members_at("node_modules/x", ";manager=npm")
            .into_iter()
            .find(|m| m.contains(&format!("kind={member};")));
        format!("{};lock={lock}", member.unwrap())
    };
    let pkg = |manager: &str, lock: &str| {
        format!(
            "ref:pkg:{manager}/x@1.0.0;state=swh:1:dir:{HASH};corpus=node_modules/x/package.json;lock={lock}"
        )
    };
    let step = |more: &[String]| {
        let members = [vec![head.clone()], more.to_vec()].concat();
        let run = record_members(&rig, members, false);
        offline(&rig, &run, None)["vouched"].clone()
    };
    let (locked, none) = (json!({"npm": {"locked": 1}}), json!({"npm": {"none": 1}}));
    let lock = "package-lock.json";
    assert_eq!(step(&[pkg("npm", lock)]), locked);
    for (kind, want) in [
        ("intact", &locked),
        ("unasked", &locked),
        ("claimed", &none),
        ("unconfirmed", &none),
    ] {
        assert_eq!(&step(&[own(kind, lock)]), want, "{kind}");
    }
    // One of a manager that is not known is not judged by it.
    assert_eq!(step(&[pkg("later", lock)]), json!({"later": {"none": 1}}));
    // What is at the path is no file, is none, or is in what the list says one thing of.
    for path in ["src", "none", "src/none", "src/x/y", "package-lock.json/x"] {
        assert_eq!(step(&[pkg("npm", path)]), none, "{path}");
    }
    let of = |rev: &str| git(&rig.at("p"), &["rev-parse", rev]);
    let src = of("HEAD:src");
    let folder = |hash: &str| format!("ref:folder:x;state=swh:1:dir:{hash}#src;kind=dir");
    let in_src = pkg("npm", "src/x");
    assert_eq!(step(std::slice::from_ref(&in_src)), locked);
    assert_eq!(step(&[in_src.clone(), folder(&src)]), locked);
    assert_eq!(step(&[in_src.clone(), folder(HASH)]), none);
    let gone = "ref:folder:x;state=none#src;kind=absent".to_owned();
    assert_eq!(step(&[in_src, gone]), none);
    let file = |hash: &str, end: &str| {
        format!("ref:folder:x;state=swh:1:cnt:{hash}#package-lock.json{end}")
    };
    let is = of("HEAD:package-lock.json");
    for (member, want) in [
        (file(&is, ""), &locked),
        (file(&is, ";kind=exec"), &locked),
        (file(&is, ";kind=link"), &none),
        (file(HASH, ""), &none),
        (
            "ref:folder:x;state=none#package-lock.json;kind=absent".to_owned(),
            &none,
        ),
    ] {
        assert_eq!(&step(&[pkg("npm", lock), member.clone()]), want, "{member}");
    }
    // The commit has a link there, and the run had a file with the text of its target.
    std::os::unix::fs::symlink("src/x", rig.at("p/link")).unwrap();
    git(&rig.at("p"), &["add", "link"]);
    git(&rig.at("p"), &["commit", "-qm", "link"]);
    let link = of("HEAD:link");
    let members = vec![
        rig.head(),
        pkg("npm", "link"),
        format!("ref:folder:x;state=swh:1:cnt:{link}#link"),
    ];
    let run = record_members(&rig, members, false);
    assert_eq!(offline(&rig, &run, None)["vouched"], none);
    // The forms that are written by nobody.
    let known = managers(None, None);
    let read = |member: &str| read_member(member, false, &known, &mut Content::default()).is_some();
    for good in ["package-lock.json", "a%3Bb%25 \u{e9}/package-lock.json"] {
        assert!(read(&pkg("npm", good)) && read(&own("claimed", good)));
    }
    for bad in ["", "a%3bb", "a%b", "a%41"] {
        assert!(!read(&pkg("npm", bad)), "{bad:?}");
        assert!(!read(&own("intact", bad)), "{bad:?}");
    }
    assert!(!read(&own("altered", lock)));
    assert!(!read(&format!("{};lock=x", links_at("d", ";manager=npm"))));
    assert!(!read(&format!("{}#d", pkg("npm", lock))));
}

/// The counts of every step come before all else, each reason that no signature was asked with those it is of.
#[test]
fn the_steps_of_the_packages_are_the_first_thing_that_is_said() {
    let counts = |all: &[(&str, u64)]| -> BTreeMap<String, u64> {
        all.iter()
            .map(|(word, n)| ((*word).to_owned(), *n))
            .collect()
    };
    let locked = |all: &[(Unproven, u64)], is_unsigned| Signatures {
        locked: all.iter().copied().collect(),
        unproven: all.iter().copied().collect(),
        is_unsigned,
        ..Default::default()
    };
    let says = |result, excepted: &str, all: Vec<(&str, BTreeMap<String, u64>, Signatures)>| {
        let mut report = Report {
            result,
            ..Default::default()
        };
        for (name, words, signatures) in all {
            report.vouched.insert(name.to_owned(), words);
            report.signatures.insert(name.to_owned(), signatures);
        }
        summary(&report, 0, excepted, &BTreeMap::new(), 0, false, "")
    };
    let both = || {
        let npm = locked(&[(Unproven::Offline, 25)], false);
        let npm = Signatures { signed: 117, ..npm };
        let crates = locked(&[(Unproven::NoHost, 3)], true);
        vec![
            ("crates", counts(&[("locked", 3), ("published", 2)]), crates),
            (
                "npm",
                counts(&[
                    ("locked", 25),
                    ("signed", 117),
                    ("none", 9),
                    ("contradicted", 4),
                ]),
                npm,
            ),
        ]
    };
    let steps = "2 crates published, 3 crates locked, 117 npm signed, 25 npm locked, their signatures not asked";
    let of = says(Outcome::Verified, "", both());
    let first = format!(
        "verified, packages: {steps}: every file is the commit's or of one of these packages. "
    );
    assert!(of.starts_with(&first), "{of}");
    let of = says(Outcome::Verified, "1 file not checked, x", both());
    let first = format!(
        "verified, packages: {steps}, except 1 file not checked, x: every other file is the commit's or of one of these packages. "
    );
    assert!(of.starts_with(&first), "{of}");
    for result in [Outcome::Differs, Outcome::Unconfirmed] {
        let of = says(result, "", both());
        assert!(
            of.contains(&format!(". Packages: {steps}. Tracked ")),
            "{of}"
        );
    }
    let of = says(Outcome::Differs, "", vec![]);
    assert!(!of.contains("ackages:"), "{of}");
    use Unproven::{NoHost, Offline, OutOfTime, Unasked, Unreachable};
    for (all, is_unsigned, want) in [
        (&[(NoHost, 2)][..], false, "2 m locked"),
        (
            &[(Unasked, 2)],
            false,
            "2 m locked, no host may be asked about them",
        ),
        (&[(Offline, 2)], true, "2 m locked, their host not asked"),
        (
            &[(OutOfTime, 2)],
            false,
            "2 m locked, their signatures not asked in the time there is",
        ),
        (
            &[(Unreachable, 2)],
            false,
            "2 m locked, their host gave no answer",
        ),
        (
            &[(Unasked, 1), (Offline, 2), (OutOfTime, 3), (Unreachable, 4)],
            false,
            "10 m locked, no host may be asked about 1, the signatures of 2 not asked, the host gave no answer about 4, \
             the signatures of 3 not asked in the time there is",
        ),
    ] {
        let sum = all.iter().map(|(_, n)| n).sum();
        let one = ("m", counts(&[("locked", sum)]), locked(all, is_unsigned));
        let of = says(Outcome::Verified, "", vec![one]);
        let first = format!("verified, packages: {want}: every file ");
        assert!(of.starts_with(&first), "{of}");
        assert!(!of.contains("Without proof"), "{of}");
    }
}

/// The answer with nobody asked, where `stop` is true at the first look at it alone.
fn stopped_once(rig: &Rig, run: &str) -> serde_json::Value {
    use std::sync::atomic::{AtomicBool, Ordering};
    let is_first = AtomicBool::new(true);
    let with = With {
        managers: &managers(Some(&rig.at("npm")), None),
        network: Err(Offline::Requested),
        stop: &|| is_first.swap(false, Ordering::Relaxed),
    };
    let report = verify(&rig.at("data"), run, &rig.at("p"), None, with).0;
    serde_json::to_value(report.unwrap()).unwrap()
}

/// Class: a package that the commit's lockfile names and that is as its archive, called locked where a signature against it was not looked for.
/// The time that is out is a `stop` here.
#[test]
fn a_cache_that_was_not_looked_at_leaves_no_package_locked() {
    use serde_json::json;
    let (rig, ..) = with_a_signed_one();
    let run = record(&rig, &[], false);
    let report = offline(&rig, &run, None);
    assert_eq!(report["vouched"], json!({"npm": {"locked": 1}}));
    let report = stopped_once(&rig, &run);
    assert_eq!(report["result"], "unconfirmed", "{report}");
    assert_eq!(report["vouched"], json!({"npm": {"none": 1}}));
    let unproven = &report["signatures"]["npm"]["unproven"];
    assert_eq!(unproven, &json!({"not-read": 1}));
    let first = "unconfirmed: nothing differs, and 1 npm package has no proof of being the published one. Tracked files ";
    let summary = report["summary"].as_str().unwrap();
    assert!(summary.starts_with(first), "{summary}");
    let why = " Without proof: 1 not looked at in the time there is. ";
    assert!(summary.contains(why), "{summary}");
}

/// Class: an `esbuild` that is not the signed one, saved by a lockfile that has the hash of what was put there. Its own difference could come
/// from a package that nobody was asked about.
#[test]
fn an_esbuild_that_is_not_the_signed_one_is_not_locked_for_want_of_who_gave_its_file() {
    use crate::packages::npm::signatures::{REGISTRY, url_of};
    use crate::packages::npm::tests::{Npm, integrity};
    use serde_json::json;
    let rig = Rig::new(&[("src/x", "1"), (".gitignore", "node_modules\n")]);
    let npm = Npm::new(&rig);
    let esbuild = package_of("esbuild@1.0.0").unwrap();
    let manifest = r#"{"name":"esbuild","version":"1.0.0"}"#;
    let of = |program| [("package.json", manifest), ("bin/esbuild", program)];
    // The lockfile, the cache and the folder have the one with another program in it.
    npm.install_files("node_modules/esbuild", "esbuild", "1.0.0", &of("evil"));
    let native = r#"{"name":"@esbuild/x","version":"1.0.0"}"#;
    let native = [("package.json", native), ("bin/esbuild", "native")];
    npm.install_files("node_modules/@esbuild/x", "@esbuild/x", "1.0.0", &native);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-qm", "lock"]);

    // npm's cache has the published one too, and its signature.
    let elsewhere = Rig::bare();
    let other = Npm::new(&elsewhere);
    other.install_files("node_modules/esbuild", "esbuild", "1.0.0", &of("script"));
    let host = managers(None, None);
    let host = host.get("npm").unwrap().adapter().host().unwrap();
    let url = host
        .word_at(&crate::packages::tests::files(&[]), &esbuild)
        .url()
        .unwrap();
    let word = crate::signed::tests::honest(&elsewhere.at("npm"))(&[url]).remove(0);
    let signed::Answer::Text(word) = word else {
        panic!("it has the archive")
    };
    let word: serde_json::Value = serde_json::from_str(&word).unwrap();
    let hash =
        crate::packages::npm::signatures::sha512_of(word["dist"]["integrity"].as_str().unwrap());
    let made = managers(None, None);
    let files = made
        .get("npm")
        .unwrap()
        .files(crate::packages::tests::repos());
    let at = host.cached_archive(&files, &esbuild, &hash.unwrap());
    let Some(crate::packages::Place::Cache(_, at)) = at else {
        panic!("it has the archive")
    };
    let published = std::fs::read(elsewhere.at("npm").join(at)).unwrap();
    assert_eq!(integrity(&published), word["dist"]["integrity"]);
    npm.cache(&url_of(&esbuild), &published);
    let all = json!({"versions": {"1.0.0": word}}).to_string();
    npm.cache(&format!("{REGISTRY}/esbuild"), all.as_bytes());

    let run = record(&rig, &[], false);
    let line = std::fs::read_to_string(rig.at("data/journal/runs.jsonl")).unwrap();
    // It is as the archive of the lockfile, and else that one would vouch for nothing anyway.
    let member = "#node_modules/esbuild;kind=intact;manager=npm;claims=esbuild@1.0.0;lock=package-lock.json\"";
    assert!(line.contains(member), "{line}");
    let report = offline(&rig, &run, None);
    assert_eq!(report["result"], "unconfirmed", "{report}");
    assert_eq!(report["vouched"], json!({"npm": {"locked": 1, "none": 1}}));
    assert_eq!(
        report["signatures"]["npm"]["unproven"],
        json!({"offline": 1, "no-giver": 1})
    );
    let first = "unconfirmed: nothing differs, and 1 npm package has no proof of being the published one. \
        Packages: 1 npm locked, their signatures not asked. Tracked files ";
    let summary = report["summary"].as_str().unwrap();
    assert!(summary.starts_with(first), "{summary}");

    // What the cache has of the other one does not hold: that is no word against this one.
    let bad = json!({"versions": {"1.0.0": {"dist": {
        "integrity": integrity(b"x"), "signatures": [{"keyid": "SHA256:test", "sig": "eA=="}],
    }}}});
    npm.cache(
        &format!("{REGISTRY}/@esbuild%2fx"),
        bad.to_string().as_bytes(),
    );
    let report = offline(&rig, &run, None);
    assert_eq!(report["result"], "unconfirmed", "{report}");
    assert_eq!(
        report["signatures"]["npm"]["unproven"],
        json!({"bad-signature": 1, "no-giver": 1})
    );

    // Without the other package there is nobody that it could be from.
    std::fs::remove_dir_all(rig.at("p/node_modules/@esbuild")).unwrap();
    let run = record(&rig, &[], false);
    let report = offline(&rig, &run, None);
    assert_eq!(report["result"], "differs", "{report}");
    assert_eq!(report["vouched"], json!({"npm": {"contradicted": 1}}));
}

/// More packages than are asked about. No list that a run has is as long, so the members are written here.
#[test]
fn a_package_there_was_no_time_to_ask_about_is_locked_and_the_sentence_says_so() {
    use serde_json::json;
    let (rig, clean, _) = with_a_signed_one();
    let member = |n: usize| {
        format!(
            "ref:pkg:npm/a@1.0.{n};state=swh:1:dir:{HASH};corpus=node_modules/{n}/package.json;lock=package-lock.json"
        )
    };
    let members = [vec![clean[0].clone()], (0..=10_000).map(member).collect()].concat();
    let run = record_members(&rig, members, false);
    let network = signed::Network {
        ask: &|urls| urls.iter().map(|_| signed::Answer::Unreachable).collect(),
        fetch: &|_| None,
    };
    let report = asked_over(&rig, &run, &rig.at("p"), None, Ok(network));
    assert_eq!(report["vouched"], json!({"npm": {"locked": 10_001}}));
    assert_eq!(
        report["signatures"]["npm"]["unproven"],
        json!({"unreachable": 10_000, "out-of-time": 1})
    );
    assert_eq!(report["result"], "verified");
    let first = "verified, packages: 10001 npm locked, the host gave no answer about 10000, \
        the signatures of 1 not asked in the time there is: every file is the commit's or of one of these packages. ";
    let summary = report["summary"].as_str().unwrap();
    assert!(summary.starts_with(first), "{summary}");
}

const TEST_FILE: (&str, &str) = (".explosive-sandbox/tests/a.sh", "t");

/// Records a run over `project` with the files of a spec `inline`, as its stage says it.
fn record_spec(rig: &Rig, project: Option<&Path>, inline: &[(&str, &str)], secure: bool) -> String {
    let (members, said) = rig.staged(project, inline, &[], None);
    record_with(rig, members.list, said.packages, said.files, secure)
}

fn record_tests(rig: &Rig, inline: &[(&str, &str)]) -> String {
    record_spec(rig, Some(&rig.at("p")), inline, false)
}

/// The report about `run` and HEAD, and the answer that is kept of it.
fn answered(rig: &Rig, run: &str) -> (Report, Verification) {
    let with = With {
        managers: &managers(Some(&rig.at("npm")), None),
        network: Err(Offline::Requested),
        stop: &|| false,
    };
    let (report, kept) = verify(&rig.at("data"), run, &rig.at("p"), Some("HEAD"), with);
    (report.unwrap(), kept.unwrap())
}

#[test]
fn an_unchanged_project_with_a_test_file_is_verified_and_says_so() {
    let rig = Rig::new(FILES);
    let run = record_tests(&rig, &[TEST_FILE]);
    let (report, kept) = answered(&rig, &run);
    assert_eq!(report.result, Outcome::Verified, "{report:?}");
    assert_eq!(report.matched, 5);
    assert_eq!(report.test_files.count, 1);
    assert_eq!(report.test_files.paths, [TEST_FILE.0]);
    assert_eq!(lists(&report), [const { Vec::<&str>::new() }; 4]);
    let first =
        "verified, with 1 test file beside the project: every file of the project is the commit's.";
    assert!(report.summary.starts_with(first), "{}", report.summary);
    assert_eq!(kept.test_files, 1);
    assert_eq!(kept.summary, report.summary);
    let brief = VerificationBrief::from(&kept);
    assert_eq!(brief.test_files, 1);
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["testFiles"]["count"], 1);
}

/// With no test file in the spec, no document and no sentence says a word of them.
#[test]
fn an_answer_with_no_test_file_says_nothing_of_them() {
    let rig = Rig::new(FILES);
    let run = record_tests(&rig, &[]);
    let (report, kept) = answered(&rig, &run);
    let first = "verified: every file is the commit's.";
    assert!(report.summary.starts_with(first), "{}", report.summary);
    for document in [
        serde_json::to_string(&report).unwrap(),
        serde_json::to_string(&kept).unwrap(),
    ] {
        assert!(!document.contains("testFiles") && !document.contains("test file"));
    }
}

#[test]
fn a_file_of_the_spec_among_the_projects_own_is_not_covered() {
    for path in ["Sources/x.swift", "build.rs", ".explosive-sandbox/notes"] {
        let rig = Rig::new(FILES);
        let run = record_tests(&rig, &[(path, "x")]);
        let (report, kept) = answered(&rig, &run);
        assert_eq!(report.result, Outcome::Unconfirmed, "{path}");
        assert_eq!((report.test_files.count, kept.test_files), (0, 0), "{path}");
    }
}

/// An untracked file of the project stays untracked beside a test file, and the word of the result has the count after it.
#[test]
fn an_untracked_file_is_not_covered_by_a_test_file_beside_it() {
    let rig = Rig::new(FILES);
    rig.write(&[(".explosive-sandbox/journal/x", "1")]);
    let two = [TEST_FILE, (".explosive-sandbox/tests/b", "u")];
    let run = record_tests(&rig, &two);
    let (report, _) = answered(&rig, &run);
    assert_eq!(report.result, Outcome::Unconfirmed, "{report:?}");
    assert_eq!(report.untracked.paths, [".explosive-sandbox/journal"]);
    assert_eq!(report.test_files.count, 2);
    let first = "unconfirmed, with 2 test files beside the project: nothing differs, and ";
    assert!(report.summary.starts_with(first), "{}", report.summary);
    std::fs::write(rig.at("p/a"), "edited").unwrap();
    let run = record_tests(&rig, &[TEST_FILE]);
    let (report, _) = answered(&rig, &run);
    let first = "differs, with 1 test file beside the project: ";
    assert!(report.summary.starts_with(first), "{}", report.summary);
}

#[test]
fn a_test_file_where_the_commit_tracks_something_differs() {
    // Deleted from the project, and written again with the same content.
    let rig = Rig::new(&[("a", "1"), TEST_FILE]);
    std::fs::remove_dir_all(rig.at("p/.explosive-sandbox")).unwrap();
    let run = record_tests(&rig, &[TEST_FILE]);
    let (report, _) = answered(&rig, &run);
    assert_eq!(report.result, Outcome::Differs, "{report:?}");
    assert_eq!(report.differing.paths, [TEST_FILE.0]);
    assert_eq!(report.test_files.count, 1);
    let says = "differs, with 1 test file beside the project: 1 tracked file differs";
    assert!(report.summary.starts_with(says), "{}", report.summary);

    // Tracked only by a later commit than the run's.
    let rig = Rig::new(FILES);
    let run = record_tests(&rig, &[TEST_FILE]);
    rig.write(&[TEST_FILE]);
    rig.commit();
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!(report.result, Outcome::Differs, "{report:?}");
    assert_eq!(report.differing.paths, [TEST_FILE.0]);
}

#[test]
fn packages_beside_the_place_are_compared_and_a_test_file_is_none() {
    let manifest = r#"{"name":"x","version":"1.0.0"}"#;
    for (path, result) in [
        (
            ".explosive-sandbox/tests/node_modules/x/package.json",
            Outcome::Verified,
        ),
        (
            ".explosive-sandbox/tests-2/node_modules/x/package.json",
            Outcome::Unconfirmed,
        ),
    ] {
        let rig = Rig::new(FILES);
        let run = record_tests(&rig, &[TEST_FILE, (path, manifest)]);
        let (report, _) = answered(&rig, &run);
        assert_eq!(report.result, result, "{path}: {report:?}");
        let has_packages = result == Outcome::Unconfirmed;
        assert_eq!(report.packages.is_some(), has_packages, "{path}");
    }
}

#[test]
fn what_is_let_through_and_the_packages_come_after_the_test_files() {
    let rig = Rig::new(FILES);
    rig.write(&[(".DS_Store", "\0\0\0\x01Bud1")]);
    let run = record_tests(&rig, &[TEST_FILE]);
    let (report, _) = answered(&rig, &run);
    let first = "verified, with 1 test file beside the project, except 1 file not checked, .DS_Store: \
                 every other file of the project is the commit's.";
    assert!(report.summary.starts_with(first), "{}", report.summary);

    use crate::packages::npm::tests::Npm;
    let rig = Rig::new(&[("a", "1")]);
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &[], true);
    npm.write_lock();
    git(&rig.at("p"), &["add", "package-lock.json"]);
    git(&rig.at("p"), &["commit", "-q", "-m", "lock"]);
    let run = record_tests(&rig, &[TEST_FILE]);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert!(
        report
            .summary
            .starts_with("verified, with 1 test file beside the project, packages: ")
            && report
                .summary
                .contains("every file of the project is the commit's or of one of these packages"),
        "{}",
        report.summary
    );
}

#[test]
fn test_files_are_counted_in_a_folder_of_a_repository_and_with_no_project() {
    let rig = Rig::new(&[("sub/a", "1")]);
    let project = rig.at("p/sub");
    let run = record_spec(&rig, Some(&project), &[TEST_FILE], false);
    let report = check_at(&rig, &run, &project, "HEAD").unwrap();
    assert_eq!(report.result, Outcome::Verified, "{report:?}");
    assert_eq!(report.test_files.count, 1);

    // Nothing of the commit ran, which differs whatever is beside it.
    let rig = Rig::new(FILES);
    let run = record_spec(&rig, None, &[TEST_FILE], false);
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!(report.result, Outcome::Differs, "{report:?}");
    assert_eq!(report.test_files.count, 1);
}

/// A secure run keeps how many there were, and no list to compare.
#[test]
fn a_secure_run_keeps_the_count_and_is_not_compared() {
    let rig = Rig::new(FILES);
    let run = record_spec(&rig, Some(&rig.at("p")), &[TEST_FILE], true);
    let entry = journal::find(&rig.at("data"), &run).unwrap().unwrap();
    assert_eq!(entry.data["files"]["testFiles"], 1);
    assert!(check(&rig, &run, "HEAD").is_err());
}

/// A member says a file is a test's only for a path below the place, and with no word more.
#[test]
fn a_test_member_anywhere_else_is_of_another_form() {
    let rig = Rig::new(FILES);
    let (members, _) = rig.staged(Some(&rig.at("p")), &[TEST_FILE], &[], None);
    let test = members.list.iter().find(|m| m.contains("kind=test"));
    let test = test.unwrap().clone();
    assert!(test.contains(TEST_FILE.0), "{test}");
    for (from, to) in [
        (TEST_FILE.0, "Sources/x.swift"),
        (TEST_FILE.0, ".explosive-sandbox/Tests/a.sh"),
        (TEST_FILE.0, ".explosive-sandbox/tests"),
        ("kind=test", "kind=test;manager=npm"),
    ] {
        let other = test.replace(from, to);
        assert_ne!(other, test);
        let mut list = members.list.clone();
        *list.iter_mut().find(|m| **m == test).unwrap() = other;
        list[1..].sort();
        let run = record_members(&rig, list, false);
        let refused = check(&rig, &run, "HEAD").expect_err(to).reason;
        assert_eq!(refused, UNKNOWN_FORM, "{to}");
    }
}

/// Test files whose names are long enough for folders to stand for them.
fn many() -> Vec<(String, String)> {
    let name = "n".repeat(200);
    let each = 0..2000;
    each.map(|n| (format!(".explosive-sandbox/tests/{name}{n}"), n.to_string()))
        .collect()
}

#[test]
fn a_list_too_long_is_unconfirmed_and_still_counts_the_test_files() {
    let rig = Rig::new(FILES);
    let many = many();
    let inline: Vec<_> = many.iter().map(|(k, v)| (&k[..], &v[..])).collect();
    let run = record_tests(&rig, &inline);
    let (report, kept) = answered(&rig, &run);
    assert_eq!(report.result, Outcome::Unconfirmed, "{}", report.summary);
    assert_eq!((report.test_files.count, kept.test_files), (2000, 2000));
}

/// The folder that stands for them has the hash the commit has, when the project has deleted the same files.
#[test]
fn a_folder_that_stands_for_test_files_is_never_the_tracked_one() {
    let many = many();
    let inline: Vec<_> = many.iter().map(|(k, v)| (&k[..], &v[..])).collect();
    let mut files = vec![("a", "1")];
    files.extend(&inline);
    let rig = Rig::new(&files);
    std::fs::remove_dir_all(rig.at("p/.explosive-sandbox")).unwrap();
    let run = record_tests(&rig, &inline);
    let (report, _) = answered(&rig, &run);
    assert_eq!(report.result, Outcome::Differs, "{}", report.summary);
}

/// With too many at the root too, one hash stands for all that ran, the test files with it: a commit that has that hash
/// tracks them.
#[test]
fn one_hash_over_the_test_files_is_never_the_tracked_one() {
    let rig = Rig::new(FILES);
    let name = "n".repeat(200);
    for n in 0..2500 {
        std::fs::write(rig.at("p").join(format!("{name}{n}")), "x").unwrap();
    }
    let run = record_tests(&rig, &[TEST_FILE]);
    let entry = journal::find(&rig.at("data"), &run).unwrap().unwrap();
    assert_eq!(entry.sets.unwrap()["over"].len(), 1);
    rig.write(&[TEST_FILE]);
    rig.commit();
    let report = check(&rig, &run, "HEAD").unwrap();
    assert_eq!(report.result, Outcome::Differs, "{}", report.summary);
}

/// A project with `vendor/<name>` for each of some packages of a manager whose host signs nothing, and one of npm's when it is asked for.
struct Unsigned {
    rig: Rig,
    plain: crate::signed::tests::Plain,
    managers: Managers,
    base: Vec<String>,
}

type Fetch<'a> =
    &'a (dyn Fn(&crate::packages::address::Url) -> Option<Box<dyn std::io::Read>> + Sync);

const NO_FETCH: Fetch = &|url| panic!("fetched {}", url.as_str());

impl Unsigned {
    fn new(with_npm: bool, host: crate::signed::tests::Index) -> Unsigned {
        let (rig, base, _) = with_a_signed_one();
        let base = match with_npm {
            true => base,
            false => base[..1].to_vec(),
        };
        rig.write(&[("Made.lock", "1")]);
        git(&rig.at("p"), &["add", "Made.lock"]);
        git(&rig.at("p"), &["commit", "-qm", "made"]);
        let head = git(&rig.at("p"), &["rev-parse", "HEAD"]);
        let old = base[0].split("git:").nth(1).unwrap()[..40].to_owned();
        let base = base.iter().map(|one| one.replace(&old, &head)).collect();
        let plain = crate::signed::tests::Plain::new(host);
        let own = plain.managers.get("plain").unwrap();
        let npm = managers(None, None);
        let npm = npm.get("npm").unwrap().adapter();
        let managers = Managers::new([
            (npm, vec![Some(rig.at("npm")), None]),
            (own.adapter(), vec![Some(plain.cache())]),
        ]);
        Unsigned {
            rig,
            plain,
            managers,
            base,
        }
    }

    /// The member of a package that is as its archive, which `lock` says the lockfile of.
    fn member(&self, name: &str, archive: &[u8], lock: &str) -> String {
        let id = hex(&self.plain.id(archive));
        format!(
            "ref:pkg:plain/{name}@1.0.0;state=swh:1:dir:{id};corpus=vendor/{name}/Made.toml{lock}"
        )
    }

    /// Records a run with these members more.
    fn run(&self, members: &[String]) -> String {
        record_members(&self.rig, [&self.base[..], members].concat(), false)
    }

    /// The report of `run`. Every package of the unsigned host is answered about with `answer`, and npm's registry is honest.
    fn ask(&self, run: &str, answer: Option<&str>, fetch: Fetch) -> serde_json::Value {
        let cache = self.rig.at("npm");
        let npm = crate::signed::tests::honest(&cache);
        let ask = |urls: &[crate::packages::address::Url]| -> Vec<signed::Answer> {
            match urls[0].as_str().starts_with("https://index.example/") {
                true if answer == Some(TOO_LARGE) => {
                    urls.iter().map(|_| signed::Answer::TooLarge).collect()
                }
                true if answer == Some(REFUSED) => {
                    urls.iter().map(|_| signed::Answer::None).collect()
                }
                true if answer == Some(NO_ROOM) => {
                    urls.iter().map(|_| signed::Answer::NoRoom).collect()
                }
                true => crate::signed::tests::says(answer.unwrap())(urls),
                false => npm(urls),
            }
        };
        let network = signed::Network { ask: &ask, fetch };
        let with = With {
            managers: &self.managers,
            network: answer.map(|_| network).ok_or(Offline::Requested),
            stop: &|| false,
        };
        let (report, kept) = verify(&self.rig.at("data"), run, &self.rig.at("p"), None, with);
        let report = serde_json::to_value(report.unwrap()).unwrap();
        let kept = serde_json::to_value(kept.unwrap()).unwrap();
        for field in ["result", "vouched", "outsideLockfile", "summary", "reasons"] {
            assert_eq!(kept[field], report[field]);
        }
        report
    }
}

const LOCK: &str = ";lock=Made.lock";
/// These stand for an answer that is not read, for one that says nothing, and for one that there was no room for.
const TOO_LARGE: &str = "too large";
const REFUSED: &str = "refused";
const NO_ROOM: &str = "no room";
const OF_THESE: &str = "every file is the commit's or of one of these packages. ";

fn sentence(report: &serde_json::Value) -> &str {
    report["summary"].as_str().unwrap()
}

/// The step of a host that signs nothing, in all that is said of a run. Nothing says that somebody signed.
#[test]
fn a_package_that_its_host_says_it_has_is_published_in_every_answer() {
    use crate::signed::tests::{Index, file, gives, line, sha256};
    use serde_json::json;
    let good = file("good");
    let world = Unsigned::new(false, Index::default());
    let own = line("1.0.0", &sha256(&good));
    let run = world.run(&["a", "ab"].map(|name| world.member(name, &good, LOCK)));
    // The lockfile's archive is in the cache, and its hash is the one the host says.
    world.plain.keep(&good);
    let report = world.ask(&run, Some(&own), NO_FETCH);
    assert_eq!(report["result"], "verified", "{report}");
    assert_eq!(report["reasons"], json!([]));
    assert_eq!(report["vouched"], json!({"plain": {"published": 2}}));
    assert_eq!(report["outsideLockfile"], json!({}));
    let of = &report["signatures"]["plain"];
    assert_eq!((&of["signed"], &of["published"]), (&json!(0), &json!(2)));
    assert_eq!(of.get("withdrawn"), None);
    let says = sentence(&report);
    let first = format!("verified, packages: 2 plain published: {OF_THESE}");
    assert!(says.starts_with(&first), "{says}");
    let count = " plain packages that are what plain's registry has: 2. ";
    assert!(says.contains(count), "{says}");
    assert!(!says.contains("sign"), "{says}");

    // One that the commit's lockfile does not name has its step, and is counted apart.
    let run = world.run(&[world.member("a", &good, "")]);
    let report = world.ask(&run, Some(&own), &gives(&good));
    assert_eq!(report["vouched"], json!({"plain": {"published": 1}}));
    assert_eq!(report["outsideLockfile"], json!({"plain": 1}));
    assert_eq!(report["result"], "verified");
}

/// Class: a package that its host has another archive for, saved by the lockfile that the project wrote.
#[test]
fn a_package_that_is_not_what_its_host_has_differs() {
    use crate::signed::tests::{Index, file, gives, line, sha256};
    use serde_json::json;
    let (good, evil) = (file("good"), file("evil"));
    let own = line("1.0.0", &sha256(&good));
    for given in [None, Some(sha256(&evil))] {
        let is_in_cache = given.is_some();
        let world = Unsigned::new(
            false,
            Index {
                given,
                ..Index::default()
            },
        );
        world.plain.keep(&evil);
        for (names, first) in [
            (
                &["a"][..],
                "differs: 1 plain package is not the one its registry has. ",
            ),
            (
                &["a", "ab"],
                "differs: 2 plain packages are not the ones their registry has. ",
            ),
        ] {
            let members = names.iter().map(|name| world.member(name, &evil, LOCK));
            let run = world.run(&members.collect::<Vec<_>>());
            let report = world.ask(&run, Some(&own), &gives(&good));
            let count = names.len();
            assert_eq!(report["result"], "differs", "{report}");
            let why = json!([{"why": "packages-not-signed", "manager": "plain", "count": count}]);
            assert_eq!(report["reasons"], why);
            let contradicted = json!({"plain": {"contradicted": count}});
            assert_eq!(report["vouched"], contradicted);
            let says = sentence(&report);
            assert!(says.starts_with(first), "{says}");
            assert!(!says.contains("sign"), "{says}");
            let in_cache = format!(" Not as published already in plain's cache: {count}. ");
            assert_eq!(says.contains(&in_cache), is_in_cache, "{says}");
        }
    }
}

/// Each thing that a host with no keys can say, or not say, of a package that the commit's lockfile names, and the sentence of each.
#[test]
fn what_a_host_with_no_keys_says_leaves_the_lockfile_or_not() {
    use crate::signed::tests::{Index, file, line, sha256};
    use serde_json::json;
    let good = file("good");
    let world = Unsigned::new(false, Index::default());
    let run = world.run(&[world.member("a", &good, LOCK)]);
    let own = line("1.0.0", &sha256(&good));
    for (answer, why, says) in [
        ("", "no-version", "1 of which the registry names no archive"),
        (
            &format!("{own}{own}"),
            "no-version",
            "1 of which the registry names no archive",
        ),
        // Of these two nothing is known but that they have no word: one refused, and of the other nobody can say that it was asked.
        (
            REFUSED,
            "no-version",
            "1 of which the registry names no archive",
        ),
        (
            NO_ROOM,
            "no-room",
            "1 with no answer of the registry read, since those about others took all the room there is",
        ),
        (
            TOO_LARGE,
            "too-large",
            "1 of which the registry's answer is too large to be read",
        ),
        (
            &own,
            "no-archive",
            "1 whose published archive could not be had",
        ),
    ] {
        let report = world.ask(&run, Some(answer), &|_| None);
        assert_eq!(report["result"], "unconfirmed", "{report}");
        assert_eq!(report["vouched"], json!({"plain": {"none": 1}}));
        assert_eq!(report["signatures"]["plain"]["unproven"], json!({why: 1}));
        let text = sentence(&report);
        let first = "unconfirmed: nothing differs, and 1 plain package has no proof of being the published one. ";
        assert!(text.starts_with(first), "{text}");
        let without = format!(" Without proof: {says}. ");
        assert!(text.contains(&without), "{text}");
        assert!(!text.contains("sign"), "{text}");
    }
    // Nobody was asked: the lockfile stands, when there is one.
    let report = world.ask(&run, None, NO_FETCH);
    assert_eq!(report["vouched"], json!({"plain": {"locked": 1}}));
    let text = sentence(&report);
    let first = format!("verified, packages: 1 plain locked, their host not asked: {OF_THESE}");
    assert!(text.starts_with(&first), "{text}");
    let run = world.run(&[world.member("a", &good, "")]);
    let report = world.ask(&run, None, NO_FETCH);
    assert_eq!(report["vouched"], json!({"plain": {"none": 1}}));
    let text = sentence(&report);
    let without = " Without proof: 1 which the registry was not asked about. ";
    assert!(text.contains(without), "{text}");
    assert!(!text.contains("sign"), "{text}");
}

/// A version that its host has withdrawn is counted and named, and the result is what it is without that.
#[test]
fn a_withdrawn_version_is_told_and_changes_no_result() {
    use crate::signed::tests::{Index, file, gives, line, sha256};
    use serde_json::json;
    let (good, evil) = (file("good"), file("evil"));
    let world = Unsigned::new(false, Index::default());
    let own = line("1.0.0", &sha256(&good));
    let withdrawn = format!("{} withdrawn\n", own.trim_end());
    let both = [
        world.member("a", &good, LOCK),
        world.member("ab", &evil, LOCK),
    ];
    let clean = world.run(&both[..1]);
    let mixed = world.run(&both);
    for (run, paths) in [
        (&clean, &["vendor/a"][..]),
        (&mixed, &["vendor/a", "vendor/ab"]),
    ] {
        let before = world.ask(run, Some(&own), &gives(&good));
        let report = world.ask(run, Some(&withdrawn), &gives(&good));
        for field in ["result", "reasons", "vouched", "outsideLockfile"] {
            assert_eq!(report[field], before[field], "{field}");
        }
        let count = paths.len();
        let told = json!({"count": count, "paths": paths});
        assert_eq!(report["signatures"]["plain"]["withdrawn"], told);
        let says =
            format!(" plain packages whose version plain's registry has withdrawn: {count}. ");
        assert!(sentence(&report).contains(&says), "{report}");
        assert!(!sentence(&before).contains("withdrawn"), "{before}");
        let offline = world.ask(run, None, NO_FETCH);
        assert_eq!(offline["signatures"]["plain"].get("withdrawn"), None);
        assert!(!sentence(&offline).contains("withdrawn"), "{offline}");
    }
}

/// Class: the words of one host said of the other's packages, and what is new in an answer for one that signs.
#[test]
fn of_two_managers_each_is_told_by_what_its_host_does() {
    use crate::signed::tests::{Index, file, gives, line, sha256};
    use serde_json::json;
    let (good, evil) = (file("good"), file("evil"));
    let world = Unsigned::new(true, Index::default());
    let own = line("1.0.0", &sha256(&good));
    let run = world.run(&[world.member("a", &good, LOCK)]);
    let report = world.ask(&run, Some(&own), &gives(&good));
    assert_eq!(report["result"], "verified", "{report}");
    let vouched = json!({"npm": {"signed": 1}, "plain": {"published": 1}});
    assert_eq!(report["vouched"], vouched);
    let says = sentence(&report);
    let first = format!("verified, packages: 1 npm signed, 1 plain published: {OF_THESE}");
    assert!(says.starts_with(&first), "{says}");
    assert!(says.contains(" npm packages with npm's signature: 1. "));
    let of = &report["signatures"]["npm"];
    let keys: BTreeSet<_> = of.as_object().unwrap().keys().map(|key| &key[..]).collect();
    let want = [
        "signed",
        "other",
        "otherInCache",
        "unproven",
        "unprovenPaths",
    ];
    assert_eq!(keys, BTreeSet::from(want));

    // One that differs does not have the other told so.
    let run = world.run(&[world.member("a", &evil, LOCK)]);
    let report = world.ask(&run, Some(&own), &gives(&good));
    let says = sentence(&report);
    let first =
        "differs: 1 plain package is not the one its registry has. Packages: 1 npm signed. ";
    assert!(says.starts_with(first), "{says}");

    // With nobody asked each says what was not.
    let report = world.ask(&run, None, NO_FETCH);
    let first = "verified, packages: 1 npm locked, their signatures not asked, 1 plain locked, their host not asked: ";
    assert!(sentence(&report).starts_with(first), "{report}");
}

/// Class: a contradiction lost, or a step lent, for a folder that nobody may be asked about.
#[test]
fn a_folder_that_may_not_be_asked_about_is_held_against_what_the_host_said_of_another() {
    use crate::signed::tests::{Index, file, line, sha256};
    use serde_json::json;
    let (good, evil) = (file("good"), file("evil"));
    let world = Unsigned::new(false, Index::default());
    world.plain.keep(&good);
    let withdrawn = format!("{} withdrawn", line("1.0.0", &sha256(&good)).trim_end());
    let unasked = |bytes: &[u8]| {
        let id = hex(&world.plain.id(bytes));
        format!(
            "ref:folder:x;state=swh:1:dir:{id}#other/a;kind=unasked;manager=plain;claims=a@1.0.0;address=host{LOCK}"
        )
    };
    for (bytes, vouched, paths) in [
        (
            &good,
            json!({"published": 1, "locked": 1}),
            &["vendor/a"][..],
        ),
        (
            &evil,
            json!({"published": 1, "contradicted": 1}),
            &["other/a", "vendor/a"],
        ),
    ] {
        let run = world.run(&[world.member("a", &good, LOCK), unasked(bytes)]);
        let report = world.ask(&run, Some(&withdrawn), NO_FETCH);
        assert_eq!(report["vouched"], json!({"plain": vouched}), "{report}");
        let told = &report["signatures"]["plain"]["withdrawn"]["paths"];
        assert_eq!(told, &json!(paths));
        // Folders are counted, also where two have one version.
        let says = " plain packages whose version plain's registry has withdrawn: ";
        let says = format!("{says}{}. ", paths.len());
        assert!(sentence(&report).contains(&says), "{report}");
    }
}

/// Class: an answer that asked its host, hidden by a later one that asked nobody.
#[test]
fn a_published_answer_stands_before_a_later_one_offline() {
    use crate::signed::tests::{Index, file, line, sha256};
    let good = file("good");
    let world = Unsigned::new(false, Index::default());
    world.plain.keep(&good);
    let run = world.run(&[world.member("a", &good, LOCK)]);
    let own = line("1.0.0", &sha256(&good));
    world.ask(&run, Some(&own), NO_FETCH);
    world.ask(&run, None, NO_FETCH);
    let data = world.rig.at("data");
    let full = journal::find(&data, &run).unwrap().unwrap().id;
    let all = journal::verifications(&data, &[&full]).unwrap();
    assert_eq!(all[&full].len(), 2);
    let stands = Verification::standing(&all[&full]).unwrap();
    let vouched = serde_json::to_value(&stands.vouched).unwrap();
    assert_eq!(vouched, serde_json::json!({"plain": {"published": 1}}));
    assert!(!stands.offline);
}
