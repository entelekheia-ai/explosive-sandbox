// SPDX-License-Identifier: Apache-2.0
//! The files of a declaration: the full record in the data directory, the declaration and the page in the tested
//! repository, and the check of the one against the other. What a declaration is and which run gets one is
//! `explosive_sandbox_core::certificate`.
//!
//! The repository is hostile. It is written through descriptors, from its root, one step at a time: no link is
//! followed, no pipe is waited for, and nothing that is there is replaced.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::data;
use crate::dirs::{list_names, open_dir, own};
use crate::journal;
use crate::policy::{Policy, Refusal};
use crate::project_name::checkout;
use crate::queue::{self, QueueError};
use crate::repo::{self, Repo};
use crate::spec::RunSpec;
use crate::state::{StoredEntry, Verification, VerifyResult};
use crate::verify;
use explosive_sandbox_core::certificate::{
    Declaration, FOLDER, JOURNAL, MAX_BYTES, PAGE, Request, is_plain, passed,
};

/// The page of [`FOLDER`], with `{version}` where the program's version goes.
const PAGE_TEXT: &str = include_str!("certificate/page.md");
/// What the page says of the repository it is in, and what it says in a folder that is not the root of the one that was tested.
const ELSEWHERE: [(&str, &str); 4] = [
    (
        "This project is tested in",
        "The declarations in this folder come from a project tested in",
    ),
    (
        "the lockfile in this repository",
        "the lockfile in the repository of the project that was tested",
    ),
    (
        "in this repository's history",
        "in the history of the repository of the project that was tested",
    ),
    (
        "--repo .`",
        "--repo <a checkout of the project that was tested>`",
    ),
];
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The first line of what the digest of a record is of.
const RECORD_HEADER: &[u8] = b"explosive-sandbox record 1\n";
/// The files of a record, in the order the digest takes them, and the most bytes each has. One that is written is
/// within its bound, so one over it is not ours.
const PARTS: [(&str, u64); 5] = [
    ("declaration.json", MAX_BYTES),
    ("run.json", 256 << 20),
    ("verification.json", 16 << 20),
    (SPEC_PART, 64 << 20),
    ("random", RANDOM as u64),
];
/// The most bytes all records have together before a new one: past it there is none until the user deletes some.
const MAX_RECORDS: u64 = 1 << 30;
/// The one part that a record can be without.
const SPEC_PART: &str = "spec.json";
/// The random bytes of a record, so that its digest cannot be guessed from what is public of the run.
const RANDOM: usize = 16;

/// The bytes of `spec` that its hash and the record's `spec.json` are of: with the value of each environment variable
/// empty, so a secret is in neither.
pub(crate) fn spec_bytes(spec: &RunSpec) -> Vec<u8> {
    let bare = RunSpec {
        env: spec
            .env
            .keys()
            .map(|name| (name.clone(), String::new()))
            .collect::<BTreeMap<_, _>>(),
        // The same test in other words is the same test.
        description: None,
        ..spec.clone()
    };
    serde_json::to_vec(&bare).expect("a spec that was read from JSON is always JSON")
}

/// `sha256:` and the 64 hexadecimal digits of [`spec_bytes`]: the journal's `specHash`.
pub(crate) fn spec_hash(spec: &RunSpec) -> String {
    format!("sha256:{}", hex(&Sha256::digest(spec_bytes(spec))))
}

/// On whose word a declaration is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent<'a> {
    /// A person asks for it by a command of their own.
    Own,
    /// A model asks, and a person was shown the texts and this folder, a canonical path, and said yes. It is written there or nowhere.
    Shown(&'a Path),
    /// A model asks, and nobody said yes: none is written.
    Nobody,
}

impl<'a> Consent<'a> {
    /// That of a model's call, by the folder that a person said yes to, if one did.
    pub fn of_model(shown: Option<&'a Path>) -> Consent<'a> {
        shown.map_or(Consent::Nobody, Consent::Shown)
    }
}

/// Another folder than the repository's root for the declaration and its page. Whoever names it chose it for that.
#[derive(Debug, Clone, Copy)]
pub struct Destination<'a> {
    pub folder: &'a Path,
    /// Whether the policy has to admit it, and it must be in no other repository, as for one that a model names.
    pub by_policy: bool,
}

/// What [`declare`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    /// The declaration's file.
    pub path: PathBuf,
    /// The 64 digits of its record, the name of the record's folder in the data directory.
    pub digest: String,
    /// Why the page was not written; `None` when it was, and when a `README.md` was there already.
    pub page_not_written: Option<String>,
}

/// The member `certificate` of an answer: `{"file": path}`, with `page` when the page could not be written, or
/// `{"none": why}` when there is no declaration.
pub fn answer_of(declared: &Result<Declared, Refusal>) -> Value {
    match declared {
        Ok(one) => {
            let mut said = json!({"file": one.path.to_string_lossy()});
            if let Some(why) = &one.page_not_written {
                said["page"] = json!(why);
            }
            said
        }
        Err(refusal) => json!({"none": refusal.reason}),
    }
}

/// Refuses a run of `spec`, whose text is `text`, that is asked with the certificate `request`, before it starts: what
/// the run itself would refuse under the policy at `policy`, and what [`before`] does. `secure` is whether no text of
/// the run is to be kept.
pub fn before_run(
    text: &str,
    spec: &RunSpec,
    request: &Request,
    secure: bool,
    policy: Result<PathBuf, Refusal>,
    once: &[PathBuf],
) -> Result<(), Refusal> {
    let data = data::canonical(&data::data_dir()?);
    // Before the policy is parsed: a file another user can write is not read at all.
    data::check_private(&data)?;
    let project = spec.project.as_deref().and_then(|p| p.canonicalize().ok());
    let own = once.iter().find(|folder| Some(*folder) == project.as_ref());
    let (mut policy, _) =
        crate::document::validate_with(text, &policy?, own.map(PathBuf::as_path))?;
    policy.once.extend(once.iter().cloned());
    before(spec, request, secure, &policy)
}

/// Whether the run `run` of this process's journal can have a declaration, whatever its files are: it was recorded,
/// with its texts, and its command ended with 0.
pub fn may_have(run: &str) -> bool {
    let Ok(data) = data::data_dir() else {
        return false;
    };
    let entry = journal::find(&data::canonical(&data), run);
    entry.is_ok_and(|entry| entry.is_some_and(|entry| passed(&entry).is_ok()))
}

/// Refuses what a client asks about the run `run` of this process's journal by the repository of `repo`, a canonical folder. `policy` has to admit the
/// project that ran, by its path when it is gone. And `repo` has to be that project, or its repository to have the commit the run started from
/// at that folder. Else who may name one repository would learn, by a clone and commits of its own making, what files a run of
/// another project had, those that were never committed too.
pub fn is_of(run: &str, repo: &Path, policy: &Policy) -> Result<(), Refusal> {
    let data = data::canonical(&data::data_dir()?);
    let entry = journal::find(&data, run)
        .map_err(|e| Refusal::unkeyed(format!("cannot read the journal: {e}")))?;
    let Some(entry) = entry else {
        return Ok(());
    };
    if has_project(&entry) {
        let ran = folder_of(&entry).ok_or_else(|| {
            Refusal::unkeyed(
                "the journal does not say which folder this run had, as for a run of an earlier version: ask about it in the app or in a terminal",
            )
        })?;
        let Some(ran) = Some(ran).filter(|ran| policy.admits_project(ran)) else {
            return Err(Refusal::keyed(
                "projectPaths",
                "the run was of a project that is not under `projectPaths`",
            ));
        };
        // A path that is a link by now can lead to another folder than it did.
        if ran == repo && std::fs::canonicalize(&ran).is_ok_and(|now| now == ran) {
            return Ok(());
        }
    }
    verify::has_run_commit(&entry, repo).map(|_| ())
}

/// The folder that a person let the run `run` of the journal under `data` use, though the policy did not admit it.
pub fn allowed_once(data: &Path, run: &str) -> Option<PathBuf> {
    let entry = journal::find(data, run).ok()??;
    entry.data.get("allowedOnce")?.as_str().map(PathBuf::from)
}

/// The root of the repository that holds `project`: where a declaration goes that is sent nowhere else.
pub fn root(project: &Path) -> Option<PathBuf> {
    root_of(project).ok().map(|(root, _)| root)
}

/// Why the run `run` gets no certificate with the texts of `request` whatever a person says, when that is known before they are asked.
pub fn cannot(run: Option<&str>, project: &Path, request: &Request) -> Option<Refusal> {
    let passed = |run: &str| {
        let data = data::canonical(&data::data_dir()?);
        let entry = journal::find(&data, run).ok().flatten();
        passed(&entry.ok_or_else(|| no("the journal has no such run; it keeps the latest ones"))?)
    };
    let checked = { request.check() }
        .and_then(|()| run.map_or(Ok(()), passed))
        .and_then(|()| root_of(project).map(|_| ()));
    checked.err()
}

/// The refusal of a certificate that a model asked for and no person said yes to.
pub fn unasked() -> Refusal {
    no(
        "a person has to say yes to its texts and its folder, and none did. They can save it in the app, in the run's details",
    )
}

/// Whether the run `entry` was asked for with a project.
pub fn has_project(entry: &StoredEntry) -> bool {
    entry
        .data
        .get("project")
        .is_some_and(|project| !project.is_null())
}

/// The folder that the run `entry` had a copy of. An entry of an older version does not say it, nor does one of a run with no copy, and what its project's path led to then is
/// not known.
pub fn folder_of(entry: &StoredEntry) -> Option<PathBuf> {
    entry.data.get("folder")?.as_str().map(PathBuf::from)
}

/// Whether the run `run` of the journal under `data` was of the project at `dir`, a canonical folder, and that folder is still there.
pub fn ran_in(data: &Path, run: &str, dir: &Path) -> bool {
    let entry = journal::find(data, run).ok().flatten();
    let ran = entry.as_ref().and_then(folder_of);
    ran.is_some_and(|ran| ran == dir && std::fs::canonicalize(&ran).is_ok_and(|now| now == ran))
}

/// [`declare`] in the data directory of this process, under the user's policy at `policy`. Refuses also when the data
/// directory is not the user's alone or the policy cannot be read, and when `secure`, by which the user asked that no text of a run
/// be kept: a record is one more copy of it. The declaration can go to a folder of `once` too. It goes
/// only where `consent` lets it.
#[allow(clippy::too_many_arguments)]
pub fn save(
    run: &str,
    project: &Path,
    request: &Request,
    spec: Option<&RunSpec>,
    secure: bool,
    policy: Result<PathBuf, Refusal>,
    to: Option<Destination>,
    once: &[PathBuf],
    consent: Consent,
    ask: &dyn Fn() -> Result<Verification, Refusal>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Declared, Refusal> {
    if secure {
        return Err(no("`secure` is on, and a record keeps the text of the run"));
    }
    let data = data::canonical(&data::data_dir()?);
    data::check_private(&data)?;
    let mut policy = Policy::load(&policy?)?;
    policy.once.extend(once.iter().cloned());
    declare(
        &data, run, project, request, spec, &policy, to, consent, ask, cancelled,
    )
}

/// What `verify::of_user` gives: what a comparison answered, and what of it was kept.
pub type Compared = (Result<verify::Report, Refusal>, Option<Verification>);

/// The kept answer a declaration rests on, of the comparison `compared`. Refuses when there was none, or nothing of it
/// was kept, with the comparison's own refusal when it had one.
pub fn kept_of(compared: Option<&Compared>) -> Result<Verification, Refusal> {
    let not = || no("the files were not compared");
    let (answer, kept) = compared.ok_or_else(not)?;
    kept.clone()
        .ok_or_else(|| answer.as_ref().err().cloned().unwrap_or_else(not))
}

/// Writes the declaration of the run `run` of the journal under `data`, by its local name or its identifier: the full
/// record in `data`, then one new file in the repository that holds `project`, at its root, or in the folder `to`, and the page about them
/// when there is none. `spec`, when given, must be the one the run had, but for the values of the environment. The
/// kept answer of `verify` that stands is used when it is `verified` about the run's own commit and counts the packages
/// the run had, and else `ask` makes one and keeps it.
///
/// Refuses, leaving no file in the repository and no record, though a folder of ours it had to make stays: what `request` has that is not seen as it is, a run that
/// gets no declaration, another spec, a repository whose root `policy` does not admit or that lacks the run's commit at
/// the run's folder, a cancelled call, and a file or folder that cannot be written.
#[allow(clippy::too_many_arguments)]
pub fn declare(
    data: &Path,
    run: &str,
    project: &Path,
    request: &Request,
    spec: Option<&RunSpec>,
    policy: &Policy,
    to: Option<Destination>,
    consent: Consent,
    ask: &dyn Fn() -> Result<Verification, Refusal>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Declared, Refusal> {
    // Here, where the file is written, and not only where it was asked: nothing that is resolved before can then stand for a yes.
    if matches!(consent, Consent::Nobody) {
        return Err(unasked());
    }
    request.check()?;
    let data = data::canonical(data);
    data::check_private(&data)?;
    let entry = journal::find(&data, run)
        .map_err(|e| Refusal::unkeyed(format!("cannot read the journal: {e}")))?
        .ok_or_else(|| no("the journal has no such run; it keeps the latest ones"))?;
    passed(&entry)?;
    if let Some(spec) = spec {
        let ran = entry.data.get("specHash").and_then(|hash| hash.as_str());
        let ran = ran.ok_or_else(|| no("the journal has no hash of the run's spec"))?;
        if ran != spec_hash(spec) {
            return Err(no("the spec is not the one the run had"));
        }
    }
    let (root, inside) = root_of(project)?;
    let root_fd = open_dir(&root)
        .map_err(|e| no(&format!("the project's repository cannot be opened: {e}")))?;
    // Held from here on, and admitted by where it is once it is open: what is written goes to that folder, whatever its path led to before or
    // leads to later.
    let place_fd = match to {
        Some(to) => std::fs::canonicalize(to.folder).and_then(|place| open_dir(&place)),
        None => root_fd.try_clone(),
    };
    let place = place_fd.and_then(|fd| Ok((path_of(&fd)?, fd)));
    let (place, place_fd) =
        place.map_err(|e| no(&format!("the folder for it cannot be opened: {e}")))?;
    if matches!(consent, Consent::Shown(shown) if shown != place) {
        return Err(no(
            "its folder is another one by now than the one that was shown",
        ));
    }
    if to.is_none_or(|to| to.by_policy) {
        admitted(&place, policy)?;
        // The page speaks of the project it stands in, and a declaration names no other.
        let mut above = place.ancestors();
        let is_repository = |dir: &&Path| dir.join(".git").symlink_metadata().is_ok();
        if above.find(is_repository).is_some_and(|other| other != root) {
            return Err(no("its folder is in another repository than the run's"));
        }
        // Nor in git's own folder, nor where ours is a repository of itself.
        let is_git = |step: &std::ffi::OsStr| step.eq_ignore_ascii_case(".git");
        let own = place.join(FOLDER);
        if place.iter().any(is_git)
            || [own.join(JOURNAL), own]
                .iter()
                .any(|dir| is_repository(&dir.as_path()))
        {
            return Err(no(
                "its folder is a repository of its own, or in one's `.git`",
            ));
        }
    }
    let answer = answer(&data, &entry, ask)?;
    let commit = verify::has_run_commit(&entry, project)?;
    // The comparison can take long. What is written says where the project is in its repository, so that has to be as it was; and the repository that
    // was opened, wherever it is by now, has to have the run's commit too.
    if root_of(project)?.1 != inside {
        return Err(no(
            "the project is elsewhere in its repository, or in another one, than when it was asked for",
        ));
    }
    let opened = path_of(&root_fd)
        .map_err(|e| no(&format!("the project's repository cannot be found: {e}")))?;
    if verify::has_run_commit(&entry, &opened.join(&inside))? != commit {
        return Err(no(
            "the project is in another repository than when it was asked for",
        ));
    }
    let folder = (!inside.is_empty()).then_some(inside.as_str());
    let declaration = Declaration::of(&entry, &answer, request, folder, VERSION)?;
    if declaration.commit != commit {
        return Err(no(
            "the answer of `verify` is of another commit than the run",
        ));
    }
    readable(&declaration)?;
    if cancelled() {
        return Err(Refusal::unkeyed("cancelled before the declaration"));
    }

    let digest = keep_record(&data, &declaration, &entry, &answer, spec)?;
    let declaration = declaration.with_record(&digest);
    let written = declaration
        .file_name()
        .ok_or_else(|| io::Error::other("the declaration has no name"))
        .and_then(|name| {
            // The record can take long to write.
            if cancelled() {
                return Err(io::Error::other("the call was cancelled"));
            }
            let folder = write_declaration(&place_fd, &name, &in_file(&declaration))?;
            Ok((name, folder))
        });
    let (name, folder) = match written {
        Ok(written) => written,
        Err(e) => {
            let _ = crate::stage::remove_in(&data::certificates_dir(&data), &digest);
            return Err(no(&format!(
                "it cannot be written in {}: {e}",
                place.join(FOLDER).join(JOURNAL).display()
            )));
        }
    };
    Ok(Declared {
        path: place.join(FOLDER).join(JOURNAL).join(name),
        page_not_written: write_page(&folder, place == root),
        digest,
    })
}

/// Refuses, before a run of `spec`, what would leave it without the declaration `request` asks for whatever it did: a
/// secure run, asked by `secure` or by the spec; no project; a repository whose root `policy` does not admit; no commit
/// at `HEAD`, or none that has the project's folder; and something else than a folder where the declarations go. Writes
/// nothing.
pub fn before(
    spec: &RunSpec,
    request: &Request,
    secure: bool,
    policy: &Policy,
) -> Result<(), Refusal> {
    request.check()?;
    if secure || spec.secure {
        return Err(no("a secure run keeps no record of its files"));
    }
    let project = spec.project.as_deref();
    let project = project.ok_or_else(|| no("the run has no project, so it has no commit"))?;
    let (root, _) = root_of(project)?;
    admitted(&root, policy)?;
    Repo::of(project, repo::BUDGET)
        .and_then(|repo| repo.tree_of(repo.head()?))
        .map_err(|_| no("no commit at `HEAD` has the project's folder"))?;
    for place in [root.join(FOLDER), root.join(FOLDER).join(JOURNAL)] {
        match place.symlink_metadata() {
            Ok(there) if there.is_dir() => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            _ => {
                return Err(no(&format!("{} is not a folder", place.display())));
            }
        }
    }
    Ok(())
}

/// What a check of a declaration came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The file is as it was written, the record is here and is the one it names, unchanged, and the repository has the commit.
    Agrees,
    /// The record here is not the one the declaration names, or is not whole.
    Contradicted,
    /// The file is no declaration, or one of a later version.
    NoDeclaration,
    /// Nothing contradicts, and the record is not here or the commit is not in the repository.
    Unchecked,
}

/// Whether the repository has the declaration's commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitFound {
    There,
    /// It is not, or the repository cannot be read.
    Absent,
    /// The file was no declaration.
    NotLooked,
}

/// What the record of this machine says of the declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordFound {
    Agrees,
    Differs,
    /// There is none with its digest here.
    Absent,
    /// The file was no declaration, or the data directory is not the user's alone and nothing in it is believed.
    NotLooked,
}

/// What [`check`] answers: the form, the commit and the record apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// [`Outcome::NoDeclaration`] is what is said of the form; the two other fields are then `NotLooked`.
    pub outcome: Outcome,
    pub commit: CommitFound,
    pub record: RecordFound,
    /// The answer in a sentence of ours: no text of the file is in it.
    pub summary: String,
}

impl Checked {
    /// The answer as a document: `result`, `commit`, `record` and `summary`.
    pub fn to_json(&self) -> Value {
        let result = match self.outcome {
            Outcome::Agrees => "agrees",
            Outcome::Contradicted => "contradicted",
            Outcome::NoDeclaration => "noDeclaration",
            Outcome::Unchecked => "unchecked",
        };
        let commit = match self.commit {
            CommitFound::There => "there",
            CommitFound::Absent => "absent",
            CommitFound::NotLooked => "notLooked",
        };
        let record = match self.record {
            RecordFound::Agrees => "agrees",
            RecordFound::Differs => "differs",
            RecordFound::Absent => "absent",
            RecordFound::NotLooked => "notLooked",
        };
        json!({"result": result, "commit": commit, "record": record, "summary": self.summary})
    }

    /// 0 when it agrees, 1 when something contradicts, 2 when the file is no declaration, and 3 when a part could not
    /// be checked.
    pub fn exit_code(&self) -> u8 {
        match self.outcome {
            Outcome::Agrees => 0,
            Outcome::Contradicted => 1,
            Outcome::NoDeclaration => 2,
            Outcome::Unchecked => 3,
        }
    }
}

/// Checks the declaration in `file` against the repository that holds `repo` and against the record in the data
/// directory `data`. The file is not followed when it is a link. Writes nothing.
pub fn check(data: &Path, file: &Path, repo: &Path) -> Checked {
    let name = file.file_name().and_then(|name| name.to_str());
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file);
    checked(data, file, name, repo)
}

/// [`check`] of the file `name` of the [`JOURNAL`] at the root of the repository that holds `repo`, a canonical folder.
/// No link is followed at either folder or at the file. Refuses a `name` that is a path or has what is not seen as it
/// is, a `repo` in no repository, and a root `policy` does not admit.
pub fn check_named(
    data: &Path,
    repo: &Path,
    name: &str,
    policy: &Policy,
) -> Result<Checked, Refusal> {
    let is_name = !name.is_empty()
        && name != "."
        && !name.contains('/')
        && !name.contains("..")
        && name.chars().all(is_plain);
    if !is_name {
        return Err(Refusal::unkeyed(format!(
            "`file` is the name of a file in the repository's {FOLDER}/{JOURNAL}/, not a path"
        )));
    }
    let (root, _) = root_of(repo).map_err(|_| Refusal::unkeyed("`repo` is in no repository"))?;
    if !policy.admits_project(&root) {
        return Err(Refusal::keyed(
            "projectPaths",
            "the root of `repo`'s repository, which holds the declarations, is not under `projectPaths`",
        ));
    }
    let file = || -> io::Result<File> {
        let folder = open_at(&open_dir(&root)?, FOLDER, libc::O_DIRECTORY)?;
        let journal = open_at(&folder, JOURNAL, libc::O_DIRECTORY)?;
        open_at(&journal, name, libc::O_NONBLOCK).map(File::from)
    };
    Ok(checked(data, file(), Some(name), repo))
}

/// The answer about the declaration in `file`, which the caller opened by the name `name`.
fn checked(data: &Path, file: io::Result<File>, name: Option<&str>, repo: &Path) -> Checked {
    let (declaration, as_written) = match read_declaration(file) {
        Ok(declaration) => declaration,
        Err(why) => {
            return Checked {
                outcome: Outcome::NoDeclaration,
                commit: CommitFound::NotLooked,
                record: RecordFound::NotLooked,
                summary: why,
            };
        }
    };
    let found = Repo::of(repo, repo::BUDGET).and_then(|repo| repo.resolve(&declaration.commit));
    // A tag's name resolves to another object than itself: only the commit itself counts.
    let commit = match found {
        Ok(id) if repo::hex(&id) == declaration.commit => CommitFound::There,
        _ => CommitFound::Absent,
    };
    // The same content in another layout can hide a field from a person: far to the right, or under another spelling.
    let record = match record_of(&data::canonical(data), &declaration) {
        RecordFound::Agrees if !as_written => RecordFound::Differs,
        record => record,
    };
    let outcome = match (record, commit) {
        (RecordFound::Differs, _) => Outcome::Contradicted,
        (RecordFound::Agrees, CommitFound::There) => Outcome::Agrees,
        _ => Outcome::Unchecked,
    };
    let of_record = match record {
        RecordFound::Agrees => {
            "the record on this machine is the one the declaration names, unchanged"
        }
        RecordFound::Differs => {
            "the record on this machine is of another declaration, or the file or the record was changed since it was written"
        }
        RecordFound::Absent => {
            "the record is not on this machine, so what the declaration says could not be checked"
        }
        RecordFound::NotLooked => {
            "the data directory is not yours alone, so no record in it was checked"
        }
    };
    let of_commit = match commit {
        CommitFound::There => "the repository has the commit",
        _ => "the commit was not found in the repository, so it could not be checked",
    };
    let of_layout = match as_written {
        true => "",
        false => "; the file is not laid out as the program writes it, so read all of it with care",
    };
    // The name has a day and a commit too, and who lists the folder reads only that.
    let of_name = match declaration.file_name().as_deref() == name {
        true => "",
        false => "; the file does not have the name it was written with",
    };
    Checked {
        outcome,
        commit,
        record,
        summary: format!("{of_record}; {of_commit}{of_name}{of_layout}"),
    }
}

fn no(why: &str) -> Refusal {
    Refusal::unkeyed(format!("there is no declaration: {why}"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The root of the checkout that holds `project`, and the project's folder in it.
fn root_of(project: &Path) -> Result<(PathBuf, String), Refusal> {
    let none = || no("the project is in no repository");
    let project = std::fs::canonicalize(project).map_err(|_| none())?;
    let inside = checkout(&project).ok_or_else(none)?.inside;
    let up = Path::new(&inside).components().count();
    let root = project.ancestors().nth(up).ok_or_else(none)?;
    Ok((root.to_owned(), inside))
}

/// The path of the open folder `dir`, as the kernel has it now.
fn path_of(dir: &OwnedFd) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut path = [0u8; libc::PATH_MAX as usize];
    // SAFETY: a valid descriptor; F_GETPATH writes at most PATH_MAX bytes, NUL-terminated, into `path`.
    if unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let path = std::ffi::CStr::from_bytes_until_nul(&path).map_err(io::Error::other)?;
    Ok(std::ffi::OsStr::from_bytes(path.to_bytes()).into())
}

fn admitted(root: &Path, policy: &Policy) -> Result<(), Refusal> {
    if policy.admits_project(root) {
        return Ok(());
    }
    Err(Refusal::keyed(
        "projectPaths",
        format!(
            "there is no declaration: its file goes to {}, which is not under `projectPaths`",
            root.display()
        ),
    ))
}

/// The answer of `verify` a declaration of `entry` rests on: the kept one that stands, or what `ask` makes.
fn answer(
    data: &Path,
    entry: &StoredEntry,
    ask: &dyn Fn() -> Result<Verification, Refusal>,
) -> Result<Verification, Refusal> {
    let mut all = journal::verifications(data, &[&entry.id])
        .map_err(|e| Refusal::unkeyed(format!("cannot read the journal: {e}")))?;
    let all = all.remove(&entry.id).unwrap_or_default();
    let had_packages = entry.data.get("packages").and_then(|p| p.as_object());
    let had_packages = had_packages.is_some_and(|p| !p.is_empty());
    match Verification::standing(&all) {
        Some(one) if one.result == VerifyResult::Differs => Err(no(
            "`verify` found that the run's files differ from its commit",
        )),
        Some(one)
            if one.result == VerifyResult::Verified
                && one.own_commit
                && !(had_packages && one.vouched.is_empty()) =>
        {
            Ok(one.clone())
        }
        _ => ask(),
    }
}

/// The bytes of the declaration's file.
fn in_file(declaration: &Declaration) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(declaration).expect("a declaration is always JSON");
    bytes.push(b'\n');
    bytes
}

/// Refuses a declaration that [`check`] would not read back, before anything is written.
fn readable(declaration: &Declaration) -> Result<(), Refusal> {
    let text = in_file(&declaration.clone().with_record(&"0".repeat(64)));
    let fits = text.len() as u64 <= MAX_BYTES
        && std::str::from_utf8(&text).is_ok_and(|text| Declaration::parse(text, VERSION).is_ok());
    fits.then_some(())
        .ok_or_else(|| no("what is known of the run does not fit the form"))
}

/// The digest of a record with these `parts`, in the order of [`PARTS`].
fn digest_of(parts: &[Option<Vec<u8>>; PARTS.len()]) -> String {
    let mut hash = Sha256::new();
    hash.update(RECORD_HEADER);
    for part in parts {
        hash.update([u8::from(part.is_some())]);
        if let Some(bytes) = part {
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        }
    }
    hex(&hash.finalize())
}

fn random() -> io::Result<[u8; RANDOM]> {
    let mut bytes = [0; RANDOM];
    // SAFETY: the buffer is as long as is said, and within the 256 bytes the call gives at once.
    if unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(bytes)
}

/// The folder of the records under `data`, which has to be the user's alone; `None` when there is none.
fn records(data: &Path) -> io::Result<Option<OwnedFd>> {
    match queue::open_queue_dir(&data::certificates_dir(data)) {
        Ok(dir) => Ok(Some(dir)),
        Err(QueueError::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        // The shared check names the folder a queue's.
        Err(_) => Err(io::Error::other(format!(
            "{} has to be a folder of yours with mode 0700",
            data::certificates_dir(data).display()
        ))),
    }
}

/// Whether the files of the records in `records` have less than `most` bytes together. Nothing removes a record, and one can have
/// as much as a line of the journal, so who asks again and again would fill the disk.
fn has_room(records: &OwnedFd, most: u64) -> io::Result<bool> {
    let mut left = most;
    for name in list_names(records)? {
        // What is no folder of ours is not counted.
        let Ok(record) = open_at(records, &name.to_string_lossy(), libc::O_DIRECTORY) else {
            continue;
        };
        for (part, _) in PARTS {
            let size = open_at(&record, part, libc::O_NONBLOCK)
                .and_then(|file| File::from(file).metadata())
                .map_or(0, |file| file.len());
            match left.checked_sub(size).filter(|left| *left > 0) {
                Some(rest) => left = rest,
                None => return Ok(false),
            }
        }
    }
    Ok(true)
}

/// Makes the record, whole under another name and then renamed, and gives its digest.
fn keep_record(
    data: &Path,
    declaration: &Declaration,
    entry: &StoredEntry,
    answer: &Verification,
    spec: Option<&RunSpec>,
) -> Result<String, Refusal> {
    let failed = |e: io::Error| no(&format!("its record cannot be kept: {e}"));
    let json = |e: serde_json::Error| failed(io::Error::other(e));
    let parts = [
        Some(declaration.covered()),
        Some(serde_json::to_vec(entry).map_err(json)?),
        Some(serde_json::to_vec(answer).map_err(json)?),
        spec.map(spec_bytes),
        Some(random().map_err(failed)?.to_vec()),
    ];
    for ((name, most), part) in PARTS.iter().zip(&parts) {
        if part.as_ref().is_some_and(|part| part.len() as u64 > *most) {
            return Err(no(&format!(
                "`{name}` of its record would be over {most} bytes"
            )));
        }
    }
    let digest = digest_of(&parts);
    let folder = data::certificates_dir(data);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .map_err(failed)?;
    let records = records(data)
        .and_then(|dir| dir.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound)))
        .map_err(failed)?;
    if !has_room(&records, MAX_RECORDS).map_err(failed)? {
        return Err(no(&format!(
            "the records take {} MiB or more; delete those you do not need in {}",
            MAX_RECORDS >> 20,
            folder.display()
        )));
    }
    let temporary = format!(
        ".new-{}-{}",
        std::process::id(),
        hex(&random().map_err(failed)?)
    );
    let made = || -> io::Result<()> {
        let dir = make_folder(&records, &temporary, 0o700)?;
        for ((name, _), part) in PARTS.iter().zip(&parts) {
            if let Some(bytes) = part {
                new_file(&dir, name, bytes, 0o600)?;
            }
        }
        let (from, to) = (CString::new(&temporary[..])?, CString::new(&digest[..])?);
        let at = records.as_raw_fd();
        // SAFETY: a valid descriptor and two C strings that outlive the call.
        match unsafe { libc::renameat(at, from.as_ptr(), at, to.as_ptr()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    };
    if let Err(e) = made() {
        let _ = crate::stage::remove_in(&folder, &temporary);
        return Err(failed(e));
    }
    Ok(digest)
}

/// Opens the folder `name` of `parent`, made with `mode` when there is nothing by the name. Fails for a link, a file
/// and a pipe, without waiting for one.
fn make_folder(parent: &OwnedFd, name: &str, mode: libc::mode_t) -> io::Result<OwnedFd> {
    let name = CString::new(name)?;
    // SAFETY: a valid descriptor and C string.
    let made = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), mode) } == 0;
    if !made {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: a valid descriptor and C string; the returned fd is owned by `own`.
    let folder = own(unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) })?;
    if made {
        // The mode asked for, whatever the user's umask took from it.
        // SAFETY: a valid descriptor.
        unsafe { libc::fchmod(folder.as_raw_fd(), mode) };
    }
    Ok(folder)
}

/// Makes the file `name` of `dir` with `mode` and `bytes`. Fails, touching nothing, when anything has the name; a file
/// that cannot be written whole is removed.
fn new_file(dir: &OwnedFd, name: &str, bytes: &[u8], mode: libc::mode_t) -> io::Result<()> {
    let c_name = CString::new(name)?;
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: a valid descriptor and C string; the returned fd is owned by `own`.
    let file = own(unsafe {
        libc::openat(
            dir.as_raw_fd(),
            c_name.as_ptr(),
            flags,
            libc::c_uint::from(mode),
        )
    })?;
    // SAFETY: a valid descriptor.
    unsafe { libc::fchmod(file.as_raw_fd(), mode) };
    let mut file = File::from(file);
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .inspect_err(|_| {
            // SAFETY: a valid descriptor and C string.
            unsafe { libc::unlinkat(dir.as_raw_fd(), c_name.as_ptr(), 0) };
        })
}

/// Makes the file of a declaration in the repository at `root`, and gives [`FOLDER`] there.
fn write_declaration(root: &OwnedFd, name: &str, bytes: &[u8]) -> io::Result<OwnedFd> {
    let folder = make_folder(root, FOLDER, 0o755)?;
    let journal = make_folder(&folder, JOURNAL, 0o755)?;
    new_file(&journal, name, bytes, 0o644)?;
    Ok(folder)
}

/// The page, for the root of the repository that was tested or for any other folder.
fn page(in_its_repository: bool) -> String {
    let mut text = PAGE_TEXT.replace("{version}", VERSION);
    for (here, elsewhere) in ELSEWHERE {
        if !in_its_repository {
            text = text.replace(here, elsewhere);
        }
    }
    text
}

/// Writes the page in `folder` when nothing there has its name, in any letter case; why it could not, when it could not.
fn write_page(folder: &OwnedFd, in_its_repository: bool) -> Option<String> {
    let write = || -> io::Result<()> {
        let is_page = |name: &CString| name.as_bytes().eq_ignore_ascii_case(PAGE.as_bytes());
        if list_names(folder)?.iter().any(is_page) {
            return Ok(());
        }
        let text = page(in_its_repository);
        match new_file(folder, PAGE, text.as_bytes(), 0o644) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            written => written,
        }
    };
    write()
        .err()
        .map(|e| format!("{PAGE} was not written: {e}"))
}

/// The content of `file` when it is a regular file of at most `most` bytes.
fn read_bounded(file: File, most: u64) -> io::Result<Vec<u8>> {
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(io::Error::other("over its bound"));
    }
    Ok(bytes)
}

/// Opens `name` of `dir` to read, with `flags` too, and follows no link.
fn open_at(dir: &OwnedFd, name: &str, flags: libc::c_int) -> io::Result<OwnedFd> {
    let name = CString::new(name)?;
    let flags = flags | libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: a valid descriptor and C string; the returned fd is owned by `own`.
    own(unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) })
}

/// The declaration in `file`, and whether the file is as [`in_file`] writes it, but for the ends of its lines, which git can change; else why
/// there is none to check.
fn read_declaration(file: io::Result<File>) -> Result<(Declaration, bool), String> {
    let bytes = file
        .and_then(|file| read_bounded(file, MAX_BYTES))
        .map_err(|_| {
            format!("the file cannot be read as a declaration: it has to be a regular file, not a link, of at most {MAX_BYTES} bytes")
        })?;
    let text = String::from_utf8(bytes).map_err(|_| "it is no declaration: it is no text")?;
    let declaration = Declaration::parse(&text, VERSION).map_err(|refusal| refusal.reason)?;
    let as_written = text.replace("\r\n", "\n").as_bytes() == in_file(&declaration);
    Ok((declaration, as_written))
}

/// Compares `declaration` with the record its digest names under `data`.
fn record_of(data: &Path, declaration: &Declaration) -> RecordFound {
    let Some(digest) = declaration.digest() else {
        return RecordFound::NotLooked;
    };
    if data::check_private(data).is_err() {
        return RecordFound::NotLooked;
    }
    let records = match records(data) {
        Ok(Some(records)) => records,
        Ok(None) => return RecordFound::Absent,
        Err(_) => return RecordFound::NotLooked,
    };
    let record = match open_at(&records, digest, libc::O_DIRECTORY) {
        Ok(record) => record,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return RecordFound::Absent,
        Err(_) => return RecordFound::Differs,
    };
    let mut parts: [Option<Vec<u8>>; PARTS.len()] = Default::default();
    for ((name, most), part) in PARTS.iter().zip(&mut parts) {
        let read = open_at(&record, name, libc::O_NONBLOCK)
            .and_then(|file| read_bounded(File::from(file), *most));
        match read {
            Ok(bytes) => *part = Some(bytes),
            Err(e) if *name == SPEC_PART && e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return RecordFound::Differs,
        }
    }
    let is_it = digest_of(&parts) == digest && parts[0] == Some(declaration.covered());
    if is_it {
        RecordFound::Agrees
    } else {
        RecordFound::Differs
    }
}

#[cfg(test)]
mod tests;
