// SPDX-License-Identifier: Apache-2.0
//! Compares what a recorded run started from with a commit. Nothing is checked out, no `git` runs and no filter is
//! applied: hashes are compared with hashes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::compose::{decode, near_tests};
use crate::context::Timestamp;
use crate::journal;
use crate::packages::compare::is_by_submodules;
use crate::packages::{Managers, Package, above, led_to, limits};
use crate::policy::Refusal;
use crate::repo::{Mode, NoCommit, Repo, TreeEntry, hex};
use crate::signed::{self, Asked, Proved, Unproven};
use crate::spec::is_test;
use crate::stage::tree::{Id, Kind, object, split};
use crate::state::{
    FORMAT_VERSION, MAX_MANAGERS, MAX_WORDS, PackageAltered, PackageDoubt, PackageDoubted,
    Packages, PackagesFound, StoredEntry, VERIFICATION_VERSION, Verification, VerifyPlace,
    VerifyReason, VerifyResult, Vouched, is_short_word,
};

/// How long the reading of the repository may take.
const BUDGET: Duration = Duration::from_secs(60);
/// The deepest folder of a commit that is read: a repository can nest them without end.
const MAX_DEPTH: usize = 256;
/// The longest path of a commit that is read, as the system's own bound is lower.
const MAX_PATH: usize = 4096;
/// The most entries of trees read in one comparison: the names of every folder on the way down are held in memory.
const MAX_ENTRIES: usize = 2_000_000;
/// The most paths one list has.
const MAX_LISTED: usize = 1000;

/// The steps of the scale, the highest first, by their words in [`Report::vouched`]. An altered package, and one its host signed or has another of, is
/// [`CONTRADICTED`] whatever else vouches for it, and one with no step is [`NONE`].
const STEPS: [&str; 4] = [SIGNED, PUBLISHED, GIT_COMMIT, LOCKED];
/// It is the archive its host signed for its name and version.
const SIGNED: &str = "signed";
/// It is the archive, or the folder of the commit, that its host, which signs nothing, says it has for its name and version, asked now.
const PUBLISHED: &str = "published";
/// It is the folder of the commit that the lockfile of the project's commit names: what `locked` is to an archive, by the same rules.
const GIT_COMMIT: &str = "git-commit";
/// It is the archive that the lockfile of the commit has the hash of.
const LOCKED: &str = "locked";
const CONTRADICTED: &str = "contradicted";
const NONE: &str = "none";

/// The answer in a word.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Outcome {
    /// Something is not as the commit or the published package has it.
    #[default]
    Differs,
    /// Nothing differs, and there was nothing to compare a part with: a file that is neither the commit's nor a
    /// package's, an installed package that nothing vouches for, or a submodule.
    Unconfirmed,
    /// Every file the run had is the commit's or of a package that has a step ([`STEPS`]), but for those in [`Report::excepted`] and
    /// the test files in [`Report::test_files`], and every one the commit tracks was there.
    Verified,
}

/// What a comparison found. The paths come from the project: show them as data.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    pub result: Outcome,
    /// The reasons of the result in a sentence, then what is only to be known.
    pub summary: String,
    /// Why the run is not verified, what differs first; empty when it is.
    pub reasons: Vec<Reason>,
    /// The run's identifier.
    pub run: String,
    /// How the run ended; after `interrupted` its command may not have started.
    pub verdict: String,
    pub commit: String,
    /// The commit the project was at when it ran; absent when it was at none that could be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_commit: Option<String>,
    /// The files the commit tracks that ran with its content.
    pub matched: u64,
    /// Tracked, and other content, kind or mode ran.
    pub differing: Paths,
    /// Tracked, and not there when it ran.
    pub missing: Paths,
    /// Folders recorded as one, which differ from the commit's: a file in them differs, is missing or is not
    /// tracked.
    pub folders: Paths,
    /// The commit's submodules: each names a commit of another repository, which is not read, so none is verified.
    pub submodules: Paths,
    /// How the installed packages of each manager compared with the published ones when it ran, with their names; absent when there
    /// was none. The names are what the packages declare.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packages: Option<serde_json::Value>,
    /// What vouches for the packages of each manager, and for how many.
    pub vouched: Vouched,
    /// How many packages of each manager have a step, and are not named by a lockfile that the run had as the commit has it. It changes no
    /// result.
    pub outside_lockfile: Counts,
    /// Why no host was asked about the packages; absent when one could be, and when there was none to ask about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offline_because: Option<&'static str>,
    /// What the host of each manager says, by its signatures or asked now, of the packages that were as an archive of this machine's caches, or that nothing was at hand to
    /// compare with and that can be asked about, and that are not the commit's own.
    pub signatures: BTreeMap<String, Signatures>,
    /// Of the untracked, the files that nothing vouches for and that leave the run verified all the same: `.DS_Store` files as
    /// Finder writes them, and a package manager's own list of what it installed.
    pub excepted: Paths,
    /// There when it ran, and not tracked by the commit. A folder stands for all in it.
    pub untracked: Paths,
    /// The test files of the spec that ran beside the project: they are not in [`Report::untracked`], and in a reason only where
    /// the commit asked for tracks something at their path.
    /// Left out when there are none.
    #[serde(skip_serializing_if = "Paths::is_empty")]
    pub test_files: Paths,
    /// How many folders that a build does not need were left out of what the run had, as the record says; the project still has them. It changes no
    /// result. Left out when there are none.
    #[serde(skip_serializing_if = "is_zero")]
    pub unneeded: u64,
}

/// What is known of the packages of one manager by the signatures of its host, or by what a host that signs nothing says now.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Signatures {
    /// How many are the archive that was signed for their name and version.
    pub signed: u64,
    /// How many are the archive that the host, which signs nothing, has for their name and version, asked now. Left out when there are none.
    #[serde(skip_serializing_if = "is_zero")]
    pub published: u64,
    /// Of the two, the packages that have a file from another that is so too, which their install script puts there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<String>,
    /// The folders of those that are not what their host signed, or has.
    pub other: Paths,
    /// How many of those came so from the manager's cache, which has another archive in the place of the one its host signed, or has.
    #[serde(rename = "otherInCache")]
    pub other_in_cache: u64,
    /// The folders of those whose version the host, asked now, has withdrawn, whatever else is said of them. It changes no result. Left out when there
    /// are none.
    #[serde(skip_serializing_if = "Paths::is_empty")]
    pub withdrawn: Paths,
    /// How many could not be told, by why. A lockfile can vouch for one all the same.
    pub unproven: BTreeMap<Unproven, u64>,
    /// The folders of those. One with a submodule is among them also when its host may not be asked about it.
    #[serde(rename = "unprovenPaths")]
    pub unproven_paths: Paths,
    /// How many of those have the step of a lockfile all the same, `locked` or `git-commit`, by why their host did not tell. They are counted in [`Report::vouched`].
    #[serde(skip)]
    pub locked: BTreeMap<Unproven, u64>,
    /// Of the locked ones that their host may not be asked about, how many for a setting of the project's own, by what is said of it.
    #[serde(skip)]
    pub since: BTreeMap<&'static str, u64>,
    /// Whether the manager's packages are folders of commits, so that no sentence may speak of archives and registries.
    #[serde(skip)]
    pub is_by_commit: bool,
    /// Whether the host of the manager signs nothing, so that no signature can be asked of it and no sentence may speak of one.
    #[serde(skip)]
    pub is_unsigned: bool,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// One reason for a result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Reason {
    pub why: Why,
    /// The package manager whose packages are counted; absent for a reason that is of none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manager: Option<String>,
    pub count: u64,
    /// The folders and files at the project's root that hold what was counted, those with most first, ten at most. Only
    /// for `other-files`.
    #[serde(rename = "in", skip_serializing_if = "Vec::is_empty")]
    pub at: Vec<VerifyPlace>,
}

/// What a reason counts. The first five make a run differ, and the others leave it unconfirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Why {
    TrackedDiffer,
    TrackedMissing,
    FoldersDiffer,
    PackagesAltered,
    /// Not what is in the archive that their host signed for their name and version, or has for them when it signs nothing.
    PackagesNotSigned,
    /// Neither the commit's nor a package's. A folder with nothing tracked counts as one.
    OtherFiles,
    /// With no step: no word of their host to tell them by, no archive that it names on this machine or a manager that is not known here, and no
    /// lockfile that vouches in the place of a host.
    PackagesUnproven,
    /// Links to a folder of the project that is not known to be the commit's.
    WorkspacesUnknown,
    Submodules,
}

impl Why {
    fn name(self) -> String {
        let name = serde_json::to_value(self).ok();
        let name = name.as_ref().and_then(|name| name.as_str());
        name.unwrap_or_default().to_owned()
    }

    fn differs(self) -> bool {
        use Why::{
            FoldersDiffer, PackagesAltered, PackagesNotSigned, TrackedDiffer, TrackedMissing,
        };
        matches!(
            self,
            TrackedDiffer | TrackedMissing | FoldersDiffer | PackagesAltered | PackagesNotSigned
        )
    }

    /// What `count` of it are, for a sentence; the packages are those of `manager`, whose host signs nothing when `is_unsigned`, and which are folders of
    /// commits when `is_by_commit`.
    fn says(self, count: u64, manager: &str, is_unsigned: bool, is_by_commit: bool) -> String {
        let (one, more) = match self {
            Why::TrackedDiffer => ("tracked file differs", "tracked files differ"),
            Why::TrackedMissing => ("tracked file was missing", "tracked files were missing"),
            Why::FoldersDiffer => ("folder differs", "folders differ"),
            Why::PackagesAltered => ("{} package was altered", "{} packages were altered"),
            Why::PackagesNotSigned if is_unsigned => (
                "{} package is not the one its registry has",
                "{} packages are not the ones their registry has",
            ),
            Why::PackagesNotSigned => (
                "{} package is not the one {} signed",
                "{} packages are not the ones {} signed",
            ),
            Why::OtherFiles => (
                "path is neither the commit's nor a package's",
                "paths are neither the commit's nor a package's",
            ),
            Why::PackagesUnproven => (
                "{} package has no proof of being the published one",
                "{} packages have no proof of being the published ones",
            ),
            Why::WorkspacesUnknown => (
                "workspace is not known to be the commit's",
                "workspaces are not known to be the commit's",
            ),
            Why::Submodules => ("submodule is not compared", "submodules are not compared"),
        };
        let says = if count == 1 { one } else { more };
        format!(
            "{count} {}",
            worded(says, is_by_commit).replace("{}", manager)
        )
    }
}

/// `text` of ours as it is said of a manager whose packages are folders of commits, when they are: it has no archive, and each package has a host of its own,
/// which is no registry.
fn worded(text: &str, is_by_commit: bool) -> String {
    match is_by_commit {
        true => text
            .replace("the public registry", "the host of their address")
            .replace("their registry", "their hosts")
            .replace("their host ", "their hosts ")
            .replace("the host not", "the hosts not")
            .replace("the host gave", "the hosts gave")
            .replace("archive", "commit")
            .replace("registry", "host"),
        false => text.to_owned(),
    }
}

/// The most places the summary names of the files that nothing vouches for.
const MAX_NAMED: usize = 5;
/// The most places a reason names.
const MAX_PLACES: usize = 10;

/// Some paths, and how many there are.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Paths {
    pub count: u64,
    /// The first 1000.
    pub paths: Vec<String>,
}

impl Paths {
    fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn add(&mut self, path: &[u8]) {
        self.count += 1;
        if self.paths.len() < MAX_LISTED {
            self.paths.push(String::from_utf8_lossy(path).into_owned());
        }
    }
}

/// What a run had at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Had {
    At(Mode, Id),
    /// A package, by the hash of its own files.
    Package(Id),
    /// A test file of the spec, which no commit has.
    Test,
    Absent,
}

/// How many packages of each manager, by its name.
type Counts = BTreeMap<String, u64>;

/// How many packages of a manager the members have, of those no word of a host can speak for.
#[derive(Debug, Default, Clone)]
struct Said {
    /// Those that were altered.
    altered: u64,
    /// Those that nothing confirms.
    unconfirmed: u64,
    /// Those of a manager this version does not know, whatever else is said of them.
    unknown: u64,
    /// Whether the manager's packages are folders of commits.
    is_by_commit: bool,
}

/// The lockfile that names a package, as the package's member says.
#[derive(Debug, Clone)]
struct Named {
    path: Vec<u8>,
    /// Whether the package was compared, and is as the archive this lockfile has the hash of.
    is_proof: bool,
}

/// What a run started from, as its members say.
#[derive(Debug, Default)]
struct Content {
    /// The commit under the rest, and the project's folder in it.
    commit: Option<(Id, Vec<u8>)>,
    /// The hash of all of it, when that is the only member.
    root: Option<Id>,
    /// What the members say of the packages of each manager, one that is not known here included.
    said: BTreeMap<String, Said>,
    /// The packages that a word of their host can speak for, by their folder: those that were as the user's cache had them, and those it had
    /// nothing of that their host may be asked about.
    named: BTreeMap<Vec<u8>, Asked>,
    /// The packages that no host may be asked about, though each was as its archive, by their folder. What the caches have of their host's word
    /// speaks for them all the same.
    unasked: BTreeMap<Vec<u8>, Asked>,
    /// The packages that were not compared and that no host may be asked about, whose lockfile has them at their host's address, by their folder. They
    /// are among the unconfirmed ones, and what is known of their host's word speaks only against them.
    unconfirmed: BTreeMap<Vec<u8>, Asked>,
    /// The manager of each of the unconfirmed ones, by its folder.
    unknown: BTreeMap<Vec<u8>, &'static str>,
    /// The lockfile that names a package, by the package's folder.
    locks: BTreeMap<Vec<u8>, Named>,
    /// The folders of the packages that were altered: each was compared with what a lockfile names.
    altered: BTreeSet<Vec<u8>>,
    /// The files that were let through for what they are.
    tolerated: BTreeSet<Vec<u8>>,
    /// What replaces the commit's, or is all there is, by path.
    at: BTreeMap<Vec<u8>, Had>,
}

/// Why no registry is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Offline {
    Requested,
    Policy,
    NotApproved,
}

impl Offline {
    /// Its name in the answer, and in the sentence.
    fn says(self) -> (&'static str, &'static str) {
        match self {
            Offline::Requested => ("requested", "as `--offline` says"),
            Offline::Policy => ("policy", "by the policy's `verifyNetwork`"),
            Offline::NotApproved => (
                "not-approved",
                "since the policy's `verifyNetwork` is `ask` and no user was asked",
            ),
        }
    }
}

/// Who asks for a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asker {
    /// The user, by a command.
    User,
    /// A client of the MCP server, for a model.
    Client,
}

/// Why the user's policy at `path` keeps a comparison for `asker` offline, if it does. Under `ask` a command is the asking, and nobody can say for
/// the user that a client may. A policy that is not there says nothing, and one that cannot be read keeps the network out.
pub(crate) fn kept_offline(path: &Path, asker: Asker) -> Option<Offline> {
    use crate::policy::{Policy, VerifyNetwork};
    if std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return None;
    }
    match Policy::load(path).map(|policy| policy.verify_network) {
        Ok(VerifyNetwork::Allow) => None,
        Ok(VerifyNetwork::Ask) if asker == Asker::User => None,
        Ok(VerifyNetwork::Ask) => Some(Offline::NotApproved),
        Ok(VerifyNetwork::Never) | Err(_) => Some(Offline::Policy),
    }
}

/// Asks, until `stop()`, after which there is no answer and none is kept, about the run `name` of the data directory of this process as [`verify`] does, with the user's caches, and asks the hosts of the packages unless
/// `offline`.
pub(crate) fn of_user(
    name: &str,
    project: &Path,
    rev: Option<&str>,
    offline: Option<Offline>,
    stop: signed::Stop,
) -> (Result<Report, Refusal>, Option<Verification>) {
    let with = With {
        managers: &Managers::of_user(),
        network: match offline {
            Some(why) => Err(why),
            None => Ok(signed::Network {
                ask: &|urls| signed::ask_hosts(urls, stop),
                fetch: &signed::fetch_from_host,
            }),
        },
        stop,
    };
    match crate::data::data_dir() {
        Ok(data) => verify(&data, name, project, rev, with),
        Err(refusal) => (Err(refusal), None),
    }
}

/// Where signatures and archives are to be had: the caches of the package managers, and their hosts unless none is to be asked.
#[derive(Clone, Copy)]
pub(crate) struct With<'a> {
    pub managers: &'a Managers,
    pub network: Result<signed::Network<'a>, Offline>,
    pub stop: signed::Stop<'a>,
}

/// Compares the run `name` of the data directory `data`, by its local name or its identifier, with the commit `rev`
/// of the repository that holds `project`, at that folder of it; without a `rev`, with the commit the run started from. The answer is kept
/// beside the journal, also that there is none when the cause is the run's.
///
/// Refuses a run that is not in the journal, one no command of which ran, one of another folder of the repository, one of which no list of files was kept, a commit that cannot be read, and
/// a repository that lacks the commit the run started from.
pub(crate) fn verify(
    data: &Path,
    name: &str,
    project: &Path,
    rev: Option<&str>,
    with: With,
) -> (Result<Report, Refusal>, Option<Verification>) {
    let entry = || {
        crate::data::check_private(&crate::data::canonical(data))?;
        journal::find(data, name)
            .map_err(|e| Refusal::unkeyed(format!("cannot read the journal: {e}")))?
            .ok_or_else(|| {
                Refusal::unkeyed("the journal has no such run; it keeps the latest ones")
            })
    };
    let entry = match entry() {
        Ok(entry) => entry,
        Err(refusal) => return (Err(refusal), None),
    };
    let answer = compare(&entry, project, rev, with);
    if (with.stop)() {
        let refusal = Refusal::unkeyed("the comparison was cancelled");
        return (Err(refusal), None);
    }
    // A refusal that is about what was asked, a folder or a commit that is not there for one, says nothing of the run.
    let is_the_runs = || match content_of(&entry, with.managers) {
        Ok(content) => rev.is_none() && content.commit.is_none(),
        Err(_) => true,
    };
    let about_run = answer.is_ok() || is_the_runs();
    let kept = about_run.then(|| kept(&entry, &answer, with.network.err()));
    if let Some(kept) = &kept
        && let Err(e) = journal::record_verification(data, kept)
    {
        eprintln!("journal: the answer is not kept: {e}");
    }
    (answer, kept)
}

/// The full name of the commit the run of `entry` started from. Refuses when the repository that holds `project` does not
/// have that commit, or `project` is not the folder of it that the run was of; and a run no commit is known of. No text of
/// the run or of the repository is in the reason.
pub(crate) fn has_run_commit(entry: &StoredEntry, project: &Path) -> Result<String, Refusal> {
    let refuse = |why: &str| Refusal::unkeyed(why.to_owned());
    // Only the commit is wanted, which no package manager is needed to read.
    let managers = Managers::new([]);
    let content = content_of(entry, &managers).map_err(refuse)?;
    let Some((commit, inside)) = content.commit else {
        return Err(refuse("the run started from no commit"));
    };
    let repo = Repo::of(project, BUDGET).map_err(|_| refuse("the project is in no repository"))?;
    if inside != repo.inside().as_bytes() {
        return Err(refuse("the run was of another folder of its repository"));
    }
    repo.tree_of(commit)
        .map_err(|_| refuse("the repository does not have the commit the run started from"))?;
    Ok(hex(&commit))
}

/// What is kept of `answer` about the run of `entry`.
fn kept(
    entry: &StoredEntry,
    answer: &Result<Report, Refusal>,
    offline: Option<Offline>,
) -> Verification {
    let name = entry.data.get("localName").and_then(|name| name.as_str());
    let none = Verification {
        format_version: VERIFICATION_VERSION,
        run: entry.id.clone(),
        local_name: name.unwrap_or_default().to_owned(),
        at: Timestamp::now().rfc3339(),
        by: env!("CARGO_PKG_VERSION").to_owned(),
        offline: offline.is_some(),
        offline_because: offline.map(|why| why.says().0.to_owned()),
        commit: None,
        own_commit: false,
        result: VerifyResult::None,
        refusal: None,
        summary: String::new(),
        reasons: Vec::new(),
        vouched: Vouched::new(),
        outside_lockfile: Counts::new(),
        excepted: 0,
        test_files: 0,
    };
    let report = match answer {
        Ok(report) => report,
        Err(refusal) => {
            return Verification {
                refusal: Some(refusal.reason.clone()),
                ..none
            };
        }
    };
    let reason = |reason: &Reason| VerifyReason {
        why: reason.why.name(),
        manager: reason.manager.clone(),
        count: reason.count,
        at: reason.at.clone(),
    };
    Verification {
        commit: Some(report.commit.clone()),
        own_commit: report.run_commit.as_ref() == Some(&report.commit),
        result: match report.result {
            Outcome::Verified => VerifyResult::Verified,
            Outcome::Differs => VerifyResult::Differs,
            Outcome::Unconfirmed => VerifyResult::Unconfirmed,
        },
        summary: report.summary.clone(),
        reasons: report.reasons.iter().map(reason).collect(),
        vouched: report.vouched.clone(),
        outside_lockfile: report.outside_lockfile.clone(),
        excepted: report.excepted.count,
        test_files: report.test_files.count,
        ..none
    }
}

fn compare(
    entry: &StoredEntry,
    project: &Path,
    rev: Option<&str>,
    with: With,
) -> Result<Report, Refusal> {
    let refuse = |why: &str| Refusal::unkeyed(why.to_owned());
    let content = content_of(entry, with.managers).map_err(refuse)?;
    if rev.is_none() && content.commit.is_none() {
        return Err(no_commit(entry));
    }
    let repo = Repo::of(project, BUDGET).map_err(|e| unread("the repository", e))?;
    if let Some((_, inside)) = &content.commit
        && inside != repo.inside().as_bytes()
    {
        return Err(Refusal::unkeyed(format!(
            "the run was of the folder {:?} of its repository, and --repo is {:?}",
            String::from_utf8_lossy(inside),
            repo.inside()
        )));
    }
    let commit = match (rev, &content.commit) {
        (Some(rev), _) => repo
            .resolve(rev)
            .map_err(|e| unread("the commit asked for", e))?,
        (None, Some((commit, _))) => *commit,
        (None, None) => return Err(no_commit(entry)),
    };
    let tree = |commit| repo.tree_of(commit);
    let target = tree(commit).map_err(|e| unread("the commit asked for", e))?;
    let base = content
        .commit
        .as_ref()
        .map(|(commit, _)| tree(*commit))
        .transpose()
        .map_err(|e| unread("the commit the run started from", e))?;
    let mut report = Report {
        run: entry.id.clone(),
        verdict: entry
            .data
            .pointer("/verdict/verdict")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned(),
        commit: hex(&commit),
        run_commit: content.commit.as_ref().map(|(c, _)| hex(c)),
        ..Default::default()
    };
    let packages = packages_of(entry)?;
    // Only here can what is said beside the members better an answer, so a manager that is not known has no links.
    let known = || {
        let known = packages.iter();
        known.filter(|(name, _)| with.managers.get(name).is_some())
    };
    let linked = known().flat_map(|(_, p)| p.linked_list.iter().flatten());
    let linked = linked.map(|link| link.path.clone().into_bytes()).collect();
    // What the record counts, which says it also where folders stand for files.
    let tests = entry
        .data
        .pointer("/files/testFiles")
        .and_then(|n| n.as_u64())
        .unwrap_or_default();
    let mut unknown = BTreeMap::new();
    let mut kept = BTreeSet::new();
    let mut to_prove = Vec::new();
    let mut compare = Compare {
        unknown: &mut unknown,
        kept: &mut kept,
        linked: &linked,
        to_prove: &mut to_prove,
        repo: &repo,
        content: &content,
        managers: with.managers,
        report: &mut report,
        left: MAX_ENTRIES,
        has_tests: tests > 0,
    };
    let done = match content.root {
        // The one hash of a run with test files covers them, so a commit with that hash tracks what they are.
        Some(root) if root != target || tests > 0 => {
            compare.report.folders.add(b".");
            Ok(())
        }
        Some(_) => compare.all_match(target),
        None => compare.folder(Some(target), base, b""),
    };
    done.map_err(|e| unread("a folder of the repository", e))?;
    // A folder can stand for packages in the list, and the counts are not under the identifier.
    let altered = packages.iter().map(|(name, p)| (name.clone(), p.altered));
    let mut altered: Counts = altered.collect();
    let mut said = content.said.clone();
    for (name, said) in &said {
        let count = altered.entry(name.clone()).or_default();
        *count = said.altered.max(*count);
    }
    let mut links = Counts::new();
    for (name, packages) in known() {
        let unknown = compare.links(target, base, packages);
        let unknown = unknown.map_err(|e| unread("a folder of the repository", e))?;
        links.insert(name.clone(), unknown);
    }
    // The lockfiles that the run had as the commit has them, each looked at once.
    let mut ours: BTreeMap<&[u8], bool> = BTreeMap::new();
    for named in content.locks.values() {
        if !ours.contains_key(&named.path[..]) {
            let is_ours = compare.is_commits(target, base, &named.path);
            let is_ours = is_ours.map_err(|e| unread("a folder of the repository", e))?;
            ours.insert(&named.path, is_ours);
        }
    }
    let lock_of = |package: &[u8]| {
        let named = content.locks.get(package);
        named.filter(|named| ours.get(&named.path[..]) == Some(&true))
    };
    report.packages = entry.data.get("packages").cloned();
    let unneeded = packages.values().map(|found| found.unneeded);
    report.unneeded = unneeded.fold(0, u64::saturating_add);
    let (at, asked): (Vec<_>, Vec<_>) = to_prove.into_iter().unzip();
    // The packages whose one difference is known for what it is.
    let mut explained = BTreeSet::new();
    // Those that were not altered and have a submodule. It is said beside the members, and changes no step but to none.
    let mut submodules = BTreeSet::new();
    for (manager, found) in known() {
        let all = found.altered_list.iter().flatten();
        let all = all.filter(|one| is_by_submodules(one));
        submodules.extend(all.map(|one| (&manager[..], one.path.as_bytes())));
    }
    let mut contradicted = BTreeSet::new();
    let proofs = signed::prove(&asked, with.managers, with.network.ok(), with.stop);
    let proved = at.iter().zip(&asked).zip(proofs);
    for ((path, one), proof) in proved {
        let (manager, is_withdrawn, proof) = (one.manager, proof.is_withdrawn(), proof.is());
        if content.unconfirmed.contains_key(path) {
            if !matches!(proof, Proved::Other | Proved::OtherInCache) {
                continue;
            }
            contradicted.insert(&path[..]);
            // It is counted with what differs, and no longer with what is not known.
            if let Some(said) = said.get_mut(manager) {
                said.unconfirmed = said.unconfirmed.saturating_sub(1);
            }
        }
        let signatures = report.signatures.entry(manager.to_owned());
        let signatures = signatures.or_default();
        if is_withdrawn {
            signatures.withdrawn.add(path);
        }
        let step = match proof {
            Proved::Signed | Proved::SignedWith(_) => Some(&mut signatures.signed),
            Proved::Published | Proved::PublishedWith(_) => Some(&mut signatures.published),
            Proved::OtherInCache | Proved::Other | Proved::Unproven(_) => None,
        };
        if let Some(count) = step {
            *count += 1;
            if lock_of(path).is_none() {
                *report
                    .outside_lockfile
                    .entry(manager.to_owned())
                    .or_default() += 1;
            }
        }
        match proof {
            Proved::Signed | Proved::Published => {}
            Proved::SignedWith(from) | Proved::PublishedWith(from) => {
                explained.insert(&path[..]);
                let with = format!("{}, with a file from {}", one.package, asked[from].package);
                if !signatures.with.contains(&with) {
                    signatures.with.push(with);
                }
            }
            Proved::Other => signatures.other.add(path),
            Proved::OtherInCache => {
                signatures.other.add(path);
                signatures.other_in_cache += 1;
            }
            Proved::Unproven(why) => {
                let why = match submodules.contains(&(manager, &path[..])) {
                    true => Unproven::Submodule,
                    false => why,
                };
                *signatures.unproven.entry(why).or_default() += 1;
                signatures.unproven_paths.add(path);
                if why.leaves_lockfile() && lock_of(path).is_some_and(|named| named.is_proof) {
                    *signatures.locked.entry(why).or_default() += 1;
                    let since = unasked_since(with.managers, &packages, manager, path);
                    if let Some(since) = since.filter(|_| why == Unproven::Unasked) {
                        *signatures.since.entry(since).or_default() += 1;
                    }
                }
            }
        }
    }
    // Of these nobody is asked, and the reason is known all the same.
    for (path, manager) in &content.unknown {
        if contradicted.contains(&path[..]) || !submodules.contains(&(*manager, &path[..])) {
            continue;
        }
        if let Some(said) = said.get_mut(*manager) {
            said.unconfirmed = said.unconfirmed.saturating_sub(1);
        }
        let signatures = report.signatures.entry((*manager).to_owned());
        let signatures = signatures.or_default();
        *signatures.unproven.entry(Unproven::Submodule).or_default() += 1;
        signatures.unproven_paths.add(path);
    }
    let is_by_commit = |name: &str| {
        let manager = with.managers.get(name);
        manager.is_some_and(|manager| manager.adapter().locks_commits())
    };
    for (name, signatures) in &mut report.signatures {
        signatures.is_by_commit = is_by_commit(name);
        let manager = with.managers.get(name);
        let host = manager.and_then(|manager| manager.adapter().host());
        signatures.is_unsigned = host.is_none_or(|host| host.keys().is_empty());
    }
    let of = |count: fn(&Signatures) -> u64| -> Counts {
        let each = report.signatures.iter();
        each.map(|(name, one)| (name.clone(), count(one))).collect()
    };
    let (signed, published) = (of(|one| one.signed), of(|one| one.published));
    let other = of(|one| one.other.count);
    let locked = of(|one| one.locked.values().sum());
    let (commits, locked): (Counts, Counts) =
        locked.into_iter().partition(|(name, _)| is_by_commit(name));
    // Those in a folder that is one member are counted with that folder.
    let mut unproven = of(|one| one.unproven_paths.count - one.locked.values().sum::<u64>());
    for (name, said) in &said {
        let all = said.unconfirmed + said.unknown;
        *unproven.entry(name.clone()).or_default() += all;
    }
    for (word, counts) in [
        (SIGNED, &signed),
        (PUBLISHED, &published),
        (GIT_COMMIT, &commits),
        (LOCKED, &locked),
        (CONTRADICTED, &altered),
        (CONTRADICTED, &other),
        (NONE, &unproven),
    ] {
        for (name, count) in counts.iter().filter(|(_, count)| **count > 0) {
            let words = report.vouched.entry(name.clone()).or_default();
            let all = words.entry(word.to_owned()).or_default();
            // One of them is what the record says, which can be any number.
            *all = all.saturating_add(*count);
        }
    }
    let one = |why, count| vec![(why, None, count)];
    let each = |why, counts: Counts| {
        let each = counts.into_iter();
        each.map(|(name, count)| (why, Some(name), count)).collect()
    };
    report.reasons = [
        one(Why::TrackedDiffer, report.differing.count),
        one(Why::TrackedMissing, report.missing.count),
        one(Why::FoldersDiffer, report.folders.count),
        each(Why::PackagesAltered, altered),
        each(Why::PackagesNotSigned, other),
        one(Why::OtherFiles, unknown.values().sum()),
        each(Why::PackagesUnproven, unproven),
        each(Why::WorkspacesUnknown, links),
        one(Why::Submodules, report.submodules.count),
    ]
    .into_iter()
    .flatten()
    .filter(|(.., count)| *count > 0)
    .map(|(why, manager, count)| Reason {
        why,
        manager,
        count,
        at: match why {
            Why::OtherFiles => places(&unknown),
            _ => Vec::new(),
        },
    })
    .collect();
    report.result = match &report.reasons[..] {
        [] => Outcome::Verified,
        [first, ..] if first.why.differs() => Outcome::Differs,
        _ => Outcome::Unconfirmed,
    };
    let coarse = entry
        .data
        .pointer("/files/coarse")
        .and_then(|c| c.as_bool())
        == Some(true);
    if coarse {
        report.test_files.count = tests;
    }
    let excepted = excepted(&report.excepted, &content, with.managers);
    let doubted = packages.values().map(|p| p.doubted);
    report.summary = summary(
        &report,
        unknown.len(),
        &excepted,
        &said,
        doubted.fold(0, u64::saturating_add),
        coarse,
        &kept_since(&kept, &content, with.managers, report.unneeded),
    );
    for (manager, found) in &packages {
        let changed = |p: &&PackageAltered| {
            let path = p.path.as_bytes();
            let named = content.named.get(path);
            named.is_some_and(|one| one.manager == manager)
                && !explained.contains(path)
                && !is_by_submodules(p)
        };
        let changed = found.altered_list.iter().flatten().filter(changed).count();
        if changed > 0 {
            report.summary += &format!(
                " Not as {manager}'s cache has them, as `packages.{manager}.alteredList` says, and perhaps by their own install script: {changed}."
            );
        }
    }
    if let Err(why) = with.network {
        let (name, says) = why.says();
        let has_host = |name: &&str| {
            let manager = with.managers.get(name);
            manager.is_some_and(|manager| manager.adapter().host().is_some())
        };
        let hosts = asked.iter().filter(|one| one.may_ask);
        let hosts: BTreeSet<_> = hosts.map(|one| one.manager).collect();
        for manager in hosts.into_iter().filter(has_host) {
            report.offline_because = Some(name);
            report.summary += &match is_by_commit(manager) {
                true => format!(" The hosts of {manager} packages were not asked, {says}."),
                false => format!(" {manager}'s registry was not asked, {says}."),
            };
        }
    }
    Ok(report)
}

/// Why the host of `manager` may not be asked about the package at `path`, when that is the project's own setting, by what the record has beside
/// the list of files. It only says why, and `None` for one that is from elsewhere by its own address, or that the record may have no room for.
fn unasked_since(
    managers: &Managers,
    packages: &Packages,
    manager: &str,
    path: &[u8],
) -> Option<&'static str> {
    let found = packages.get(manager)?;
    let doubted = found.doubted_list.as_ref()?;
    let is_other = |one: &PackageDoubted| {
        one.path.as_bytes() == path && one.why.contains(&PackageDoubt::OtherSource)
    };
    if doubted.len() as u64 != found.doubted || doubted.iter().any(is_other) {
        return None;
    }
    let adapter = managers.get(manager)?.adapter();
    adapter.unasked_since(&found.settings, std::str::from_utf8(path).ok()?)
}

/// Those of `unknown` with most, by name when as many.
fn places(unknown: &BTreeMap<Vec<u8>, u64>) -> Vec<VerifyPlace> {
    let mut places: Vec<_> = unknown.iter().collect();
    places.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
    let places = places.into_iter().take(MAX_PLACES);
    let at = |(path, count): (&Vec<u8>, &u64)| VerifyPlace {
        path: String::from_utf8_lossy(path).into_owned(),
        count: *count,
    };
    places.map(at).collect()
}

/// How many packages of each manager have each step, for a sentence, and of those that a lockfile vouches for why their host does not vouch for them; empty when
/// none has a step.
fn steps(report: &Report) -> String {
    let mut says = Vec::new();
    for (manager, words) in &report.vouched {
        for step in STEPS {
            let Some(count) = words.get(step) else {
                continue;
            };
            says.push(format!("{count} {manager} {step}"));
            if matches!(step, GIT_COMMIT | LOCKED)
                && let Some(one) = report.signatures.get(manager)
            {
                let mut left = one.locked.clone();
                if let Some(unasked) = left.get_mut(&Unproven::Unasked) {
                    *unasked = unasked.saturating_sub(one.since.values().sum());
                }
                left.retain(|_, n| *n > 0);
                let all = left.len() + one.since.len() == 1;
                let host = worded("registry", one.is_by_commit);
                says.extend(one.since.iter().map(|(why, n)| match all {
                    true => format!("their {host} not asked, since {why}"),
                    false => format!("the {host} not asked about {n}, since {why}"),
                }));
                says.extend(left.iter().filter_map(|(why, n)| {
                    let of = (!all).then_some(*n);
                    let why = unsigned_since(*why, of, one.is_unsigned)?;
                    Some(worded(&why, one.is_by_commit))
                }));
            }
        }
    }
    says.join(", ")
}

/// Why no host vouches for packages that a lockfile vouches for, `some` of them or all; `None` when there is no host, and so nothing that was not asked. `is_unsigned`
/// is of a host that has no signatures to ask for.
fn unsigned_since(why: Unproven, some: Option<u64>, is_unsigned: bool) -> Option<String> {
    let not_asked = |when: &str| match (some, is_unsigned) {
        (None, false) => format!("their signatures not asked{when}"),
        (None, true) => format!("their host not asked{when}"),
        (Some(n), false) => format!("the signatures of {n} not asked{when}"),
        (Some(n), true) => format!("the host not asked about {n}{when}"),
    };
    Some(match why {
        Unproven::NoHost => return None,
        Unproven::Unasked => match some {
            None => "no host may be asked about them".to_owned(),
            Some(n) => format!("no host may be asked about {n}"),
        },
        Unproven::Offline => not_asked(""),
        Unproven::OutOfTime => not_asked(" in the time there is"),
        Unproven::Unreachable => match some {
            None => "their host gave no answer".to_owned(),
            Some(n) => format!("the host gave no answer about {n}"),
        },
        // None of these leaves a package locked.
        Unproven::NoSignature
        | Unproven::NoVersion
        | Unproven::UnknownKey
        | Unproven::BadSignature
        | Unproven::NoArchive
        | Unproven::TooLarge
        | Unproven::NoRoom
        | Unproven::NotRead
        | Unproven::Submodule
        | Unproven::NoGiver => return None,
    })
}

/// The sentence of `report`, whose result, counts and reasons are set. A run that is verified has the [`steps`] of its packages first; any other
/// has the reasons first, and then the steps. Of the `all` places three are named.
/// `said` is what the members say of packages, `doubted` how many have something that does not agree, and `kept` is of [`kept_since`].
fn summary(
    report: &Report,
    all: usize,
    excepted: &str,
    said: &BTreeMap<String, Said>,
    doubted: u64,
    coarse: bool,
    kept: &str,
) -> String {
    let because: Vec<String> = report
        .reasons
        .iter()
        .map(|reason| {
            let manager = reason.manager.as_deref().unwrap_or_default();
            let host = report.signatures.get(manager);
            let is_unsigned = host.is_some_and(|one| one.is_unsigned);
            let is_by_commit = host.is_some_and(|one| one.is_by_commit);
            let mut says = reason
                .why
                .says(reason.count, manager, is_unsigned, is_by_commit);
            for (n, at) in reason.at.iter().take(3).enumerate() {
                // Quoted and cut, since the project chose it.
                let name: String = at.path.chars().take(40).collect();
                says += &format!("{}{name:?}", if n == 0 { ", in " } else { ", " });
            }
            if !reason.at.is_empty() && all > 3 {
                says += &format!(" and {} more", all - 3);
            }
            says
        })
        .collect();
    let steps = steps(report);
    // How many test files and how many paths that are not there, after the word of the result, and what "every file" is then of.
    let (mut beside, of) = match report.test_files.count {
        0 => (String::new(), ""),
        n => {
            let files = if n == 1 { "file" } else { "files" };
            let beside = format!(", with {n} test {files} beside the project");
            (beside, " of the project")
        }
    };
    if report.unneeded > 0 {
        let n = report.unneeded;
        let paths = if n == 1 { "path" } else { "paths" };
        beside += &format!(", {n} {paths} a build does not need left out");
    }
    beside += kept;
    let result = match report.result {
        Outcome::Verified => {
            let (packages, whose) = match &steps[..] {
                "" => (String::new(), "the commit's"),
                _ => (
                    format!(", packages: {steps}"),
                    "the commit's or of one of these packages",
                ),
            };
            match excepted {
                "" => format!("verified{beside}{packages}: every file{of} is {whose}"),
                _ => format!(
                    "verified{beside}{packages}, except {excepted}: every other file{of} is {whose}"
                ),
            }
        }
        Outcome::Unconfirmed => format!("unconfirmed{beside}: nothing differs, and "),
        Outcome::Differs => format!("differs{beside}: "),
    };
    let mut says = format!("{result}{}.", because.join("; "));
    if report.result != Outcome::Verified && !steps.is_empty() {
        says += &format!(" Packages: {steps}.");
    }
    says += &format!(
        " Tracked files with the commit's content: {}.",
        report.matched
    );
    for (manager, one) in &report.signatures {
        if one.signed > 0 {
            says += &format!(
                " {manager} packages with {manager}'s signature: {}.",
                one.signed
            );
        }
        if one.published > 0 {
            let whose = match one.is_by_commit {
                true => "their hosts have".to_owned(),
                false => format!("{manager}'s registry has"),
            };
            says += &format!(
                " {manager} packages that are what {whose}: {}.",
                one.published
            );
        }
        for with in &one.with {
            says += &format!(" {with}.");
        }
    }
    for (manager, one) in &report.signatures {
        if one.other_in_cache > 0 {
            let n = one.other_in_cache;
            let was = if one.is_unsigned {
                "published"
            } else {
                "signed"
            };
            says += &format!(" Not as {was} already in {manager}'s cache: {n}.");
        }
    }
    for (manager, one) in &report.signatures {
        if !one.withdrawn.is_empty() {
            let n = one.withdrawn.count;
            says += &format!(
                " {manager} packages whose version {manager}'s {} has withdrawn: {n}.",
                worded("registry", one.is_by_commit)
            );
        }
    }
    let mut unproven: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (manager, one) in &report.signatures {
        for (why, n) in &one.unproven {
            let n = n - one.locked.get(why).copied().unwrap_or_default();
            if n > 0 {
                let each = unproven.entry(manager).or_default();
                let why = why.says(manager, one.is_unsigned);
                each.push(format!("{n} {}", worded(&why, one.is_by_commit)));
            }
        }
    }
    for (manager, said) in said {
        for (n, why) in [
            (
                said.unconfirmed,
                "not known to come from the public registry",
            ),
            (
                said.unknown,
                "of a package manager this version does not know",
            ),
        ] {
            if n > 0 {
                let each = unproven.entry(manager).or_default();
                each.push(format!("{n} {}", worded(why, said.is_by_commit)));
            }
        }
    }
    // Whose they are is said when they are not all of one.
    let is_one = unproven.len() == 1;
    let each = unproven.iter().map(|(manager, each)| match is_one {
        true => each.join(", "),
        false => format!("of {manager}, {}", each.join(", ")),
    });
    let each: Vec<_> = each.collect();
    if !each.is_empty() {
        says += &format!(" Without proof: {}.", each.join("; "));
    }
    if report.result != Outcome::Verified && !excepted.is_empty() {
        says += &format!(" Besides, {excepted}.");
    }
    if doubted > 0 {
        says += &format!(" To look at, packages whose name or source does not agree: {doubted}.");
    }
    if coarse {
        says += " The run had too many files for a list of each, and whole folders stand for what is in them.";
    }
    if report.run_commit.is_none() {
        says += " The run started from no commit, and was compared by its hashes alone.";
    }
    says + " The project's .git is not covered."
}

/// How many files `paths` are, and the first places, a package's by its name; empty for none.
fn excepted(paths: &Paths, content: &Content, managers: &Managers) -> String {
    if paths.count == 0 {
        return String::new();
    }
    let mut places: BTreeMap<String, u64> = BTreeMap::new();
    for path in &paths.paths {
        let above = path.match_indices('/').map(|(end, _)| &path[..end]);
        let package = above
            .rev()
            // One with a name that is no text has this in its place, which can be another's name.
            .filter(|folder| !folder.contains(char::REPLACEMENT_CHARACTER))
            .find_map(|folder| content.named.get(folder.as_bytes()));
        let package = package.filter(|one| {
            let manager = managers.get(one.manager);
            manager.is_some_and(|manager| manager.adapter().is_package(&one.package))
        });
        // The name of the file, which is one of a few, comes first; the folder is the project's text, quoted and cut.
        let (folder, name) = split(path);
        let place = match package {
            Some(one) => format!("{} + {name}", one.package),
            None if folder.is_empty() => name.to_owned(),
            None => format!(
                "{name} in {:?}",
                folder.chars().take(40).collect::<String>()
            ),
        };
        *places.entry(place).or_default() += 1;
    }
    let first = places.iter().take(MAX_NAMED);
    let named: u64 = first.clone().map(|(_, n)| n).sum();
    let first: Vec<_> = first
        .map(|(place, n)| match n {
            1 => place.clone(),
            _ => format!("{place} ({n})"),
        })
        .collect();
    let more = match paths.count - named {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let files = if paths.count == 1 { "file" } else { "files" };
    format!(
        "{} {files} not checked, {}{more}",
        paths.count,
        first.join(", ")
    )
}

/// The counts of packages in `entry` by manager, none when it has none. An error when a name or a setting is no
/// [short word](is_short_word), and when there are over [`MAX_MANAGERS`], or over [`MAX_WORDS`] settings for one: no run is recorded so.
fn packages_of(entry: &StoredEntry) -> Result<Packages, Refusal> {
    let packages = entry.data.get("packages").cloned();
    let packages = packages.map_or(Ok(Packages::new()), serde_json::from_value);
    let is_known = |packages: &Packages| {
        let mut words = packages.values().flat_map(|found| &found.settings);
        packages.len() <= MAX_MANAGERS
            && packages
                .values()
                .all(|found| found.settings.len() <= MAX_WORDS)
            && packages.keys().all(|name| is_short_word(name))
            && words.all(|word| is_short_word(word))
    };
    let packages = packages.ok().filter(is_known);
    packages.ok_or_else(|| Refusal::unkeyed(UNKNOWN_FORM.to_owned()))
}

/// The two forms of a repository that are not read.
const SHA256: &str = "this version does not read repositories with SHA-256 object names";
const REFTABLE: &str =
    "this version does not read repositories that keep their references in reftables";

/// Why a run that is to be compared with its own commit has no answer.
fn no_commit(entry: &StoredEntry) -> Refusal {
    let why = entry.data.pointer("/files/noCommit");
    let why = why.and_then(|why| serde_json::from_value(why.clone()).ok());
    Refusal::unkeyed(match why {
        Some(NoCommit::Sha256Repository) => format!("the run's commit is not known: {SHA256}"),
        Some(NoCommit::ReftableRefs) => format!("the run's commit is not known: {REFTABLE}"),
        _ => NO_COMMIT.to_owned(),
    })
}

const NO_COMMIT: &str = "the run started from no commit, so there is none to compare it with";

/// Why an entry that says something this version does not know is not judged.
const UNKNOWN_FORM: &str = "the list of the run's files is not one this version reads";

fn unread(what: &str, why: NoCommit) -> Refusal {
    Refusal::unkeyed(match why {
        NoCommit::NoRepository => "the folder is in no git repository".to_owned(),
        NoCommit::NoSuchCommit => format!("{what} is not in the repository, or has no such folder"),
        NoCommit::Unreadable => format!("{what} cannot be read, or is not in the repository"),
        NoCommit::OutOfTime => format!("{what} could not be read within {BUDGET:?}"),
        NoCommit::Sha256Repository => format!("{what} cannot be read: {SHA256}"),
        NoCommit::ReftableRefs => format!("{what} cannot be read: {REFTABLE}"),
    })
}

/// What the members of `entry` say, or why they say nothing.
fn content_of(entry: &StoredEntry, managers: &Managers) -> Result<Content, &'static str> {
    let data = &entry.data;
    if data.pointer("/verdict/verdict").and_then(|v| v.as_str()) == Some("refused") {
        return Err("the run was refused: no command ran on any file");
    }
    if data.pointer("/files/root").is_some() {
        return Err(
            "the run was secure: only one hash over all its files was kept, and no list of them",
        );
    }
    let broken = UNKNOWN_FORM;
    let Some(members) = entry.sets.as_ref().and_then(|sets| sets.get("over")) else {
        return Err(
            "no list of files was kept for the run: it was refused before it had them, they were not read whole, or an earlier version recorded it",
        );
    };
    let ours = data.get("formatVersion").and_then(|v| v.as_u64()) == Some(FORMAT_VERSION.into());
    if !ours || !entry.id.contains(";over=sha256:") || data.pointer("/files/incomplete").is_some() {
        return Err(broken);
    }
    let line = serde_json::to_value(entry).map_err(|_| broken)?;
    if !ref_id::validate_envelope(&entry.id, &line).is_ok_and(|v| v.admissible) {
        return Err("the run's list of files is not the one its identifier was made from");
    }
    let mut content = Content::default();
    for (n, member) in members.iter().enumerate() {
        read_member(member, n == 0, managers, &mut content).ok_or(broken)?;
    }
    if content.said.len() > MAX_MANAGERS {
        return Err(broken);
    }
    // A folder that is one member says all there is in it, and the root of all says everything.
    let above = |path: &[u8]| {
        let mut ends = (0..path.len()).filter(|i| path[*i] == b'/');
        // A package's hash says nothing of those installed in it.
        ends.any(|end| !matches!(content.at.get(&path[..end]), None | Some(Had::Package(_))))
    };
    if content.root.is_some() && members.len() > 1 || content.at.keys().any(|p| above(p)) {
        return Err(broken);
    }
    Ok(content)
}

fn package_of(named: &str) -> Option<Package> {
    let (name, version) = named
        .rsplit_once('@')
        .filter(|(name, _)| !name.is_empty())?;
    Some(Package {
        name: name.to_owned(),
        version: version.to_owned(),
    })
}

impl Content {
    /// Adds what `manager` is said to have put beside its packages. It is looked at as the run starts, by what is known of the manager, so
    /// that of one that is not known here is without proof. `None` when `manager` is no name of one.
    fn add_links(&mut self, managers: &Managers, manager: &str) -> Option<()> {
        if !is_short_word(manager) {
            return None;
        }
        if managers.get(manager).is_none() {
            self.said.entry(manager.to_owned()).or_default().unknown += 1;
        }
        Some(())
    }

    /// Adds that the lockfile at `lock` is said to name the package at `path`, which is as `standing` says. It proves something only of one that is
    /// as its archive, and is looked up only of one that is proved or asked about. `None` when `lock` is no path as [`encode`](crate::compose::encode)
    /// writes one.
    fn add_lock(&mut self, standing: &str, path: &[u8], lock: Option<&str>) -> Option<()> {
        let Some(lock) = lock else {
            return Some(());
        };
        let named = Named {
            path: decode(lock).filter(|path| !path.is_empty())?,
            is_proof: matches!(standing, "intact" | "unasked"),
        };
        self.locks.insert(path.to_vec(), named);
        Some(())
    }

    /// Adds the package at `path`, whose files have the hash `id`, which `manager` is said to have and to be as `standing` says. Only one of a
    /// manager that is known is ever proved, and nobody is asked about one that is `unasked`. `at_host` is whether its lockfile is said to have it at its
    /// host's address. `None` when `manager` is no name of one, and for a package that is as its archive, that is to be asked about, or that is
    /// `at_host`, and has no name.
    fn add_package(
        &mut self,
        managers: &Managers,
        manager: &str,
        (standing, at_host): (&str, bool),
        path: &[u8],
        package: Option<Package>,
        id: Id,
    ) -> Option<()> {
        if !is_short_word(manager) {
            return None;
        }
        let said = self.said.entry(manager.to_owned()).or_default();
        match (standing, managers.get(manager)) {
            ("altered", _) => {
                said.altered += 1;
                self.altered.insert(path.to_vec());
            }
            (_, None) => said.unknown += 1,
            (_, Some(manager)) => {
                let is_unconfirmed = standing == "unconfirmed";
                said.is_by_commit = manager.adapter().locks_commits();
                if is_unconfirmed {
                    said.unconfirmed += 1;
                    let name = manager.adapter().name();
                    self.unknown.insert(path.to_vec(), name);
                }
                if is_unconfirmed && !at_host {
                    return Some(());
                }
                let one = Asked {
                    manager: manager.adapter().name(),
                    package: package?,
                    id,
                    may_ask: !is_unconfirmed && standing != "unasked",
                    at_host,
                };
                let all = match standing {
                    "unconfirmed" => &mut self.unconfirmed,
                    "unasked" => &mut self.unasked,
                    _ => &mut self.named,
                };
                all.insert(path.to_vec(), one);
            }
        }
        Some(())
    }
}

/// Adds what `member` says to `content`; `None` when it has another form than the composition writes. So is one with a word more: a later version
/// can say there what makes the answer worse.
fn read_member(
    member: &str,
    first: bool,
    managers: &Managers,
    content: &mut Content,
) -> Option<()> {
    let parsed = ref_id::parse(member).ok().filter(|p| p.status == "ok")?;
    let qualifier = |key: &str| {
        let found = parsed.qualifiers.iter().find(|q| q.key == key);
        found.map(|q| q.value.as_str())
    };
    let state = qualifier("state")?;
    let is_named = member.starts_with("ref:pkg:");
    let is_known = |key: &str| key == "state" || is_named && matches!(key, "corpus" | "lock");
    let mut keys = parsed.qualifiers.iter().map(|q| &q.key);
    if !keys.all(|key| is_known(key)) || is_named && parsed.fragment.is_some() {
        return None;
    }
    let id = |form: &str| crate::repo::id_of(state.strip_prefix(form)?);
    let (path, had) = if is_named {
        let file = qualifier("corpus")?;
        let (manager, named) = member.strip_prefix("ref:pkg:")?.split_once('/')?;
        let path = match managers.get(manager) {
            Some(manager) => {
                let manifest = manager.adapter().manifest();
                file.strip_suffix(manifest)?.strip_suffix('/')?
            }
            // Which file of a package it names one by is not known.
            None => file.rsplit_once('/')?.0,
        };
        let path = path.as_bytes().to_vec();
        let content_id = id("swh:1:dir:")?;
        let named = named.split(';').next()?;
        let named = named.replacen("%40", "@", 1);
        let package = Some(package_of(&named)?);
        content.add_lock("intact", &path, qualifier("lock"))?;
        let standing = ("intact", false);
        content.add_package(managers, manager, standing, &path, package, content_id)?;
        (path, Had::Package(content_id))
    } else if let Some(fragment) = &parsed.fragment {
        let refinement = |key: &str| {
            let found = fragment.refinements.iter().find(|r| r.key == key);
            found.map(|r| r.value.as_str())
        };
        let kind = refinement("kind");
        let known: &[&str] = match kind {
            None => &[],
            Some("links") => &["kind", "manager"],
            Some("intact" | "claimed") => &["kind", "manager", "claims", "lock"],
            Some("unasked" | "unconfirmed") => &["kind", "manager", "claims", "lock", "address"],
            Some("altered") => &["kind", "manager", "claims"],
            Some(_) => &["kind"],
        };
        let mut keys = fragment.refinements.iter().map(|r| &r.key[..]);
        if !keys.all(|key| known.contains(&key)) {
            return None;
        }
        let had = match kind {
            None => Had::At(Mode::File { exec: false }, id("swh:1:cnt:")?),
            Some("exec") => Had::At(Mode::File { exec: true }, id("swh:1:cnt:")?),
            Some("link") => Had::At(Mode::Link, id("swh:1:cnt:")?),
            Some("tolerated") => {
                content.tolerated.insert(decode(&fragment.path)?);
                Had::At(Mode::File { exec: false }, id("swh:1:cnt:")?)
            }
            Some("dir") => Had::At(Mode::Dir, id("swh:1:dir:")?),
            // Only below the place: anywhere else it would be a file of the project that is not compared.
            Some("test")
                if decode(&fragment.path)
                    .is_some_and(|path| std::str::from_utf8(&path).is_ok_and(is_test)) =>
            {
                id("swh:1:cnt:")?;
                Had::Test
            }
            Some("links") => {
                id("swh:1:dir:")?;
                return content.add_links(managers, refinement("manager")?);
            }
            Some(standing @ ("intact" | "unasked" | "claimed" | "altered" | "unconfirmed")) => {
                let content_id = id("swh:1:dir:")?;
                let manager = refinement("manager")?;
                let at_host = match refinement("address") {
                    None => false,
                    Some("host") => true,
                    Some(_) => return None,
                };
                let is_named = matches!(standing, "intact" | "unasked" | "claimed") || at_host;
                let package = if is_named {
                    let named = String::from_utf8(decode(refinement("claims")?)?).ok()?;
                    Some(package_of(&named)?)
                } else {
                    None
                };
                let at = decode(&fragment.path)?;
                content.add_lock(standing, &at, refinement("lock"))?;
                let standing = (standing, at_host);
                content.add_package(managers, manager, standing, &at, package, content_id)?;
                Had::Package(content_id)
            }
            Some("absent") => Had::Absent,
            Some("base") if first => {
                content.commit = Some((id("git:")?, decode(&fragment.path)?));
                return Some(());
            }
            _ => return None,
        };
        (decode(&fragment.path)?, had)
    } else if first && state.starts_with("git:") {
        content.commit = Some((id("git:")?, Vec::new()));
        return Some(());
    } else {
        content.root = Some(id("swh:1:dir:").filter(|_| first)?);
        return Some(());
    };
    content.at.insert(path, had).is_none().then_some(())
}

/// An error for a path over the bounds.
fn within(path: &[u8]) -> Result<(), NoCommit> {
    let depth = path.iter().filter(|b| **b == b'/').count();
    if depth > MAX_DEPTH || path.len() > MAX_PATH {
        return Err(NoCommit::Unreadable);
    }
    Ok(())
}

/// Whether what is at `path` is a list that a package manager keeps for itself.
fn is_own_list(managers: &Managers, path: &[u8], mode: Mode) -> bool {
    let kind = match mode {
        Mode::File { exec } => Kind::File { exec },
        _ => return false,
    };
    std::str::from_utf8(path).is_ok_and(|path| managers.is_own_list(path, kind))
}

/// The place of what a build does not need that `path` is, or is below.
fn place_of(managers: &Managers, path: &[u8]) -> Option<String> {
    let path = std::str::from_utf8(path).ok()?;
    let mut all = managers.iter().filter_map(|one| one.adapter().unneeded());
    all.find_map(|unneeded| {
        let mut ups = above(path).chain([path]);
        ups.find(|up| unneeded.top_of(up).is_some())
    })
    .map(str::to_owned)
}

/// Why `kept`, places of what a build does not need, were not left out of the run, for a sentence; empty for none. The record has the reason of none. Known is only
/// whether a lockfile names the package that a place goes with: where none does, nothing is left out; and that no bound was met where `left_out` others were. A place with no
/// package is a folder as any other.
fn kept_since(
    kept: &BTreeSet<String>,
    content: &Content,
    managers: &Managers,
    left_out: u64,
) -> String {
    let is_named =
        |package: &[u8]| content.locks.contains_key(package) || content.altered.contains(package);
    // Whether a package that goes with the place is named; `None` when there is none.
    let of = |place: &String| -> Option<bool> {
        let mut all = managers.iter().filter_map(|one| one.adapter().unneeded());
        let below = all.find_map(|unneeded| unneeded.top_of(place))? + "/";
        let is_package = |path: &[u8]| matches!(content.at.get(path), Some(Had::Package(_)));
        if place.starts_with(&below) {
            let own = split(place).0.as_bytes();
            return is_package(own).then(|| is_named(own));
        }
        let from = content.at.range(below.clone().into_bytes()..);
        let from = from.map(|(path, _)| &path[..]);
        let packages = from
            .take_while(|path| path.starts_with(below.as_bytes()))
            .filter(|path| is_package(path));
        packages
            .map(is_named)
            .reduce(|any, is_named| any || is_named)
    };
    let known: Vec<bool> = kept.iter().filter_map(of).collect();
    let (all, named) = (known.len(), known.iter().filter(|is| **is).count());
    if all == 0 {
        return String::new();
    }
    let (paths, was) = match all {
        1 => ("path", "was"),
        _ => ("paths", "were"),
    };
    let (places, time) = limits();
    let unnamed = "no lockfile names the package in a form that is read here";
    let bounds = match left_out {
        0 => format!(
            "perhaps the project has over {places} of them, takes over {} s to look through or cannot be read whole",
            time.as_secs()
        ),
        _ => "perhaps it is no plain folder, or a file of the run's own is there".to_owned(),
    };
    let why = match (named, all - named) {
        (0, _) => unnamed.to_owned(),
        (_, 0) => bounds,
        (_, rest) => format!("{unnamed} for {rest}, and {bounds}"),
    };
    format!(", {all} {paths} a build does not need {was} not left out, since {why}")
}

struct Compare<'a> {
    repo: &'a Repo,
    content: &'a Content,
    managers: &'a Managers,
    report: &'a mut Report,
    /// How many of the untracked are not known to be anyone's, neither a published package nor a package manager's own, by the first
    /// step of their path.
    unknown: &'a mut BTreeMap<Vec<u8>, u64>,
    /// The places of what a build does not need where something nobody is known to vouch for was all the same.
    kept: &'a mut BTreeSet<String>,
    /// The links the run took for ones to a workspace.
    linked: &'a BTreeSet<Vec<u8>>,
    /// The packages that are not the commit's own, by their folder.
    to_prove: &'a mut Vec<(Vec<u8>, Asked)>,
    /// The entries of trees that may still be read.
    left: usize,
    /// Whether the run had test files.
    has_tests: bool,
}

impl Compare<'_> {
    /// Compares the folder at `prefix`, which ends in a slash or is empty: `target` is the tree the commit has there,
    /// `base` the one the run's own commit has.
    fn folder(
        &mut self,
        target: Option<Id>,
        base: Option<Id>,
        prefix: &[u8],
    ) -> Result<(), NoCommit> {
        // Each name with what the commit has at it, and what the run had by its own commit.
        within(prefix)?;
        let mut names: BTreeMap<Vec<u8>, [Option<(Mode, Id)>; 2]> = BTreeMap::new();
        for (side, tree) in [target, base].into_iter().enumerate() {
            for entry in tree.map_or(Ok(Vec::new()), |tree| self.read(tree))? {
                names.entry(entry.name).or_default()[side] = Some((entry.mode, entry.id));
            }
        }
        for path in self.under(prefix) {
            let rest = &path[prefix.len()..];
            let name = rest.split(|b| *b == b'/').next().unwrap_or(rest);
            names.entry(name.to_vec()).or_default();
        }
        for (name, [want, base]) in names {
            self.repo.in_time()?;
            within(&name)?;
            let path = [prefix, &name].concat();
            let had = match self.content.at.get(&path) {
                Some(had) => *had,
                None => base.map_or(Had::Absent, |(mode, id)| Had::At(mode, id)),
            };
            let recorded = self.content.at.contains_key(&path);
            let inside = [&path[..], b"/"].concat();
            // A folder that is not one member has its parts compared, unless both commits have it and nothing in it
            // is recorded apart.
            let is_package = matches!(had, Had::Package(_));
            let apart = (!recorded || is_package) && self.under(&inside).next().is_some();
            let tree = |entry: Option<(Mode, Id)>| {
                entry
                    .filter(|(mode, _)| *mode == Mode::Dir)
                    .map(|(_, id)| id)
            };
            let is = match had {
                Had::At(mode, id) => Some((mode, id)),
                Had::Absent => None,
                Had::Test => {
                    self.report.test_files.add(&path);
                    if want.is_some() {
                        self.report.differing.add(&path);
                    }
                    continue;
                }
                Had::Package(id) => {
                    match want {
                        // It is the commit's when nothing is installed in it, on either side.
                        Some((Mode::Dir, tracked)) if tracked == id && !apart => {
                            self.all_match(id)?;
                        }
                        // Its files are the commit's, and what is more is a folder as any other that nothing is tracked in.
                        Some((Mode::Dir, tracked))
                            if tracked == id && self.has_folders(&inside) =>
                        {
                            self.all_match(id)?;
                        }
                        Some(_) => self.report.folders.add(&path),
                        // Each has been counted by its level.
                        None => {
                            self.report.untracked.add(&path);
                            let content = self.content;
                            let one = content.named.get(&path);
                            let one = one.or_else(|| content.unasked.get(&path));
                            let one = one.or_else(|| content.unconfirmed.get(&path));
                            if let Some(one) = one {
                                self.to_prove.push((path.clone(), one.clone()));
                            }
                        }
                    }
                    if apart {
                        self.folder(None, None, &inside)?;
                    }
                    continue;
                }
            };
            if apart {
                if want.is_some() && tree(want).is_none() {
                    self.report.differing.add(&path);
                }
                self.folder(tree(want), tree(is), &inside)?;
                continue;
            }
            match (want, is) {
                (None, None) => {}
                (None, Some((mode, _))) => {
                    self.report.untracked.add(&path);
                    // Let through with nothing to vouch for it, and named; nothing else is. Among commands neither is that.
                    let folder =
                        String::from_utf8_lossy(prefix.strip_suffix(b"/").unwrap_or(prefix));
                    let is_let = self.content.tolerated.contains(&path)
                        || is_own_list(self.managers, &path, mode);
                    if is_let && !self.managers.is_commands(&folder) {
                        self.report.excepted.add(&path);
                    } else if !self.is_linked(&path, mode) {
                        let top = path.split(|b| *b == b'/').next().unwrap_or(&path);
                        *self.unknown.entry(top.to_vec()).or_default() += 1;
                        self.kept.extend(place_of(self.managers, &path));
                    }
                }
                (Some((Mode::Submodule, _)), _) => self.report.submodules.add(&path),
                (Some((Mode::Dir, id)), None) => self.each(id, &inside, false)?,
                (Some(_), None) => self.report.missing.add(&path),
                // A folder that stands for test files can have the hash of a tracked one, and they are not its files.
                (Some((Mode::Dir, a)), Some((Mode::Dir, b)))
                    if a == b && !(recorded && self.is_over_tests(&path)) =>
                {
                    self.all_match(a)?
                }
                (Some((Mode::Dir, _)), Some((Mode::Dir, _))) if recorded => {
                    self.report.folders.add(&path);
                }
                (Some((Mode::Dir, a)), Some((Mode::Dir, b))) => {
                    self.folder(Some(a), Some(b), &inside)?;
                }
                (Some(want), Some(is)) if want == is => self.report.matched += 1,
                // A folder where the commit has a file, or the other way round, differs as one path.
                (Some(_), Some(_)) => self.report.differing.add(&path),
            }
        }
        Ok(())
    }

    fn read(&mut self, tree: Id) -> Result<Vec<TreeEntry>, NoCommit> {
        let entries = self.repo.tree_within(tree, (self.left, usize::MAX))?;
        self.left = self
            .left
            .checked_sub(entries.len())
            .ok_or(NoCommit::Unreadable)?;
        Ok(entries)
    }

    /// Whether `path` is a link the run took for one to a workspace: [`Compare::links`] judges each of these.
    fn is_linked(&self, path: &[u8], mode: Mode) -> bool {
        mode == Mode::Link && self.linked.contains(path)
    }

    /// How many of the links of `packages`, but for those in a folder that is one member, are not known to lead to a folder
    /// the commit tracks: the target is not the
    /// one the list of files has, nor, without a member, the one in the tree `base` of the run's own commit; or it was recorded apart, or it is
    /// not in the tree `target`.
    fn links(
        &mut self,
        target: Id,
        base: Option<Id>,
        packages: &PackagesFound,
    ) -> Result<u64, NoCommit> {
        let mut known = 0;
        for link in packages.linked_list.iter().flatten() {
            let written = object("blob", link.target.as_bytes()).ok();
            // One in a folder that is one member is counted with that folder.
            let folder = split(&link.path).0;
            let mut above = folder
                .match_indices('/')
                .map(|(at, _)| at)
                .chain([folder.len()]);
            let is_dir = |had: &Had| matches!(had, Had::At(Mode::Dir, _));
            if above.any(|end| {
                self.content
                    .at
                    .get(&folder.as_bytes()[..end])
                    .is_some_and(is_dir)
            }) {
                known += 1;
                continue;
            }
            let had = match (self.content.at.get(link.path.as_bytes()), self.content.root) {
                (Some(had), _) => Some(*had),
                // The one hash of all that ran is that of another tree, which may not be there to read: it differs already.
                (None, Some(root)) if root != target => written.map(|id| Had::At(Mode::Link, id)),
                // One with no member of its own is as in the commit it ran at.
                (None, root) => match root.or(base) {
                    Some(tree) => self.at(tree, &link.path)?,
                    None => None,
                }
                .map(|(mode, id)| Had::At(mode, id)),
            };
            let is_it = written.is_some_and(|id| had == Some(Had::At(Mode::Link, id)));
            let Some(to) = led_to(&link.path, &link.target).filter(|_| is_it) else {
                continue;
            };
            let mut ends = to.match_indices('/').map(|(at, _)| at).chain([to.len()]);
            let apart = ends.any(|end| self.content.at.contains_key(&to.as_bytes()[..end]));
            if !apart && !to.is_empty() && self.is_folder(target, &to)? {
                known += 1;
            }
        }
        // One the list has no room for is a path like any other.
        let listed = packages.linked_list.as_ref().map_or(0, Vec::len);
        Ok((listed as u64).saturating_sub(known))
    }

    /// Whether `path` is a folder in the tree `tree`.
    fn is_folder(&mut self, tree: Id, path: &str) -> Result<bool, NoCommit> {
        let at = self.at(tree, path)?;
        Ok(at.is_some_and(|(mode, _)| mode == Mode::Dir))
    }

    /// What the tree `tree` has at `path`; `None` when it has nothing there.
    fn at(&mut self, tree: Id, path: &str) -> Result<Option<(Mode, Id)>, NoCommit> {
        let mut at = (Mode::Dir, tree);
        for step in path.split('/') {
            if at.0 != Mode::Dir {
                return Ok(None);
            }
            let below = self.read(at.1)?.into_iter();
            let mut below = below.filter(|e| e.name == step.as_bytes());
            let Some(below) = below.next() else {
                return Ok(None);
            };
            at = (below.mode, below.id);
        }
        Ok(Some(at))
    }

    /// Whether the folder at `path` is where test files of this run are, or above that.
    fn is_over_tests(&self, path: &[u8]) -> bool {
        self.has_tests && std::str::from_utf8(path).is_ok_and(near_tests)
    }

    /// Whether all that was recorded apart below `prefix` is folders, each as one.
    fn has_folders(&self, prefix: &[u8]) -> bool {
        let is_folder = |path| matches!(self.content.at.get(path), Some(Had::At(Mode::Dir, _)));
        self.under(prefix).all(is_folder)
    }

    /// Whether the run started from a commit and had at `path` the regular file that the tree `target` has there, by its hash. `base` is the
    /// tree of the run's own commit. Of a file in a folder that is one member only that is known, so the whole folder has to be the one in
    /// `target`.
    fn is_commits(&mut self, target: Id, base: Option<Id>, path: &[u8]) -> Result<bool, NoCommit> {
        let (Some(base), Ok(path)) = (base, std::str::from_utf8(path)) else {
            return Ok(false);
        };
        let Some((Mode::File { .. }, want)) = self.at(target, path)? else {
            return Ok(false);
        };
        for (end, _) in path.match_indices('/') {
            let folder = &path[..end];
            let Some(had) = self.content.at.get(folder.as_bytes()).copied() else {
                continue;
            };
            return Ok(match had {
                Had::At(Mode::Dir, id) => self.at(target, folder)? == Some((Mode::Dir, id)),
                _ => false,
            });
        }
        let had = match self.content.at.get(path.as_bytes()) {
            Some(Had::At(mode, id)) => Some((*mode, *id)),
            Some(_) => None,
            None => self.at(base, path)?,
        };
        Ok(matches!(had, Some((Mode::File { .. }, id)) if id == want))
    }

    /// The paths recorded apart that start with `prefix`.
    fn under<'b>(&'b self, prefix: &'b [u8]) -> impl Iterator<Item = &'b Vec<u8>> {
        self.content
            .at
            .range(prefix.to_vec()..)
            .map(|(path, _)| path)
            .take_while(move |path| path.starts_with(prefix))
    }

    /// Counts the files of `tree` as matched.
    fn all_match(&mut self, tree: Id) -> Result<(), NoCommit> {
        self.each(tree, b"", true)
    }

    /// Counts every file of `tree`, which is at `prefix`, as matched or adds it as missing. A submodule in it is a
    /// folder that cannot be compared.
    fn each(&mut self, tree: Id, prefix: &[u8], matched: bool) -> Result<(), NoCommit> {
        within(prefix)?;
        for entry in self.read(tree)? {
            self.repo.in_time()?;
            within(&entry.name)?;
            let path = [prefix, &entry.name].concat();
            match entry.mode {
                Mode::Dir => self.each(entry.id, &[&path[..], b"/"].concat(), matched)?,
                Mode::Submodule => self.report.submodules.add(&path),
                _ if matched => self.report.matched += 1,
                _ => self.report.missing.add(&path),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
