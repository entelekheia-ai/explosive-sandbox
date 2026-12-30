// SPDX-License-Identifier: Apache-2.0
//! Declarations written for runs recorded over real folders and real small repositories, and checked against them.

use std::ffi::CString;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::time::SystemTime;

use explosive_sandbox_core::certificate::{FOLDER, JOURNAL, MAX_BYTES, PAGE};
use serde_json::{Value, json};

use super::*;
use crate::compose::tests::{Rig, git};
use crate::context::RunContext;
use crate::packages::npm::tests::managers;
use crate::spec::BackendId;
use crate::state::{Entry, FilesRead, JournalEntry, Provenance};
use crate::verdict::{
    Enforced, FilesystemEnforcement, NetworkEnforcement, Strength, TreeEnforcement, Verdict,
    VerdictKind,
};
use crate::verify::{self, Offline, With};

const FILES: &[(&str, &str)] = &[("a", "1"), ("sub/b", "2")];

struct World {
    rig: Rig,
    policy: Policy,
}

/// How a run that is recorded ended.
struct Ran<'a> {
    folder: &'a str,
    spec: Option<&'a RunSpec>,
    exit_code: i32,
    secure: bool,
}

const PASSED: Ran<'static> = Ran {
    folder: "p",
    spec: None,
    exit_code: 0,
    secure: false,
};

fn world() -> World {
    let rig = Rig::new(FILES);
    let policy = Policy {
        project_paths: vec![rig.at("")],
        ..Policy::default()
    };
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(rig.at("data"))
        .unwrap();
    World { rig, policy }
}

fn request() -> Request {
    Request {
        about: "the tests of the parser".to_owned(),
        reading: "they passed; nothing else was looked at".to_owned(),
    }
}

fn spec(argv: &str, secret: &str) -> RunSpec {
    serde_json::from_value(json!({"argv": [argv], "project": "/p", "env": {"TOKEN": secret}}))
        .unwrap()
}

impl World {
    fn data(&self) -> PathBuf {
        self.rig.at("data")
    }

    /// Records a run of `ran.folder` as it is now, and gives its identifier.
    fn record(&self, ran: Ran) -> String {
        let (members, packages) = self.rig.composed(&self.rig.at(ran.folder), &[]);
        let run = RunContext::mint(Entry::Cli, None, ran.secure);
        let ended = Verdict {
            verdict: VerdictKind::Ok,
            exit_code: Some(ran.exit_code),
            refusal: None,
            enforced: Some(Enforced {
                memory: Strength::Hard,
                network: NetworkEnforcement::Blocked,
                filesystem: FilesystemEnforcement::Clone,
                pids: Strength::Hard,
                disk: Strength::Soft,
                tree: TreeEnforcement::Contained,
            }),
            backend: Some(BackendId::AppleContainer),
            ..Verdict::refused(Refusal::unkeyed("x"), None, None)
        };
        let entry = if ran.secure {
            JournalEntry::ended_without_text(&run, ran.spec, &ended)
        } else {
            JournalEntry::ended(&run, ran.spec, ended)
        };
        let entry = entry.with_provenance(Provenance {
            stage_ms: 0,
            members: Some(members.list),
            files: FilesRead::default(),
            packages,
            changed: None,
            container_signed_by_apple: None,
            image: None,
            filled: None,
            spec_hash: ran.spec.map(spec_hash),
            folder: ran.spec.and_then(|spec| spec.project.clone()),
        });
        let dir = self.rig.at("data/journal");
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700).create(&dir).unwrap();
        std::fs::write(dir.join("journal.lock"), "").unwrap();
        let lines = std::fs::read_to_string(dir.join("runs.jsonl")).unwrap_or_default();
        let line = entry.to_line().unwrap();
        std::fs::write(dir.join("runs.jsonl"), format!("{lines}{line}\n")).unwrap();
        for file in ["journal.lock", "runs.jsonl"] {
            let mode = PermissionsExt::from_mode(0o600);
            std::fs::set_permissions(dir.join(file), mode).unwrap();
        }
        run.id
    }

    fn ask(&self, run: &str, folder: &str) -> Result<Verification, Refusal> {
        let cache = self.rig.at("npm");
        let with = With {
            managers: &managers(Some(&cache), None),
            network: Err(Offline::Requested),
            stop: &|| false,
        };
        let (answer, kept) = verify::verify(&self.data(), run, &self.rig.at(folder), None, with);
        kept.ok_or_else(|| answer.unwrap_err())
    }

    fn declare_in(
        &self,
        run: &str,
        folder: &str,
        spec: Option<&RunSpec>,
    ) -> Result<Declared, Refusal> {
        declare(
            &self.data(),
            run,
            &self.rig.at(folder),
            &request(),
            spec,
            &self.policy,
            None,
            Consent::Own,
            &|| self.ask(run, folder),
            &|| false,
        )
    }

    fn declare(&self, run: &str) -> Result<Declared, Refusal> {
        self.declare_in(run, "p", None)
    }

    /// A run that passed and its declaration.
    fn declared(&self) -> Declared {
        let run = self.record(PASSED);
        self.declare(&run).unwrap()
    }

    fn check(&self, file: &Path) -> Checked {
        check(&self.data(), file, &self.rig.at("p"))
    }

    fn records(&self) -> Vec<String> {
        names(&self.rig.at("data/certificates"))
    }

    /// Nothing of a declaration is in the repository, and no record was made.
    fn wrote_nothing(&self) {
        for path in ["p/.explosive-sandbox", "data/certificates"] {
            assert!(self.rig.at(path).symlink_metadata().is_err(), "{path}");
        }
    }
}

fn names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<_> = entries
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn fifo(path: &Path) {
    let path = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a valid C string.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn written_at(path: &Path) -> (Vec<u8>, SystemTime, u64) {
    let is = std::fs::metadata(path).unwrap();
    (
        std::fs::read(path).unwrap(),
        is.modified().unwrap(),
        is.ino(),
    )
}

#[test]
fn the_first_declaration_makes_the_page_and_the_second_leaves_it() {
    let w = world();
    let run = w.record(PASSED);
    let first = w.declare(&run).unwrap();
    assert_eq!(first.page_not_written, None);
    let root = w.rig.at("p").join(FOLDER);
    let page = std::fs::read_to_string(root.join(PAGE)).unwrap();
    let version = format!("/blob/v{}/", env!("CARGO_PKG_VERSION"));
    assert!(page.contains(&version) && !page.contains("{version}"));
    let before = written_at(&root.join(PAGE));

    let declaration = read(&first.path);
    assert_eq!(
        declaration["commit"],
        git(&w.rig.at("p"), &["rev-parse", "HEAD"])
    );
    assert_eq!(declaration["about"], request().about);
    assert_eq!(declaration["record"], format!("sha256:{}", first.digest));
    assert_eq!(declaration.get("projectFolder"), None);
    assert_eq!(first.path.parent().unwrap(), root.join(JOURNAL));
    assert_eq!(
        std::fs::metadata(&first.path).unwrap().mode() & 0o7777,
        0o644
    );
    assert_eq!(
        std::fs::metadata(root.join(JOURNAL)).unwrap().mode() & 0o7777,
        0o755
    );

    let second = w.declare(&run).unwrap();
    assert_eq!(second.page_not_written, None);
    assert_eq!(written_at(&root.join(PAGE)), before);
    assert_ne!(first.path, second.path);
    let mut records = vec![first.digest.clone(), second.digest.clone()];
    records.sort();
    assert_eq!(w.records(), records);
    for one in [&first, &second] {
        let record = w.rig.at("data/certificates").join(&one.digest);
        assert_eq!(
            names(&record),
            [
                "declaration.json",
                "random",
                "run.json",
                "verification.json"
            ]
        );
        assert_eq!(std::fs::metadata(&record).unwrap().mode() & 0o7777, 0o700);
        for part in names(&record) {
            assert_eq!(
                std::fs::metadata(record.join(part)).unwrap().mode() & 0o7777,
                0o600
            );
        }
        let checked = w.check(&one.path);
        assert_eq!(checked.exit_code(), 0, "{}", checked.summary);
        assert_eq!(checked.outcome, Outcome::Agrees);
    }
}

#[test]
fn a_page_that_is_there_by_any_name_stays_as_it_is() {
    for (name, kind) in [
        ("README.md", "file"),
        ("readme.md", "file"),
        ("ReadMe.MD", "folder"),
        ("README.md", "link"),
        ("readme.MD", "dangling"),
        ("README.md", "pipe"),
    ] {
        let w = world();
        let outside = w.rig.at("outside");
        std::fs::write(&outside, "theirs").unwrap();
        // The answer is kept while the repository is clean, and the name is planted afterwards.
        let run = w.record(PASSED);
        w.ask(&run, "p").unwrap();
        let root = w.rig.at("p").join(FOLDER);
        std::fs::create_dir(&root).unwrap();
        let page = root.join(name);
        match kind {
            "file" => std::fs::write(&page, "theirs").unwrap(),
            "folder" => {
                std::fs::create_dir(&page).unwrap();
                std::fs::write(page.join("f"), "theirs").unwrap();
            }
            "link" => symlink(&outside, &page).unwrap(),
            "dangling" => symlink(w.rig.at("nowhere"), &page).unwrap(),
            _ => fifo(&page),
        }
        let kept = page.symlink_metadata().unwrap().modified().unwrap();
        let declared = w
            .declare(&run)
            .unwrap_or_else(|e| panic!("{name} {kind}: {}", e.reason));
        assert_eq!(declared.page_not_written, None, "{name} {kind}");
        assert_eq!(names(&root), {
            let mut left = vec![JOURNAL.to_owned(), name.to_owned()];
            left.sort();
            left
        });
        assert_eq!(page.symlink_metadata().unwrap().modified().unwrap(), kept);
        assert_eq!(std::fs::read(&outside).unwrap(), b"theirs");
        assert!(w.rig.at("nowhere").symlink_metadata().is_err());
    }
}

/// Class: what a hostile repository can have where a folder of ours goes.
#[test]
fn nothing_is_written_through_what_is_in_the_place_of_a_folder() {
    let places = [
        vec![FOLDER],
        vec![".Explosive-Sandbox"],
        vec![FOLDER, JOURNAL],
        vec![FOLDER, "JOURNAL"],
    ];
    for place in places {
        for kind in ["link", "file-link", "dangling", "file", "pipe"] {
            let w = world();
            let run = w.record(PASSED);
            // The answer is kept while the repository is clean; what is planted afterwards must stop the writing.
            w.ask(&run, "p").unwrap();
            let outside = w.rig.at("outside");
            std::fs::create_dir(&outside).unwrap();
            std::fs::write(outside.join("f"), "theirs").unwrap();
            let at = place.iter().fold(w.rig.at("p"), |at, step| at.join(step));
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            match kind {
                "link" => symlink(&outside, &at).unwrap(),
                "file-link" => symlink(outside.join("f"), &at).unwrap(),
                "dangling" => symlink(w.rig.at("nowhere"), &at).unwrap(),
                "file" => std::fs::write(&at, "theirs").unwrap(),
                _ => fifo(&at),
            }
            let what = format!("{place:?} {kind}");
            let spec =
                serde_json::from_value(json!({"argv": ["x"], "project": w.rig.at("p")})).unwrap();
            assert!(
                before(&spec, &request(), false, &w.policy).is_err(),
                "{what}"
            );
            assert!(w.declare(&run).is_err(), "{what}");
            assert_eq!(names(&outside), ["f"], "{what}");
            assert_eq!(
                std::fs::read(outside.join("f")).unwrap(),
                b"theirs",
                "{what}"
            );
            assert!(w.rig.at("nowhere").symlink_metadata().is_err(), "{what}");
            assert_eq!(w.records(), Vec::<String>::new(), "{what}");
        }
    }
}

#[test]
fn the_hash_of_a_spec_is_of_the_test_and_not_of_the_words_about_it() {
    let of = |more: Value| {
        let mut spec = json!({"argv": ["x"], "files": {"a": "b"}});
        spec.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        spec_hash(&serde_json::from_value(spec).unwrap())
    };
    assert_eq!(of(json!({})), of(json!({"description": "Tests it"})));
    assert_ne!(of(json!({})), of(json!({"cwd": "a"})));
}

/// Class: a yes about one folder that lets another's packages be asked about.
#[test]
fn a_run_was_of_its_own_folder_and_of_no_other_that_has_its_commit() {
    let w = world();
    let project = w.rig.at("p").canonicalize().unwrap();
    let spec: RunSpec = serde_json::from_value(json!({"argv": ["x"], "project": project})).unwrap();
    let run = w.record(Ran {
        spec: Some(&spec),
        ..PASSED
    });
    assert!(ran_in(&w.data(), &run, &project));
    assert!(!ran_in(&w.data(), "none", &project));
    let clone = project.with_file_name("clone");
    std::fs::rename(&project, &clone).unwrap();
    assert!(!ran_in(&w.data(), &run, &clone));
    std::os::unix::fs::symlink(&clone, &project).unwrap();
    for dir in [&project, &clone] {
        assert!(!ran_in(&w.data(), &run, dir), "{dir:?}");
    }
}

/// Class: a declaration that nobody said yes to, whatever is resolved before it is written.
#[test]
fn it_is_written_only_where_a_person_said_yes_to_it() {
    let w = world();
    let run = w.record(PASSED);
    let root = w.rig.at("p").canonicalize().unwrap();
    let elsewhere = root.parent().unwrap().to_owned();
    let by = |consent| {
        declare(
            &w.data(),
            &run,
            &w.rig.at("p"),
            &request(),
            None,
            &w.policy,
            None,
            consent,
            &|| w.ask(&run, "p"),
            &|| false,
        )
    };
    assert!(by(Consent::Nobody).unwrap_err().reason.contains("say yes"));
    assert!(
        by(Consent::Shown(&elsewhere))
            .unwrap_err()
            .reason
            .contains("another one")
    );
    w.wrote_nothing();
    assert!(by(Consent::Shown(&root)).unwrap().path.starts_with(&root));
}

/// Class: a folder that whoever asks chose. It has the same folders in it as a repository, and the repository gets nothing.
#[test]
fn another_folder_has_the_declaration_and_only_what_the_policy_admits_when_a_model_names_it() {
    use std::os::unix::fs::symlink;
    let w = world();
    let run = w.record(PASSED);
    let to = |folder: &str, by_policy| {
        let folder = w.rig.at(folder);
        declare(
            &w.data(),
            &run,
            &w.rig.at("p"),
            &request(),
            None,
            &Policy {
                project_paths: vec![w.rig.at("p"), w.rig.at("admitted")],
                ..w.policy.clone()
            },
            Some(Destination {
                folder: &folder,
                by_policy,
            }),
            Consent::Own,
            &|| w.ask(&run, "p"),
            &|| false,
        )
    };
    for folder in ["admitted", "elsewhere"] {
        std::fs::create_dir(w.rig.at(folder)).unwrap();
    }
    std::fs::create_dir_all(w.rig.at("admitted/other/.git")).unwrap();
    std::fs::create_dir(w.rig.at("admitted/other/in")).unwrap();
    let why = to("admitted/other/in", true).unwrap_err().reason;
    assert!(why.contains("another repository"), "{why}");
    std::fs::remove_dir_all(w.rig.at("admitted/other")).unwrap();
    for own in [FOLDER.to_string(), format!("{FOLDER}/{JOURNAL}")] {
        std::fs::create_dir_all(w.rig.at("admitted").join(own).join(".git")).unwrap();
        let why = to("admitted", true).unwrap_err().reason;
        assert!(why.contains("of its own"), "{why}");
        std::fs::remove_dir_all(w.rig.at("admitted").join(FOLDER)).unwrap();
    }
    let why = to("p/.git", true).unwrap_err().reason;
    assert!(why.contains("`.git`"), "{why}");
    symlink(w.rig.at("elsewhere"), w.rig.at("admitted/link")).unwrap();
    for (folder, by_policy) in [
        ("elsewhere", true),
        ("admitted/link", true),
        ("none", false),
    ] {
        let refusal = to(folder, by_policy).unwrap_err();
        let is_policys = refusal.key.as_deref() == Some("projectPaths");
        assert_eq!(is_policys, by_policy, "{folder}: {refusal:?}");
    }
    assert_eq!(names(&w.rig.at("elsewhere")), Vec::<String>::new());
    w.wrote_nothing();

    for (folder, by_policy, real) in [
        ("admitted", true, "admitted"),
        // A person can choose a link, and where it leads is what is said.
        ("admitted/link", false, "elsewhere"),
    ] {
        let one = to(folder, by_policy).unwrap();
        let journal = w.rig.at(real).join(FOLDER).join(JOURNAL);
        assert_eq!(one.path.parent().unwrap(), journal.canonicalize().unwrap());
        assert_eq!(names(&w.rig.at(real).join(FOLDER)), [PAGE, JOURNAL]);
        assert_eq!(w.check(&one.path).exit_code(), 0);
        let page = std::fs::read_to_string(w.rig.at(real).join(FOLDER).join(PAGE)).unwrap();
        assert_eq!(page, super::page(false));
    }
    assert!(w.rig.at("p").join(FOLDER).symlink_metadata().is_err());

    // Its own root is the repository, whichever way it was named.
    to("p", false).unwrap();
    let page = std::fs::read_to_string(w.rig.at("p").join(FOLDER).join(PAGE)).unwrap();
    assert_eq!(page, super::page(true));

    // What is there already is theirs, as in a repository.
    std::fs::remove_dir_all(w.rig.at("elsewhere").join(FOLDER)).unwrap();
    symlink(w.rig.at("admitted"), w.rig.at("elsewhere").join(FOLDER)).unwrap();
    assert!(to("elsewhere", false).is_err());
    assert_eq!(names(&w.rig.at("admitted")), [FOLDER, "link"]);
}

#[test]
fn a_name_that_is_taken_is_never_written_to() {
    let t = tempfile::tempdir().unwrap();
    let dir = crate::stage::open_dir(t.path()).unwrap();
    let outside = t.path().join("outside");
    std::fs::write(&outside, "theirs").unwrap();
    std::fs::write(t.path().join("file"), "theirs").unwrap();
    std::fs::create_dir(t.path().join("folder")).unwrap();
    symlink(&outside, t.path().join("link")).unwrap();
    symlink(t.path().join("nowhere"), t.path().join("dangling")).unwrap();
    fifo(&t.path().join("pipe"));
    for name in ["file", "folder", "link", "dangling", "pipe", "FILE"] {
        assert!(new_file(&dir, name, b"ours", 0o644).is_err(), "{name}");
        assert!(t.path().join(name).symlink_metadata().is_ok(), "{name}");
    }
    assert_eq!(std::fs::read(&outside).unwrap(), b"theirs");
    assert!(t.path().join("nowhere").symlink_metadata().is_err());
    new_file(&dir, "new", b"ours", 0o644).unwrap();
    assert_eq!(std::fs::read(t.path().join("new")).unwrap(), b"ours");
}

#[test]
fn a_declaration_that_cannot_be_written_leaves_no_record() {
    let w = world();
    let run = w.record(PASSED);
    let first = w.declare(&run).unwrap();
    let journal = first.path.parent().unwrap().to_owned();
    std::fs::set_permissions(&journal, PermissionsExt::from_mode(0o500)).unwrap();
    // The same run, whose answer is kept: the repository now has a file that a later run would not be verified with.
    let refused = w.declare(&run);
    std::fs::set_permissions(&journal, PermissionsExt::from_mode(0o755)).unwrap();
    let reason = refused.unwrap_err().reason;
    assert!(reason.contains("cannot be written"), "{reason}");
    assert_eq!(w.records(), [first.digest]);
    assert_eq!(names(&journal).len(), 1);
}

#[test]
fn a_run_that_gets_no_declaration_writes_nothing() {
    for what in ["differs", "unconfirmed", "failed", "secure"] {
        let w = world();
        match what {
            "differs" => w.rig.write(&[("a", "other")]),
            "unconfirmed" => w.rig.write(&[("new", "n")]),
            _ => {}
        }
        let run = w.record(Ran {
            exit_code: i32::from(what == "failed"),
            secure: what == "secure",
            ..PASSED
        });
        let refusal = w.declare(&run).unwrap_err();
        assert!(
            refusal.reason.contains("no declaration") || what == "differs",
            "{}",
            refusal.reason
        );
        w.wrote_nothing();
        // Also once the answer is kept, and nothing is asked again of one that differs.
        assert!(w.declare(&run).is_err(), "{what}");
        if what == "differs" {
            let again = declare(
                &w.data(),
                &run,
                &w.rig.at("p"),
                &request(),
                None,
                &w.policy,
                None,
                Consent::Own,
                &|| panic!("an answer that differs is the end"),
                &|| false,
            );
            assert!(again.unwrap_err().reason.contains("differ"));
        }
        w.wrote_nothing();
    }
}

#[test]
fn a_kept_answer_writes_nothing_in_a_repository_without_the_commit_or_the_folder() {
    let w = world();
    let run = w.record(PASSED);
    w.ask(&run, "p").unwrap();
    let never = || -> Result<Verification, Refusal> { panic!("the answer is kept") };
    let on = |folder: &str| {
        declare(
            &w.data(),
            &run,
            &w.rig.at(folder),
            &request(),
            None,
            &w.policy,
            None,
            Consent::Own,
            &never,
            &|| false,
        )
    };
    assert!(on("p/sub").is_err(), "another folder");
    w.wrote_nothing();
    std::fs::remove_dir_all(w.rig.at("p/.git")).unwrap();
    assert!(on("p").is_err(), "no repository");
    git(&w.rig.at("p"), &["init", "-q", "-b", "main"]);
    w.rig.write(&[("a", "another history")]);
    w.rig.commit();
    assert!(on("p").is_err(), "without the commit");
    w.wrote_nothing();
}

#[test]
fn a_spec_that_is_another_is_refused_and_another_value_of_a_variable_is_taken() {
    let w = world();
    let ran = spec("cargo", "SECRET-ran");
    let run = w.record(Ran {
        spec: Some(&ran),
        ..PASSED
    });
    let refused = w.declare_in(&run, "p", Some(&spec("make", "SECRET-ran")));
    assert!(refused.unwrap_err().reason.contains("spec"));
    w.wrote_nothing();
    let declared = w
        .declare_in(&run, "p", Some(&spec("cargo", "SECRET-given")))
        .unwrap();
    let record = w.rig.at("data/certificates").join(&declared.digest);
    assert_eq!(read(&record.join("spec.json"))["env"], json!({"TOKEN": ""}));
    for file in names(&record) {
        let bytes = std::fs::read(record.join(&file)).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains("SECRET"),
            "{file}"
        );
    }
    let journal = std::fs::read_to_string(w.rig.at("data/journal/runs.jsonl")).unwrap();
    assert!(!journal.contains("SECRET"));
    assert_eq!(w.check(&declared.path).exit_code(), 0);

    let unhashed = w.record(PASSED);
    let refused = w.declare_in(&unhashed, "p", Some(&ran));
    assert!(refused.unwrap_err().reason.contains("hash"));
}

#[test]
fn a_folder_of_a_repository_is_named_and_its_file_is_at_the_root() {
    let w = world();
    let run = w.record(Ran {
        folder: "p/sub",
        ..PASSED
    });
    let declared = w.declare_in(&run, "p/sub", None).unwrap();
    assert_eq!(read(&declared.path)["projectFolder"], "sub");
    assert_eq!(
        declared.path.parent().unwrap(),
        w.rig.at("p").join(FOLDER).join(JOURNAL)
    );
    assert!(w.rig.at("p/sub").join(FOLDER).symlink_metadata().is_err());
    let checked = check(&w.data(), &declared.path, &w.rig.at("p/sub"));
    assert_eq!(checked.exit_code(), 0, "{}", checked.summary);
}

#[test]
fn a_root_the_policy_does_not_admit_is_refused_naming_the_key() {
    let mut w = world();
    let run = w.record(Ran {
        folder: "p/sub",
        ..PASSED
    });
    w.policy.project_paths = vec![w.rig.at("p/sub")];
    let refusal = w.declare_in(&run, "p/sub", None).unwrap_err();
    assert_eq!(
        refusal.key.as_deref(),
        Some("projectPaths"),
        "{}",
        refusal.reason
    );
    w.wrote_nothing();
    let spec =
        serde_json::from_value(json!({"argv": ["x"], "project": w.rig.at("p/sub")})).unwrap();
    let refusal = before(&spec, &request(), false, &w.policy).unwrap_err();
    assert_eq!(refusal.key.as_deref(), Some("projectPaths"));
}

#[test]
fn a_cancelled_call_writes_nothing() {
    let w = world();
    let run = w.record(PASSED);
    let cancelled = declare(
        &w.data(),
        &run,
        &w.rig.at("p"),
        &request(),
        None,
        &w.policy,
        None,
        Consent::Own,
        &|| w.ask(&run, "p"),
        &|| true,
    );
    assert!(cancelled.unwrap_err().reason.contains("cancelled"));
    w.wrote_nothing();
}

/// The record of a run that printed much takes long to write, and the call can end in between.
#[test]
fn a_call_cancelled_while_the_record_is_made_leaves_neither() {
    let w = world();
    let run = w.record(PASSED);
    let asked = std::cell::Cell::new(0);
    let cancelled = declare(
        &w.data(),
        &run,
        &w.rig.at("p"),
        &request(),
        None,
        &w.policy,
        None,
        Consent::Own,
        &|| w.ask(&run, "p"),
        &|| asked.replace(asked.get() + 1) > 0,
    );
    assert!(cancelled.unwrap_err().reason.contains("cancelled"));
    assert_eq!(asked.get(), 2);
    assert_eq!(w.records().len(), 0);
    assert!(!w.rig.at("p/.explosive-sandbox").exists());
}

/// The comparison can take minutes. What is written goes to the folder that the policy admitted, and not to where its path leads by
/// then.
#[test]
fn a_folder_changed_for_another_while_it_was_compared_gets_nothing() {
    let w = world();
    let at = |path: &str| w.rig.at(path);
    for zone in ["zone", "outside"] {
        std::fs::create_dir(at(zone)).unwrap();
        let copied = std::process::Command::new("cp")
            .arg("-R")
            .args([at("p"), at(zone)])
            .status();
        assert!(copied.unwrap().success());
    }
    let run = w.record(Ran {
        folder: "zone/p",
        ..PASSED
    });
    let policy = Policy {
        project_paths: vec![at("zone/p")],
        ..Policy::default()
    };
    let declared = declare(
        &w.data(),
        &run,
        &at("zone/p"),
        &request(),
        None,
        &policy,
        None,
        Consent::Own,
        &|| {
            let answer = w.ask(&run, "zone/p");
            std::fs::rename(at("zone"), at("moved")).unwrap();
            symlink(at("outside"), at("zone")).unwrap();
            answer
        },
        &|| false,
    );
    declared.unwrap();
    assert!(!at("outside/p/.explosive-sandbox").exists());
    assert_eq!(names(&at("moved/p/.explosive-sandbox/journal")).len(), 1);
}

#[test]
fn there_is_room_for_a_record_until_all_have_so_many_bytes() {
    let w = world();
    let folder = |w: &World| records(&w.data()).unwrap().unwrap();
    let run = w.record(PASSED);
    w.declare(&run).unwrap();
    let size: u64 = PARTS
        .iter()
        .filter_map(|(part, _)| {
            let at = w
                .rig
                .at("data/certificates")
                .join(&w.records()[0])
                .join(part);
            Some(at.metadata().ok()?.len())
        })
        .sum();
    assert!(!has_room(&folder(&w), size).unwrap());
    assert!(has_room(&folder(&w), size + 1).unwrap());
    w.declare(&run).unwrap();
    assert!(!has_room(&folder(&w), size + 1).unwrap());
}

/// Class: the same content written so that a person reads another. Only the file as it was written agrees.
#[test]
fn a_file_laid_out_in_another_way_is_not_said_to_be_good() {
    let w = world();
    let declared = w.declared();
    let text = std::fs::read_to_string(&declared.path).unwrap();
    let with = |text: &str| {
        std::fs::write(&declared.path, text).unwrap();
        w.check(&declared.path)
    };
    let value: Value = serde_json::from_str(&text).unwrap();
    let enforced = value["enforced"].as_object().unwrap();
    let words: Vec<_> = ["memory", "network", "filesystem", "pids", "disk", "tree"]
        .map(|w| &enforced[w])
        .into();
    let mut unnamed = value.clone();
    unnamed["enforced"] = json!(words);
    for other in [
        text.replace("\"disk\": ", &format!("\"disk\": {}", " ".repeat(5000))),
        text.replace("  \"by\"", &format!("{}  \"by\"", "\n".repeat(3000))),
        text.replace("parser", "p\\u0061rser"),
        text.replace("{\n  \"commit\"", "{\n  \"testFiles\": 0,\n  \"commit\""),
        serde_json::to_string_pretty(&unnamed).unwrap(),
        value.to_string(),
        format!("{text}\n"),
        text.replace('\n', "\r"),
    ] {
        assert_ne!(other, text);
        let checked = with(&other);
        assert_ne!(checked.exit_code(), 0, "{other}");
    }
    assert_eq!(with(&text).exit_code(), 0);
    assert_eq!(with(&text.replace('\n', "\r\n")).exit_code(), 0);
}

/// The records of other runs use up the room, and the next one is told which folder to look at.
#[test]
fn no_declaration_is_written_when_there_is_no_room_for_its_record() {
    let w = world();
    let run = w.record(PASSED);
    let full = w.rig.at("data/certificates/full");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700).create(&full).unwrap();
    // It takes no room on the disk.
    let part = File::create(full.join("run.json")).unwrap();
    part.set_len(MAX_RECORDS).unwrap();
    let why = w.declare(&run).unwrap_err().reason;
    assert!(
        why.contains("1024 MiB") && why.contains("certificates"),
        "{why}"
    );
    assert_eq!(w.records(), ["full"]);
    assert!(!w.rig.at("p/.explosive-sandbox").exists());
    part.set_len(MAX_RECORDS - 1).unwrap();
    w.declare(&run).unwrap();
}

/// Who lists the folder reads a day and a commit in each name.
#[test]
fn a_file_with_another_name_than_its_own_is_told() {
    let w = world();
    let declared = w.declared();
    assert!(
        !w.check(&declared.path)
            .summary
            .contains("name it was written with")
    );
    let other = declared
        .path
        .with_file_name("2031-01-01-ffffffffffff-00000000.json");
    std::fs::rename(&declared.path, &other).unwrap();
    let checked = w.check(&other);
    assert_eq!(checked.exit_code(), 0);
    assert!(
        checked.summary.contains("name it was written with"),
        "{checked:?}"
    );
}

#[test]
fn a_text_that_is_not_seen_as_it_is_is_refused_before_anything() {
    let w = world();
    let run = w.record(PASSED);
    for (about, reading) in [
        ("a\nb", "r"),
        ("a", "r\u{202e}"),
        ("", "r"),
        ("a", "r\u{1b}[2J"),
    ] {
        let request = Request {
            about: about.to_owned(),
            reading: reading.to_owned(),
        };
        let refused = declare(
            &w.data(),
            &run,
            &w.rig.at("p"),
            &request,
            None,
            &w.policy,
            None,
            Consent::Own,
            &|| panic!("nothing is asked"),
            &|| false,
        );
        assert!(refused.is_err(), "{about:?} {reading:?}");
    }
    w.wrote_nothing();
}

#[test]
fn before_a_run_it_is_said_that_there_would_be_no_declaration() {
    let w = world();
    let on = |folder: &str| -> RunSpec {
        serde_json::from_value(json!({"argv": ["x"], "project": w.rig.at(folder)})).unwrap()
    };
    before(&on("p"), &request(), false, &w.policy).unwrap();
    before(&on("p/sub"), &request(), false, &w.policy).unwrap();
    w.wrote_nothing();
    let ask = |spec: &RunSpec, secure| before(spec, &request(), secure, &w.policy);
    assert!(ask(&on("p"), true).is_err());
    assert!(
        ask(
            &RunSpec {
                secure: true,
                ..on("p")
            },
            false
        )
        .is_err()
    );
    assert!(
        ask(
            &RunSpec {
                project: None,
                ..on("p")
            },
            false
        )
        .is_err()
    );
    let blank = Request {
        about: " ".to_owned(),
        ..request()
    };
    assert!(before(&on("p"), &blank, false, &w.policy).is_err());
    std::fs::create_dir(w.rig.at("p/untracked")).unwrap();
    assert!(
        ask(&on("p/untracked"), false).is_err(),
        "no commit has the folder"
    );
    std::fs::create_dir(w.rig.at("plain")).unwrap();
    assert!(ask(&on("plain"), false).is_err(), "no repository");
    std::fs::create_dir(w.rig.at("empty")).unwrap();
    git(&w.rig.at("empty"), &["init", "-q"]);
    assert!(ask(&on("empty"), false).is_err(), "no commit");
    w.wrote_nothing();
    std::fs::create_dir(w.rig.at("p").join(FOLDER)).unwrap();
    std::fs::write(w.rig.at("p").join(FOLDER).join(JOURNAL), "x").unwrap();
    let refusal = ask(&on("p"), false).unwrap_err();
    assert!(
        refusal.reason.contains("not a folder"),
        "{}",
        refusal.reason
    );
}

#[test]
fn one_changed_byte_in_any_part_of_the_record_contradicts() {
    let w = world();
    let ran = spec("cargo", "v");
    let run = w.record(Ran {
        spec: Some(&ran),
        ..PASSED
    });
    let declared = w.declare_in(&run, "p", Some(&ran)).unwrap();
    let record = w.rig.at("data/certificates").join(&declared.digest);
    let parts = names(&record);
    assert_eq!(
        parts,
        [
            "declaration.json",
            "random",
            "run.json",
            "spec.json",
            "verification.json"
        ]
    );
    let contradicted = |what: &str| {
        let checked = w.check(&declared.path);
        assert_eq!(checked.exit_code(), 1, "{what}: {}", checked.summary);
        assert_eq!(checked.record, RecordFound::Differs, "{what}");
    };
    for part in &parts {
        let path = record.join(part);
        let bytes = std::fs::read(&path).unwrap();
        let mut changed = bytes.clone();
        changed[bytes.len() / 2] ^= 1;
        std::fs::write(&path, &changed).unwrap();
        contradicted(part);
        std::fs::remove_file(&path).unwrap();
        contradicted(&format!("{part} removed"));
        std::fs::write(w.rig.at("copy"), &bytes).unwrap();
        symlink(w.rig.at("copy"), &path).unwrap();
        contradicted(&format!("{part} linked"));
        std::fs::remove_file(&path).unwrap();
        fifo(&path);
        contradicted(&format!("{part} a pipe"));
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o600)).unwrap();
    }
    assert_eq!(w.check(&declared.path).exit_code(), 0);
}

#[test]
fn a_field_changed_with_the_record_kept_is_not_said_to_be_good() {
    let w = world();
    let declared = w.declared();
    let original = read(&declared.path);
    let changed = [
        ("commit", json!("0".repeat(40))),
        ("testedAt", json!("2001-01-01")),
        ("about", json!("something else")),
        ("reading", json!("nothing was found")),
        ("projectFolder", json!("sub")),
        ("packages", json!({"npm": {"signed": 1}})),
        ("outsideLockfile", json!({"npm": 1})),
        ("excepted", json!(1)),
        ("testFiles", json!(1)),
        (
            "enforced",
            json!({"memory": "soft", "network": "blocked", "filesystem": "clone", "pids": "hard", "disk": "soft", "tree": "contained"}),
        ),
        ("by", json!("explosive-sandbox 0.0.1")),
    ];
    for (field, value) in changed {
        let mut one = original.clone();
        one[field] = value;
        std::fs::write(&declared.path, serde_json::to_vec_pretty(&one).unwrap()).unwrap();
        let checked = w.check(&declared.path);
        assert_eq!(checked.exit_code(), 1, "{field}: {}", checked.summary);
    }
}

#[test]
fn what_is_no_declaration_is_said_to_be_none_and_no_text_of_it_is_repeated() {
    let w = world();
    let declared = w.declared();
    let original = read(&declared.path);
    let none = |what: &str, file: &Path| {
        let checked = w.check(file);
        assert_eq!(checked.exit_code(), 2, "{what}: {}", checked.summary);
        assert_eq!(checked.record, RecordFound::NotLooked);
        assert!(!checked.summary.contains("MARK"), "{}", checked.summary);
    };
    for (field, value) in [
        ("record", json!("sha256:../../MARK")),
        ("record", json!(format!("sha256:{}", "A".repeat(64)))),
        ("record", json!("")),
        ("about", json!("MARK\u{1b}[2J")),
        ("reading", json!("MARK\u{202e}")),
        ("projectFolder", json!("MARK\nx")),
        ("by", json!("explosive-sandbox 999.0.0")),
        ("MARK", json!(true)),
        ("commit", json!("MARK")),
    ] {
        let mut one = original.clone();
        one[field] = value;
        std::fs::write(&declared.path, serde_json::to_vec(&one).unwrap()).unwrap();
        none(field, &declared.path);
    }
    let file = w.rig.at("file");
    let mut long = serde_json::to_vec(&original).unwrap();
    long.resize(MAX_BYTES as usize + 1, b' ');
    std::fs::write(&file, long).unwrap();
    none("over the bound", &file);
    std::fs::write(&file, "MARK").unwrap();
    none("not JSON", &file);
    std::fs::write(&declared.path, serde_json::to_vec(&original).unwrap()).unwrap();
    symlink(&declared.path, w.rig.at("link")).unwrap();
    none("a link", &w.rig.at("link"));
    fifo(&w.rig.at("pipe"));
    none("a pipe", &w.rig.at("pipe"));
    none("nothing", &w.rig.at("nothing"));
    none("a folder", &w.rig.at("p"));
}

#[test]
fn what_cannot_be_checked_on_this_machine_is_said_apart() {
    let w = world();
    let declared = w.declared();
    std::fs::create_dir(w.rig.at("plain")).unwrap();
    let elsewhere = check(&w.data(), &declared.path, &w.rig.at("plain"));
    assert_eq!(elsewhere.exit_code(), 3, "{}", elsewhere.summary);
    assert_eq!(
        (elsewhere.commit, elsewhere.record),
        (CommitFound::Absent, RecordFound::Agrees)
    );
    assert!(
        elsewhere.summary.contains("commit"),
        "{}",
        elsewhere.summary
    );
    let other = check(&w.rig.at("another"), &declared.path, &w.rig.at("p"));
    assert_eq!(other.exit_code(), 3, "{}", other.summary);
    assert_eq!(
        (other.commit, other.record),
        (CommitFound::There, RecordFound::Absent)
    );
    assert!(other.summary.contains("record"), "{}", other.summary);
}

/// Which commit a run started from does not depend on the package managers known where it is asked.
#[test]
fn the_commit_of_a_run_with_packages_of_any_manager_is_found() {
    let w = world();
    w.rig.write(&[(
        "node_modules/left/package.json",
        r#"{"name":"left","version":"1.0.0"}"#,
    )]);
    let run = w.record(PASSED);
    let entry = crate::journal::find(&w.data(), &run).unwrap().unwrap();
    assert!(
        entry.sets.as_ref().unwrap()["over"]
            .iter()
            .any(|m| m.contains("ref:pkg:") || m.contains("manager="))
    );
    assert_eq!(
        verify::has_run_commit(&entry, &w.rig.at("p")).unwrap(),
        git(&w.rig.at("p"), &["rev-parse", "HEAD"])
    );
}

/// The form of the digest, built here by hand from the files: a change of it would leave the records of before unreadable.
#[test]
fn the_digest_of_a_record_is_of_its_parts_in_their_order_each_with_its_length() {
    let w = world();
    let ran = spec("cargo", "v");
    for given in [Some(&ran), None] {
        let run = w.record(Ran {
            spec: given,
            ..PASSED
        });
        let declared = w.declare_in(&run, "p", given).unwrap();
        let record = w.rig.at("data/certificates").join(&declared.digest);
        let mut bytes = b"explosive-sandbox record 1\n".to_vec();
        for part in [
            "declaration.json",
            "run.json",
            "verification.json",
            "spec.json",
            "random",
        ] {
            match std::fs::read(record.join(part)) {
                Ok(content) => {
                    bytes.push(1);
                    bytes.extend((content.len() as u64).to_be_bytes());
                    bytes.extend(content);
                }
                Err(_) => bytes.push(0),
            }
        }
        assert_eq!(record.join("spec.json").exists(), given.is_some());
        assert_eq!(std::fs::read(record.join("random")).unwrap().len(), 16);
        assert_eq!(hex(&Sha256::digest(&bytes)), declared.digest);
        // The next run is of the commit again.
        std::fs::remove_dir_all(w.rig.at("p").join(FOLDER)).unwrap();
    }
}

#[test]
fn a_page_that_cannot_be_written_leaves_the_declaration_and_is_said() {
    let w = world();
    let run = w.record(PASSED);
    let first = w.declare(&run).unwrap();
    let root = w.rig.at("p").join(FOLDER);
    std::fs::remove_file(root.join(PAGE)).unwrap();
    std::fs::set_permissions(&root, PermissionsExt::from_mode(0o555)).unwrap();
    let second = w.declare(&run);
    std::fs::set_permissions(&root, PermissionsExt::from_mode(0o755)).unwrap();
    let second = second.unwrap();
    let why = second.page_not_written.expect("said");
    assert!(why.contains(PAGE), "{why}");
    assert!(root.join(PAGE).symlink_metadata().is_err());
    assert_eq!(w.check(&second.path).exit_code(), 0);
    let mut records = vec![first.digest, second.digest];
    records.sort();
    assert_eq!(w.records(), records);
}

/// An answer kept by a version that counted no packages says nothing of them: it is asked again.
#[test]
fn a_kept_answer_without_the_counts_is_asked_again() {
    let w = world();
    let run = w.record(PASSED);
    let mut counted = w.ask(&run, "p").unwrap();
    let journal = w.rig.at("data/journal/runs.jsonl");
    let mut line: Value = serde_json::from_slice(&std::fs::read(&journal).unwrap()).unwrap();
    line["data"]["packages"] = json!({"npm": {"intact": 1, "altered": 0, "unconfirmed": 0,
        "doubted": 0, "loose": 0, "linked": 0, "settings": []}});
    std::fs::write(&journal, format!("{line}\n")).unwrap();
    counted.vouched = serde_json::from_value(json!({"npm": {"signed": 1}})).unwrap();
    let declared = declare(
        &w.data(),
        &run,
        &w.rig.at("p"),
        &request(),
        None,
        &w.policy,
        None,
        Consent::Own,
        &|| Ok(counted.clone()),
        &|| false,
    )
    .unwrap();
    assert_eq!(read(&declared.path)["packages"]["npm"]["signed"], 1);
}

/// The page beside a declaration that is not in the repository of what was tested says nothing of the one it is in.
#[test]
fn the_page_of_another_folder_speaks_of_no_repository_of_its_own() {
    for (here, elsewhere) in super::ELSEWHERE {
        assert_eq!(PAGE_TEXT.matches(here).count(), 1, "{here}");
        assert!(super::page(false).contains(elsewhere));
    }
    let page = super::page(false);
    for of_its_own in ["This project", "this repository", "--repo ."] {
        assert!(!page.contains(of_its_own), "{of_its_own}");
    }
    assert!(super::page(true).contains("This project is tested in"));
}

/// Class: what a declaration says of the project's place is read before a comparison that can take long.
#[test]
fn a_project_that_is_in_another_repository_after_the_comparison_gets_no_declaration() {
    let w = world();
    let outer = w.rig.at("");
    let run = w.record(PASSED);
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(&outer)
            .args(args)
            .output();
        assert!(done.unwrap().status.success(), "{args:?}");
    };
    git(&["init", "-q"]);
    std::fs::rename(w.rig.at("p/.git"), w.rig.at("away")).unwrap();
    let refused = declare(
        &w.data(),
        &run,
        &w.rig.at("p"),
        &request(),
        None,
        &w.policy,
        None,
        Consent::Own,
        &|| {
            std::fs::rename(w.rig.at("away"), w.rig.at("p/.git")).unwrap();
            w.ask(&run, "p")
        },
        &|| false,
    );
    let why = refused.unwrap_err().reason;
    assert!(why.contains("elsewhere in its repository"), "{why}");
    w.wrote_nothing();
    assert!(w.rig.at(".explosive-sandbox").symlink_metadata().is_err());
}

/// Class: the file goes to a folder that was opened before the comparison, and the run's commit is looked for by a path after it.
#[test]
fn a_repository_without_the_runs_commit_gets_no_declaration_whatever_the_path_leads_to_later() {
    let w = world();
    let run = w.record(PASSED);
    let other = Rig::new(&[("another", "1")]);
    let (own, aside) = (w.rig.at("p"), w.rig.at("aside"));
    std::fs::rename(&own, &aside).unwrap();
    std::fs::rename(other.at("p"), &own).unwrap();
    let refused = declare(
        &w.data(),
        &run,
        &own,
        &request(),
        None,
        &w.policy,
        None,
        Consent::Own,
        &|| {
            std::fs::rename(&own, w.rig.at("other")).unwrap();
            std::fs::rename(&aside, &own).unwrap();
            w.ask(&run, "p")
        },
        &|| false,
    );
    assert!(refused.is_err());
    w.wrote_nothing();
    assert!(!w.rig.at("other/.explosive-sandbox").exists());
}
