// SPDX-License-Identifier: Apache-2.0
//! The installed packages, each compared with what was published: the part that is the same for every package manager.
//!
//! The project says what a folder is: its lockfile and the package's own manifest. Neither is believed. An [`Adapter`] says where the
//! packages of its manager are, what each is to be compared with and what the manager makes of an archive as it installs it. It opens no
//! file and gives no answer: what it names is looked at again here, opened here and compared in [`compare`]. Nothing is
//! downloaded and nothing is written.

pub(crate) mod address;
pub(crate) mod archive;
pub(crate) mod cache;
pub(crate) mod cargo;
mod commit;
pub(crate) mod compare;
mod left_out;
pub(crate) mod npm;
pub(crate) mod swift;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::ops::Bound;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::repo::Repos;
use crate::stage::tree::{Entries, Id, Kind, in_git, split};
use crate::state::{Incomplete, PackageAltered, PackageDoubt, PackageLinked};
use address::Address;
use archive::{Archive, Wants};
use cache::Files;
use compare::Installed;
#[cfg(test)]
pub(crate) use left_out::MASK_OPTIONS as OWN_MASK_OPTIONS;
pub(crate) use left_out::left_out;

/// Every package manager that is known. This is the one place that names them all.
static ALL: &[&dyn Adapter] = &[&npm::NPM, &cargo::CARGO, &swift::SWIFT];

const MAX_THREADS: usize = 8;
/// How long the reading of the repositories in the caches may take for one run. What the whole reading of a stage may take is less as a rule.
const READING: Duration = Duration::from_secs(30);
/// The files that are let through wherever they are, by their exact name and their first bytes: they do not alter a
/// package, nor leave a run unconfirmed. The bytes are there because the name proves nothing: a loader that requires
/// all there is in a folder runs a `.DS_Store` that holds text as code. Each has a member of its own, so its content is
/// recorded all the same. This is the one place that says which.
const TOLERATED: &[(&str, &[u8])] = &[
    // What Finder leaves in every folder it shows. With these bytes Node and Python refuse it; `zsh`, and the
    // `sh` of Alpine and Debian, go on to its next line.
    (".DS_Store", b"\0\0\0\x01Bud1"),
];
/// The most bytes [`is_tolerated`] looks at.
pub(crate) const MAX_MAGIC: usize = 8;

/// Whether the regular file at `path`, which starts with `first`, is one of them. One that is executable is not.
pub(crate) fn is_tolerated(
    path: &str,
    kind: Kind,
    first: impl FnOnce() -> Option<Vec<u8>>,
) -> bool {
    let known = TOLERATED.iter().find(|(name, _)| *name == split(path).1);
    kind == Kind::File { exec: false }
        && known.is_some_and(|(_, magic)| first().is_some_and(|first| first.starts_with(magic)))
}

/// What a package is told by: the hash of its archive, or the name of the commit whose folder it is. One of a kind is never one of another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hash {
    Sha512([u8; 64]),
    Sha256([u8; 32]),
    Commit(Id),
}

/// The name and the version a package's manifest declares.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Package {
    pub name: String,
    pub version: String,
}

impl std::fmt::Display for Package {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}@{}", self.name, self.version)
    }
}

/// A package manager, as far as it is not like the others. It claims, and the engine compares: nothing here says that a package is as
/// published. Every path, name and address it gives is looked at again.
pub(crate) trait Adapter: Sync {
    /// Its name as a type of Package URL: the members, the record and the answers go by it. No two have one, and it is a
    /// [short word](crate::state::is_short_word), or no record with it is read.
    fn name(&self) -> &'static str;
    /// The file of a package that a member names it by.
    fn manifest(&self) -> &'static str;
    /// The folders of the user's caches it asks for files of, by its own order; `None` for one that is not known.
    fn caches(&self) -> Vec<Option<PathBuf>>;
    /// Whether this can be the name and the version of a package: what is not is never put in an address or a sentence.
    fn is_package(&self, package: &Package) -> bool;
    /// The outermost folders that hold packages. Another adapter can have the same ones: only a package is of one adapter alone. An error when a lockfile is
    /// past a bound, where it takes one to know them: with no folder in its place nobody would be told of what is in them.
    fn tops(&self, look: &Look) -> Result<Vec<String>, Incomplete>;
    /// What is known of the packages in them. `look` has nothing that is in a package of another adapter's. It can be read twice, the first time with
    /// what is in those too. An error when a lockfile above one of the folders that hold packages is past a bound ([`Look::lockfile`]).
    fn project<'a>(&'a self, look: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete>;
    /// What it needs of an archive.
    fn wants(&self) -> Wants;
    /// What the tool makes of an archive as it installs it, in each way it can. A package is as its archive when it is one of these to the last
    /// file, and else its differences are those from the nearest, the first of them where two are as near. Asked only of an archive that has
    /// the hash it was to have, and more than once. Each is made when it is asked for: one can have as many files as an archive, and there can be
    /// many.
    fn layouts<'a>(&'a self, archive: &'a Archive) -> Layouts<'a>;
    /// Whether the file at `path` is a list the tool keeps for itself, let through and named.
    fn is_own_list(&self, _path: &str, _kind: Kind) -> bool {
        false
    }
    /// Whether `folder` is one where whatever is there can be run by its name: nothing is let through in it.
    fn is_commands(&self, _folder: &str) -> bool {
        false
    }
    /// The kind of lockfile that a file with this name is, in any case and whether it is read here or not; `None` for one that is none. One alone of
    /// each kind governs a folder, so another one beside that, or nearer to a package, takes its word away. Compare the name as
    /// [`folded`] gives it.
    fn lockfile(&self, _name: &str) -> Option<&'static str> {
        None
    }
    /// Whether its lockfiles name the commit whose folder a package is, and not an archive: a package that one of them vouches for is then
    /// `git-commit`, and else `locked`. A [`Lock`] with a hash of the other kind names nothing.
    fn locks_commits(&self) -> bool {
        false
    }
    /// The one file of a package that is taken from another as it is installed.
    fn swap(&self) -> Option<&'static Swap> {
        None
    }
    /// Why its host may not be asked about the package at `folder`, when that is the project's own setting: `settings` are those the record has
    /// ([`Project::settings`]). For a sentence, after `since`.
    fn unasked_since(&self, _settings: &[String], _folder: &str) -> Option<&'static str> {
        None
    }
    /// Who can be asked about its packages, whether it signs them or not.
    fn host(&self) -> Option<&dyn Host> {
        None
    }
    /// What the tool leaves with the packages that a build does not need; `None` when there is no such thing.
    fn unneeded(&self) -> Option<&dyn Unneeded> {
        None
    }
}

/// What a tool leaves with its packages that a build does not need. A stage is made without it, and it stays in the project.
pub(crate) trait Unneeded: Sync {
    /// The folder of packages that such a folder at `path` would go with, there or not: one of [`Adapter::tops`], or in one. `None` when that is no place for
    /// one. By the path alone: what a mask removed there is counted by this.
    fn top_of(&self, path: &str) -> Option<String>;
    /// The folders that are not needed in and beside `top`, one of [`Adapter::tops`] that is in no other: only those that go with a package which its lockfile
    /// names, by few masks, whatever the number of the packages: each is held against every path of the stage. `look` is of the project itself, before a
    /// stage is made: it has the text of files and no target of a link, and no cache. What is neither a file nor a folder is a link in it.
    fn of(&self, look: &Look, top: &str) -> Vec<Mask>;
}

/// Folders that are left out of a stage by one glob, and none where that glob takes anything else than these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mask {
    /// The folder that they are below, to the letter; empty for the project.
    pub above: String,
    /// The rest of their paths, as a glob: `*` is any one step.
    pub below: &'static str,
    /// Each folder that is meant. It can name one that is not there.
    pub folders: Vec<String>,
}

/// What an adapter knows of the packages of one project.
pub(crate) trait Project: Sync {
    /// The folders of the packages. One in another counts only in the folder [`Project::nested`] of that one.
    fn packages(&self) -> Vec<String>;
    /// Whether the folder at `path` holds packages and is none.
    fn holds(&self, path: &str) -> bool;
    /// The name of the folder in a package that holds others. It is not of the package's own files.
    fn nested(&self) -> Option<&'static str> {
        None
    }
    /// The name the package at `folder` has by its path.
    fn named<'b>(&self, _folder: &'b str) -> Option<&'b str> {
        None
    }
    /// What is beside `packages`. An error when `late()`.
    fn beside(
        &self,
        packages: &BTreeSet<String>,
        late: &dyn Fn() -> bool,
    ) -> Result<Beside, Incomplete>;
    /// The settings of the project by which the tool can have been given another archive than the published one:
    /// [short words](crate::state::is_short_word), never a value, and at most [eight](crate::state::MAX_WORDS), or no record with them is read.
    fn settings(&self) -> Vec<&'static str> {
        Vec::new()
    }
    /// What the project and the caches say of the package at `folder`. A claim, whatever it says.
    fn claim(&self, folder: &str) -> Claim;
}

/// What is said of a package.
#[derive(Debug)]
pub(crate) struct Claim {
    /// What its manifest says it is.
    pub declared: Option<Package>,
    /// What the lockfile says it is.
    pub lockfile: Option<Package>,
    /// The package as its host may be asked about it, or why it may not: the evidence that the package manager of this machine asked
    /// that host for it before is read here, as the run starts. It holds for one that is as its `reference` too, which is asked about only
    /// when it is this package.
    pub ask: Result<Package, NotAsked>,
    /// The same, by evidence that is of the archive in `reference`: it takes the place of `ask` for a package that was compared with that one, and
    /// says nothing of any other.
    pub ask_as_reference: Option<Package>,
    /// Whether the lockfile has `lockfile` at the address its host has that package at. It is told of a package that its host may not be asked about,
    /// and only against it: what the host is known to have signed by that name is then what was to be here.
    pub at_host: bool,
    /// What does not agree about who it is.
    pub doubts: Vec<PackageDoubt>,
    /// What to compare it with, when that is at hand.
    pub reference: Option<Reference>,
    /// Whether a cache has it that the host gave `reference` under the package's name. Only then has one that is as its reference the
    /// host's name in the record, when the host may be asked about it too.
    pub from_host: bool,
    /// The lockfile that names the package: the one that governs its folder, when it has the hash of an archive or a commit for this package, read as the tool reads
    /// it, and no other lockfile says otherwise. It is told from lockfiles alone. What the tool would install by them today, with the settings, the hooks and the
    /// manifests of the project, is not looked at.
    pub lock: Option<Lock>,
}

/// What a lockfile says of the package at a folder: which one it is, and which archive or commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lock {
    /// The path of the lockfile, which governs the folder: the nearest one above the outermost folder that holds the package.
    pub path: String,
    pub package: Package,
    /// The hash it has for the archive, or the commit it names ([`Adapter::locks_commits`]). An entry that has none, or one of a kind that is not read, names nothing.
    pub hash: Hash,
}

/// Why no host is asked about a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotAsked {
    /// Nothing says that the host was asked for it before.
    NoEvidence,
    /// It is from another place, or can be.
    Elsewhere,
    /// It has no name that can be asked about.
    NoName,
}

/// What a package is compared with.
#[derive(Debug)]
pub(crate) enum Reference {
    /// The archive at `at`, when it has the hash `hash`; `integrity` is that hash as the lockfile writes it.
    Archive {
        package: Package,
        at: Place,
        hash: Hash,
        integrity: String,
    },
    /// The folder of the commit `name`, of the bare repository whose folder is at `repository`, which is in a cache.
    Commit {
        package: Package,
        repository: Place,
        name: Id,
    },
}

/// A file the engine opens, or the folder of a bare repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    /// In the stage, and in what the adapter sees of it.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "no adapter has an archive in the project")
    )]
    Stage(String),
    /// Below the nth of [`Adapter::caches`].
    Cache(usize, String),
}

/// The files the tool makes of an archive, by path.
#[derive(Debug, Clone)]
pub(crate) struct Layout(pub BTreeMap<String, archive::File>);

/// Layouts, one at a time.
pub(crate) type Layouts<'a> = Box<dyn Iterator<Item = Layout> + 'a>;

/// The one package known to put a file of another in the place of its own as it is installed. The two have the same version, and the file
/// at the same path.
#[derive(Debug)]
pub(crate) struct Swap {
    pub name: &'static str,
    pub path: &'static str,
    /// How the names of the packages it is taken from start.
    pub from: &'static str,
}

/// What is beside the packages of a project.
#[derive(Debug, Default)]
pub(crate) struct Beside {
    /// What can be loaded as a package, or in the place of one, and is no package's folder.
    pub loose: Vec<String>,
    /// The links known to be ones to a folder of the project that is a package of its own.
    pub linked: Vec<PackageLinked>,
    /// What is known to be the tool's own work beside the packages.
    pub placed: HashSet<String>,
}

/// Who can be asked about packages.
pub(crate) trait Host: Sync {
    /// The keys it signs with, by their identifier; none for a host that does not sign.
    fn keys(&self) -> &[(&str, &str)];
    /// Where its word on a package is. A cache can have the address that the tool asked, where there is more than one.
    fn word_at(&self, caches: &Files, package: &Package) -> Address;
    /// Where the archive is.
    fn archive_at(&self, package: &Package) -> Address;
    /// What it signs of a version, when it has [keys](Host::keys), for the archive with the hash `hash`: all of `package` and of `hash` is in it, or a signature over another
    /// counts for this one.
    fn message(&self, package: &Package, hash: &Hash) -> String;
    /// Its word on `package`, of the answer; `None` when the answer has none, or is about another. One answer can be about many versions, and is
    /// asked for once: this is called for each.
    fn word(&self, package: &Package, answer: &str) -> Option<Word>;
    /// Its word as a cache has it. It counts only by a signature, so a host with no [keys](Host::keys) is not asked for one.
    fn cached_word(&self, caches: &Files, package: &Package) -> Option<Word>;
    /// Where a cache has the archive of `package` with the hash `hash`, if it does. By that hash, or by the name and the version, where another can be
    /// too: what is there is hashed, and counts only when it has this hash. For a [commit](Hash::Commit), the folder of the bare repository that would
    /// have it: it is read there or not at all, and nothing is fetched.
    fn cached_archive(&self, caches: &Files, package: &Package, hash: &Hash) -> Option<Place>;
    /// The hash of the archive a cache has for `package`, which can be another than the published one; for a host of commits, the one that a cache has
    /// under the version's tag ([`Files::reference`]).
    fn cached_as(&self, caches: &Files, package: &Package) -> Option<Hash>;
}

/// What a host says of a version.
#[derive(Debug, Clone)]
pub(crate) struct Word {
    /// The hash of the archive, or the commit; for one of a kind that is not known here, what is signed of it, which proves nothing and tells a signature
    /// that does not hold. A host with no keys signs nothing of it, and any text will do.
    pub reference: Result<Hash, String>,
    /// `None` when it signed nothing.
    pub signed: Option<Signed>,
    /// Whether the host has withdrawn the version. It is still what was published, so it is told and changes no answer.
    pub withdrawn: bool,
}

/// The signatures of a host. What they are over is [`Host::message`], and not for the word to say.
#[derive(Debug, Clone)]
pub(crate) struct Signed {
    /// Each with the identifier of its key.
    pub signatures: Vec<(String, String)>,
}

/// A package manager and where its caches are.
pub(crate) struct Manager {
    adapter: &'static dyn Adapter,
    caches: Vec<Option<PathBuf>>,
}

impl Manager {
    /// What is its own way of doing things.
    pub(crate) fn adapter(&self) -> &'static dyn Adapter {
        self.adapter
    }

    /// Its caches on this machine, whose repositories are opened in `repos`.
    pub(crate) fn files<'a>(&'a self, repos: &'a Repos) -> Files<'a> {
        Files {
            caches: &self.caches,
            repos,
        }
    }
}

/// The package managers whose packages are looked for.
pub(crate) struct Managers(Vec<Manager>);

impl Managers {
    /// All there are, with the caches of this user.
    pub(crate) fn of_user() -> Managers {
        Managers::new(ALL.iter().map(|one| (*one, one.caches())))
    }

    /// These, each with its caches. Where two name one folder it is the first's.
    pub(crate) fn new(
        all: impl IntoIterator<Item = (&'static dyn Adapter, Vec<Option<PathBuf>>)>,
    ) -> Managers {
        let all = all.into_iter();
        Managers(
            all.map(|(adapter, caches)| Manager { adapter, caches })
                .collect(),
        )
    }

    /// The one with this name.
    pub(crate) fn get(&self, name: &str) -> Option<&Manager> {
        self.0.iter().find(|one| one.adapter.name() == name)
    }

    /// Each, in the order of the list.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Manager> {
        self.0.iter()
    }

    /// [`Adapter::is_own_list`], of any.
    pub(crate) fn is_own_list(&self, path: &str, kind: Kind) -> bool {
        self.iter().any(|one| one.adapter.is_own_list(path, kind))
    }

    /// [`Adapter::is_commands`], of any.
    pub(crate) fn is_commands(&self, folder: &str) -> bool {
        self.iter().any(|one| one.adapter.is_commands(folder))
    }
}

/// What is known of the packages of one manager in a stage.
#[derive(Debug, Clone, Default)]
pub(crate) struct Found {
    /// The manager's name, and the file of a package that a member names it by.
    pub manager: &'static str,
    pub manifest: &'static str,
    nested: Option<&'static str>,
    tops: BTreeSet<String>,
    /// The folders that hold packages and are none.
    pub holds: HashSet<String>,
    pub packages: BTreeMap<String, Installed>,
    /// What can be loaded as a package, or in the place of one, and is no package's folder.
    pub loose: Vec<String>,
    /// The links to a folder of the project that is a package of its own: workspaces.
    pub linked: Vec<PackageLinked>,
    /// What is known to be the tool's own work beside the packages, and is no package: links to the folder of one, and what
    /// it makes for their commands. Whatever is not here, nor a package, nor linked is a file like any other.
    pub placed: HashSet<String>,
    /// The settings by which the tool can have been given another archive than the published one.
    pub settings: Vec<&'static str>,
    /// How many of the paths that a mask removed, the user's or our own, are at a place of what a build does not need ([`Unneeded::top_of`]).
    pub left_out: u64,
}

impl Found {
    /// The folder in the package at `path` that holds others.
    pub(crate) fn nested_in(&self, path: &str) -> Option<String> {
        Some(format!("{path}/{}", self.nested?))
    }

    /// Whether `rest`, a path in a package, is of what is installed in it.
    pub(crate) fn is_nested(&self, rest: &str) -> bool {
        is_in(rest, self.nested)
    }

    /// The outermost folder with packages that `path` is below, when that is one of [`Found::placed`]: another manager can have the same folder.
    pub(crate) fn top_of<'a>(&self, path: &'a str) -> Option<&'a str> {
        let is_own = self.placed.contains(path);
        is_own.then(|| self.top_above(path)).flatten()
    }

    fn top_above<'a>(&self, path: &'a str) -> Option<&'a str> {
        above(path).find(|above| self.tops.contains(*above))
    }
}

/// The stage the packages are in.
pub(crate) struct Stage<'a> {
    pub entries: &'a Entries,
    pub ids: &'a HashMap<String, Id>,
    /// The paths a mask removed from it.
    pub masked: &'a [String],
    /// The files that are let through ([`is_tolerated`]).
    pub tolerated: &'a HashSet<String>,
    /// Opens a regular file, following no link.
    pub open: &'a (dyn Fn(&str) -> Option<File> + Sync),
    /// The text of the target of a link.
    pub target: &'a (dyn Fn(&str) -> Option<String> + Sync),
}

/// The entries of a stage by path, as an adapter sees them.
type Seen<'a> = BTreeMap<&'a str, Kind>;

/// The folders of packages, each with the place of its manager in the list. None is in one of another manager's.
type Owners = HashMap<String, Owner>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Owner {
    place: usize,
    /// The folder in the package that holds others ([`Project::nested`]). What is in that one is not in the package: no comparison of it says anything
    /// of that.
    nested: Option<&'static str>,
}

/// Whether `path`, which is `up` or below it, is of the package at `up`: its folder, or what is in it but for its folder `nested`.
fn is_in_package(path: &str, up: &str, nested: Option<&str>) -> bool {
    path.get(up.len() + 1..)
        .is_none_or(|rest| !is_in(rest, nested))
}

/// What is hidden from the manager in the place `from`: the packages of the others.
#[derive(Clone, Copy)]
struct Hidden<'a> {
    by: &'a Owners,
    from: usize,
}

/// The entries of `stage` that the engine takes in, but for those that are `hidden`. This is the one place that leaves any out:
/// git's own, and those in a package of another adapter's.
fn seen<'a>(stage: &Stage<'a>, hidden: Hidden) -> Seen<'a> {
    let entries = stage.entries.iter();
    let entries = entries.filter(|(path, _)| is_seen(path, hidden));
    entries.map(|(path, e)| (path.as_str(), e.kind)).collect()
}

fn is_seen(path: &str, hidden: Hidden) -> bool {
    let is_others = |up: &str| {
        let of = hidden.by.get(up).filter(|of| of.place != hidden.from);
        of.is_some_and(|of| is_in_package(path, up, of.nested))
    };
    !in_git(path) && (hidden.by.is_empty() || !up_from(path).any(is_others))
}

/// The lockfiles of an adapter by their folder, each with its kind ([`Adapter::lockfile`]) and its path, whatever is there.
type Lockfiles<'a> = HashMap<&'a str, Vec<(&'static str, &'a str)>>;

fn lockfiles<'a>(entries: &Seen<'a>, adapter: &dyn Adapter) -> Lockfiles<'a> {
    let mut found = Lockfiles::new();
    for path in entries.keys() {
        let (folder, name) = split(path);
        if let Some(kind) = adapter.lockfile(name) {
            found.entry(folder).or_default().push((kind, *path));
        }
    }
    found
}

pub(crate) use explosive_sandbox_core::spec::folded;

/// What an adapter sees of a stage and of the user's caches: names, and the text of files within a bound.
pub(crate) struct Look<'a> {
    stage: &'a Stage<'a>,
    entries: &'a Seen<'a>,
    lockfiles: &'a Lockfiles<'a>,
    /// The packages of other adapters.
    hidden: Hidden<'a>,
    manager: &'a Manager,
    repos: &'a Repos,
    late: &'a (dyn Fn() -> bool + Sync),
}

impl<'a> Look<'a> {
    /// Every entry, by path.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&'a str, Kind)> + use<'_, 'a> {
        self.entries.iter().map(|(path, kind)| (*path, *kind))
    }

    /// What is at `path`.
    pub(crate) fn kind(&self, path: &str) -> Option<Kind> {
        self.entries.get(path).copied()
    }

    /// The text of the regular file at `path`; `None` when there is none, when it has more than `most` bytes and when it is no text.
    pub(crate) fn text(&self, path: &str, most: u64) -> Option<String> {
        let mut bytes = Vec::new();
        let mut file = self.open(path)?.take(most.saturating_add(1));
        file.read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 <= most).then_some(())?;
        String::from_utf8(bytes).ok()
    }

    /// The text of the lockfile at `path`, taken off what is left of the bytes and the files that are read; `None` for one that is no regular file or no text.
    /// An error when it is past one of the two. What one that governs a package says is then not known, and to go on without it would tell of
    /// no contradiction: the whole reading has to fail by that.
    pub(crate) fn lockfile(
        &self,
        path: &str,
        bytes: &mut u64,
        files: &mut usize,
    ) -> Result<Option<String>, Incomplete> {
        let meta = self.open(path).and_then(|file| file.metadata().ok());
        let Some(meta) = meta.filter(|meta| meta.is_file()) else {
            return Ok(None);
        };
        let left = bytes.checked_sub(meta.len()).zip(files.checked_sub(1));
        (*bytes, *files) = left.ok_or(Incomplete::TooMany)?;
        Ok(self.text(path, meta.len()))
    }

    /// The lockfiles of this kind that are in `folder`, empty for the root: whatever has the name of one, in any case.
    pub(crate) fn lockfiles_in(&self, folder: &str, kind: &str) -> impl Iterator<Item = &'a str> {
        let all = self.lockfiles.get(folder).into_iter().flatten();
        all.filter(move |(of, _)| *of == kind)
            .map(|(_, path)| *path)
    }

    /// Every entry below `folder`.
    pub(crate) fn below(&self, folder: &str) -> impl Iterator<Item = (&'a str, Kind)> + use<'a> {
        let below = format!("{folder}/");
        let from = (Bound::Included(&below[..]), Bound::Unbounded);
        let all = self.entries.range::<str, _>(from);
        let all = all.map(|(path, kind)| (*path, *kind));
        all.take_while(move |(path, _)| path.starts_with(&below))
    }

    /// Whether at `path` is a folder with nothing in it, by the whole stage: what is hidden here, as another manager's package, is something too.
    pub(crate) fn is_empty_folder(&self, path: &str) -> bool {
        let below = format!("{path}/");
        let from = (Bound::Included(&below[..]), Bound::Unbounded);
        let next = self.stage.entries.range::<str, _>(from).next();
        self.kind(path) == Some(Kind::Dir)
            && !next.is_some_and(|(next, _)| next.starts_with(&below))
    }

    /// The text of the target of the link at `path`.
    pub(crate) fn target(&self, path: &str) -> Option<String> {
        (self.stage.target)(path).filter(|_| is_seen(path, self.hidden))
    }

    /// Whether the file at `path` is one that is let through wherever it is.
    pub(crate) fn is_tolerated(&self, path: &str) -> bool {
        self.stage.tolerated.contains(path)
    }

    /// The paths a mask removed.
    pub(crate) fn masked(&self) -> &[String] {
        self.stage.masked
    }

    /// The adapter's caches.
    pub(crate) fn files(&self) -> Files<'_> {
        self.manager.files(self.repos)
    }

    /// Whether the time is out: what is found then is thrown away.
    pub(crate) fn is_late(&self) -> bool {
        (self.late)()
    }

    fn open(&self, path: &str) -> Option<File> {
        // An entry is plain, and none is too long: the stage is walked step by step.
        let is_there = self.entries.contains_key(path);
        is_there.then(|| (self.stage.open)(path)).flatten()
    }

    /// The file at `place`, of at most `most` bytes.
    fn at(&self, place: &Place, most: u64) -> Option<Box<dyn Read>> {
        let Place::Stage(path) = place else {
            return Some(Box::new(self.files().cached(place, most)?));
        };
        let file = self.open(path)?;
        let fits = file.metadata().ok()?.len() <= most;
        fits.then(|| Box::new(file.take(most)) as Box<dyn Read>)
    }
}

/// `path` and the folders above it, from the inside out.
fn up_from(path: &str) -> impl Iterator<Item = &str> {
    std::iter::once(path).chain(above(path))
}

/// The folders above `path`, from the inside out, without the root.
pub(crate) fn above(path: &str) -> impl Iterator<Item = &str> {
    path.rmatch_indices('/').map(|(end, _)| &path[..end])
}

/// Whether the first step of `rest` is `nested`.
fn is_in(rest: &str, nested: Option<&str>) -> bool {
    nested.is_some() && rest.split('/').next() == nested
}

/// The outermost folders that hold packages of the manager that `look` is of. Those of two managers can be one, or one in the other: only a
/// package is of one manager alone.
fn tops(look: &Look) -> Result<BTreeSet<String>, Incomplete> {
    let mut named = look.manager.adapter.tops(look)?;
    // One of the stage.
    named.retain(|top| look.kind(top) == Some(Kind::Dir));
    // A folder comes before those in it.
    named.sort_unstable();
    let mut tops = BTreeSet::new();
    for top in named {
        if !up_from(&top).any(|up| tops.contains(up)) {
            tops.insert(top);
        }
    }
    Ok(tops)
}

/// Those of `named` that can be folders of packages: of what is seen, below one of `tops`, and in another package only in its folder
/// `nested`.
fn folders_of(
    mut named: Vec<String>,
    nested: Option<&str>,
    look: &Look,
    tops: &BTreeSet<String>,
) -> BTreeSet<String> {
    named.sort_unstable();
    let mut packages = BTreeSet::new();
    for folder in named {
        let is_there = look.kind(&folder) == Some(Kind::Dir)
            && above(&folder).any(|above| tops.contains(above));
        let outer = above(&folder).find(|above| packages.contains(*above));
        let is_apart = outer.is_none_or(|outer| {
            let rest = &folder[outer.len() + 1..];
            rest.contains('/') && is_in(rest, nested)
        });
        if is_there && is_apart {
            packages.insert(folder);
        }
    }
    packages
}

/// The files of each of `packages` by path in the stage and in the package, without those of what is installed in it.
fn contents_of<'a>(
    look: &Look<'a>,
    packages: &'a BTreeSet<String>,
    nested: Option<&str>,
) -> Vec<(&'a str, Vec<(&'a str, &'a str)>)> {
    let mut places: HashMap<&str, usize> = HashMap::new();
    let mut contents: Vec<(&str, Vec<_>)> = Vec::new();
    for package in packages {
        places.insert(package, contents.len());
        contents.push((package, Vec::new()));
    }
    for (path, _) in look.entries() {
        if places.is_empty() || places.contains_key(path) {
            continue;
        }
        let Some(n) = above(path).find_map(|above| places.get(above)) else {
            continue;
        };
        let (package, files) = &mut contents[*n];
        let rest = &path[package.len() + 1..];
        if !is_in(rest, nested) {
            files.push((path, rest));
        }
    }
    contents
}

/// Every package of `stage`, compared with what is at hand of the published one, and what is beside them, for each of `managers` in their
/// order. A list that depended on the time would tell the same files apart, so it is an error when `late()`, and when `cancelled()`.
pub(crate) fn inspect(
    stage: &Stage,
    managers: &Managers,
    late: &(dyn Fn() -> bool + Sync),
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<Found>, Incomplete> {
    let repos = &Repos::until(Instant::now() + READING);
    let mut owners = Owners::new();
    let mut folders: Vec<Folders> = {
        let whole = Whole::of(stage, managers, &owners, repos, late);
        whole
            .looks()
            .iter()
            .map(|look| tops(look).map(Folders::Tops))
            .collect::<Result<_, _>>()?
    };
    let has_tops = |folders: &Folders| matches!(folders, Folders::Tops(tops) if !tops.is_empty());
    let mut order: Vec<usize> = (0..folders.len()).collect();
    match folders.iter().filter(|one| has_tops(one)).count() {
        // What is in the packages of the one is hidden from the others, which have none.
        0 | 1 => order.sort_by_key(|n| !has_tops(&folders[*n])),
        _ => (owners, folders) = settled(stage, managers, folders, repos, late, cancelled)?,
    }
    let mut found: Vec<Option<Found>> = managers.iter().map(|_| None).collect();
    for n in order {
        let own = std::mem::replace(&mut folders[n], Folders::Tops(BTreeSet::new()));
        let hidden = Hidden {
            by: &owners,
            from: n,
        };
        let one = inspect_one(stage, &managers.0[n], own, hidden, repos, late, cancelled)?;
        let owner = Owner {
            place: n,
            nested: one.nested,
        };
        owners.extend(one.packages.keys().map(|folder| (folder.clone(), owner)));
        found[n] = Some(one);
    }
    let mut found: Vec<Found> = found.into_iter().flatten().collect();
    tell_once(&mut found);
    Ok(found)
}

/// What is known of where the packages of a manager are, before they are looked at.
enum Folders {
    /// The outermost folders that hold some.
    Tops(BTreeSet<String>),
    /// All of them, where two managers have some.
    Settled(Settled),
}

#[derive(Default)]
struct Settled {
    tops: BTreeSet<String>,
    packages: BTreeSet<String>,
    holds: HashSet<String>,
    /// Those that were altered, as the manager by itself has it. That stands, also where what they were compared by is in a package of another and
    /// hidden since.
    altered: BTreeMap<String, Installed>,
}

impl Settled {
    fn of(look: &Look, project: &dyn Project, tops: BTreeSet<String>) -> Settled {
        let packages = folders_of(project.packages(), project.nested(), look, &tops);
        let below = |path: &str| up_from(path).any(|up| tops.contains(up));
        let holds = look.entries().filter(|(path, kind)| {
            *kind == Kind::Dir && !packages.contains(*path) && below(path) && project.holds(path)
        });
        Settled {
            holds: holds.map(|(path, _)| path.to_owned()).collect(),
            packages,
            tops,
            altered: BTreeMap::new(),
        }
    }
}

/// A stage as each manager sees it by itself, with nothing hidden.
struct Whole<'a> {
    stage: &'a Stage<'a>,
    managers: &'a Managers,
    owners: &'a Owners,
    entries: Seen<'a>,
    lockfiles: Vec<Lockfiles<'a>>,
    repos: &'a Repos,
    late: &'a (dyn Fn() -> bool + Sync),
}

impl<'a> Whole<'a> {
    /// `owners` has none.
    fn of(
        stage: &'a Stage<'a>,
        managers: &'a Managers,
        owners: &'a Owners,
        repos: &'a Repos,
        late: &'a (dyn Fn() -> bool + Sync),
    ) -> Whole<'a> {
        let entries = seen(
            stage,
            Hidden {
                by: owners,
                from: 0,
            },
        );
        let lockfiles = managers.iter().map(|one| lockfiles(&entries, one.adapter));
        Whole {
            stage,
            managers,
            owners,
            lockfiles: lockfiles.collect(),
            entries,
            repos,
            late,
        }
    }

    fn looks(&self) -> Vec<Look<'_>> {
        let each = self.managers.iter().zip(&self.lockfiles).enumerate();
        let look = |(from, (manager, lockfiles))| Look {
            stage: self.stage,
            entries: &self.entries,
            lockfiles,
            hidden: Hidden {
                by: self.owners,
                from,
            },
            manager,
            repos: self.repos,
            late: self.late,
        };
        each.map(look).collect()
    }
}

/// How much can come of a package, by what its manager alone has of it. The least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Known {
    Nothing,
    /// There is nothing here to compare it with, and its host may be asked about it; or all was compared but its submodules.
    ToBeAsked,
    Compared,
}

impl Known {
    fn of(one: &Installed) -> Known {
        let is_open = |one: &&PackageAltered| compare::is_by_submodules(one);
        match one.may_be_asked {
            // Nothing was compared in its submodule, so one that is altered there takes its place.
            _ if one.standing.is() != compare::Compared::Altered
                && one.altered.as_ref().filter(is_open).is_some() =>
            {
                Known::ToBeAsked
            }
            _ if one.is_compared() => Known::Compared,
            true => Known::ToBeAsked,
            false => Known::Nothing,
        }
    }
}

/// Whose each package is where more than one manager has a folder of some, whose outermost ones are `folders`: that of the outermost package it is
/// in, and of one folder that two take for a package, that of the first in the list. But a package that there is nothing to compare with is a claim of
/// the project, and one file can make it. One that nobody can be asked about is none where another manager's is in it that was compared, or that its host may be
/// asked about: what speaks against that one would go untold. One whose own host may be asked about it is none only where another's in it was altered: to give way to
/// a good one would leave what its host says of it untold. At one folder one of the two stands: the one that was compared, else the one that can be asked about.
fn settled(
    stage: &Stage,
    managers: &Managers,
    folders: Vec<Folders>,
    repos: &Repos,
    late: &(dyn Fn() -> bool + Sync),
    cancelled: &dyn Fn() -> bool,
) -> Result<(Owners, Vec<Folders>), Incomplete> {
    let stop = AtomicBool::new(false);
    let late = &|| late() || stop.load(Ordering::Relaxed);
    let nobody = Owners::new();
    let whole = Whole::of(stage, managers, &nobody, repos, late);
    let looks = whole.looks();
    let mut projects = Vec::new();
    let mut alone = Vec::new();
    for (look, folders) in looks.iter().zip(folders) {
        let tops = match folders {
            Folders::Tops(tops) => tops,
            Folders::Settled(settled) => settled.tops,
        };
        // One with no folder has no package.
        if tops.is_empty() {
            projects.push(None);
            alone.push(Settled::default());
            continue;
        }
        let project = look.manager.adapter.project(look)?;
        alone.push(Settled::of(look, &*project, tops));
        projects.push(Some(project));
        if late() || cancelled() {
            return Err(Incomplete::OutOfTime);
        }
    }
    // The managers that take each folder for a package, the first of the list first.
    let mut takers: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (n, one) in alone.iter().enumerate() {
        for folder in &one.packages {
            takers.entry(folder).or_default().push(n);
        }
    }
    let nested: Vec<_> = projects.iter().map(|one| one.as_ref()?.nested()).collect();
    // Those of another manager than `n` that `folder` is, or is below.
    let around = |folder: &'_ str, n: usize| -> Vec<(&str, usize)> {
        let ups = up_from(folder).filter_map(|up| takers.get_key_value(up));
        let each = ups.flat_map(|(up, all)| all.iter().map(|of| (*up, *of)));
        each.filter(|(_, of)| *of != n).collect()
    };
    let mut contested: Vec<BTreeSet<String>> = vec![BTreeSet::new(); alone.len()];
    for (folder, all) in &takers {
        for n in all {
            let around = around(folder, *n);
            if !around.is_empty() {
                contested[*n].insert((*folder).to_owned());
            }
            for (up, of) in around {
                contested[of].insert(up.to_owned());
            }
        }
    }
    let mut known: HashMap<(&str, usize), Known> = HashMap::new();
    let mut altered: Vec<BTreeMap<String, Installed>> = vec![BTreeMap::new(); alone.len()];
    for (n, project) in projects.iter().enumerate() {
        let Some(project) = project.as_deref().filter(|_| !contested[n].is_empty()) else {
            continue;
        };
        let mut files = contents_of(&looks[n], &alone[n].packages, project.nested());
        files.retain(|(folder, _)| contested[n].contains(*folder));
        let all = compare_all(&looks[n], project, &alone[n].tops, &files, &stop, cancelled)?;
        for (folder, _) in &files {
            known.insert((folder, n), Known::of(&all[*folder]));
        }
        altered[n] = all;
        altered[n].retain(|_, one| one.standing.is() == compare::Compared::Altered);
    }
    let mut claims: HashSet<(&str, usize)> = HashSet::new();
    for ((folder, n), own) in &known {
        // Those it is in, or that are at its folder.
        let around = around(folder, *n).into_iter();
        let around = around.filter(|(up, of)| is_in_package(folder, up, nested[*of]));
        claims.extend(around.filter(|one| match known.get(one) {
            None | Some(Known::Compared) => false,
            // Or two would give way to each other.
            Some(other) if one.0 == *folder => other < own,
            // It is held against its own host, so only what makes the run differ whatever that says takes its place.
            Some(Known::ToBeAsked) => altered[*n].contains_key(*folder),
            Some(Known::Nothing) => *own > Known::Nothing,
        }));
    }
    let mut owners = Owners::new();
    // A folder comes before those in it.
    for (folder, all) in &takers {
        let is_free = |n: usize| {
            let mut ups = above(folder).filter_map(|up| Some((up, owners.get(up)?)));
            ups.all(|(up, of)| of.place == n || !is_in_package(folder, up, of.nested))
        };
        let mut all = all.iter().copied();
        let first = all.find(|n| !claims.contains(&(*folder, *n)) && is_free(*n));
        if let Some(place) = first {
            let nested = nested[place];
            owners.insert((*folder).to_owned(), Owner { place, nested });
        }
    }
    drop(takers);
    let folders = alone.into_iter().enumerate().map(|(from, mut one)| {
        let is_in_sight = |path: &String| is_seen(path, Hidden { by: &owners, from });
        one.tops.retain(is_in_sight);
        one.packages
            .retain(|folder| owners.get(folder).is_some_and(|of| of.place == from));
        one.holds.retain(is_in_sight);
        one.altered = std::mem::take(&mut altered[from]);
        one.altered
            .retain(|folder, _| one.packages.contains(folder));
        Folders::Settled(one)
    });
    let folders = folders.collect();
    Ok((owners, folders))
}

/// Leaves what is beside the packages with one manager each: the first in the list that has a word on a path. A folder that holds packages is
/// nothing that can be loaded, whoever else says so. All of a manager's own work below one folder is one member, and one folder has one such, so where two
/// managers have some it is the first's, and the files of the other are files like any other.
fn tell_once(found: &mut [Found]) {
    let has_any = |one: &&Found| {
        !(one.packages.is_empty()
            && one.placed.is_empty()
            && one.linked.is_empty()
            && one.loose.is_empty())
    };
    if found.iter().filter(has_any).count() < 2 {
        return;
    }
    let mut met: HashSet<String> = HashSet::new();
    let mut with_work: HashSet<String> = HashSet::new();
    for n in 0..found.len() {
        let (before, rest) = found.split_at_mut(n);
        let [one, after @ ..] = rest else {
            return;
        };
        one.placed.retain(|path| !met.contains(path));
        one.linked.retain(|link| !met.contains(&link.path));
        let holds = |path: &str| {
            before
                .iter()
                .chain(&*after)
                .any(|other| other.holds.contains(path))
        };
        one.loose.retain(|path| !met.contains(path) && !holds(path));
        let tops: HashSet<String> = {
            let tops = one.placed.iter().filter_map(|path| one.top_above(path));
            tops.map(str::to_owned).collect()
        };
        let work = std::mem::take(&mut one.placed).into_iter();
        let of_others = |path: &String| {
            one.top_above(path)
                .is_some_and(|top| with_work.contains(top))
        };
        one.placed = work.filter(|path| !of_others(path)).collect();
        with_work.extend(tops);
        met.extend(one.placed.iter().cloned());
        met.extend(one.linked.iter().map(|link| link.path.clone()));
        met.extend(one.loose.iter().cloned());
    }
}

/// The packages of one of the managers, which are in `folders`; `hidden` are those of the other ones.
fn inspect_one(
    stage: &Stage,
    manager: &Manager,
    folders: Folders,
    hidden: Hidden,
    repos: &Repos,
    late: &(dyn Fn() -> bool + Sync),
    cancelled: &dyn Fn() -> bool,
) -> Result<Found, Incomplete> {
    let stop = AtomicBool::new(false);
    let late = &|| late() || stop.load(Ordering::Relaxed);
    let entries = &seen(stage, hidden);
    let look = &Look {
        stage,
        entries,
        lockfiles: &lockfiles(entries, manager.adapter),
        hidden,
        manager,
        repos,
        late,
    };
    let project = &*manager.adapter.project(look)?;
    let nested = project.nested();
    let Settled {
        tops,
        packages,
        holds,
        altered,
    } = match folders {
        Folders::Tops(tops) => Settled::of(look, project, tops),
        Folders::Settled(settled) => settled,
    };
    let beside = project.beside(&packages, &|| late() || cancelled())?;
    let Beside {
        loose,
        linked,
        placed,
    } = checked(beside, look, &tops, &packages, nested);
    let files = contents_of(look, &packages, nested);
    let mut compared = compare_all(look, project, &tops, &files, &stop, cancelled)?;
    compared.extend(altered);
    // By the place alone: the lockfile that they were left out by can be another in the stage, or not there.
    let left_out = manager.adapter.unneeded().map_or(0, |unneeded| {
        let masked: HashSet<&str> = stage.masked.iter().map(String::as_str).collect();
        // The folders that a mask took a lockfile of the manager's out of. What is a folder of packages by one alone is none in the stage.
        let removed = masked.iter().map(|path| split(path));
        let removed = removed.filter(|(_, name)| manager.adapter.lockfile(name).is_some());
        let unlocked: HashSet<&str> = removed.map(|(folder, _)| folder).collect();
        let is_top = |top: &String| {
            let is_there = look.kind(top) == Some(Kind::Dir);
            let is_removed = masked.contains(&top[..]);
            let ups = || above(top).chain([""]);
            is_there && up_from(top).any(|up| tops.contains(up))
                || (is_there || is_removed) && ups().any(|up| unlocked.contains(up))
                // With no lockfile nothing of ours is left out.
                || is_removed && ups().any(|up| look.lockfiles.contains_key(up))
        };
        let masked = stage.masked.iter();
        let tops = masked.filter_map(|path| unneeded.top_of(path));
        tops.filter(is_top).count() as u64
    });
    Ok(Found {
        manager: manager.adapter.name(),
        manifest: manager.adapter.manifest(),
        nested,
        tops,
        holds,
        packages: compared,
        loose,
        linked,
        placed,
        settings: project.settings(),
        left_out,
    })
}

/// Compares each of `folders`, which are packages with their files, over a few threads. `stop` is what [`Look::is_late`] of `look` goes by too, and is set
/// when `cancelled()` or when one fails.
fn compare_all(
    look: &Look,
    project: &dyn Project,
    tops: &BTreeSet<String>,
    folders: &[(&str, Vec<(&str, &str)>)],
    stop: &AtomicBool,
    cancelled: &dyn Fn() -> bool,
) -> Result<BTreeMap<String, Installed>, Incomplete> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = threads.min(MAX_THREADS).min(folders.len());
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some((folder, files)) = folders.get(next.fetch_add(1, Ordering::Relaxed)) {
            if look.is_late() {
                return Err(Incomplete::OutOfTime);
            }
            let one = compare::installed(look, project, tops, folder, files)?;
            done.push(((*folder).to_owned(), one));
        }
        Ok(done)
    };
    std::thread::scope(|scope| {
        let (send, receive) = channel();
        for _ in 0..threads {
            let (send, work) = (send.clone(), &work);
            scope.spawn(move || {
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
                // The receiver lives until every sender is gone.
                let _ = send.send(done.unwrap_or(Err(Incomplete::Unreadable)));
            });
        }
        drop(send);
        let mut packages = Ok(BTreeMap::new());
        loop {
            match receive.recv_timeout(Duration::from_millis(20)) {
                Ok(done) => match (&mut packages, done) {
                    (Ok(all), Ok(done)) => all.extend(done),
                    (_, Err(why)) => {
                        stop.store(true, Ordering::Relaxed);
                        packages = packages.and(Err(why));
                    }
                    _ => {}
                },
                Err(RecvTimeoutError::Timeout) => {
                    stop.fetch_or(cancelled(), Ordering::Relaxed);
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        packages
    })
}

/// What of `beside` can be so. What is taken for the tool's own work has no member of its own, so it is a file, a link or an empty folder below one of
/// `tops`, and none of a package's own; what is loose can be anywhere that is seen.
fn checked(
    mut beside: Beside,
    look: &Look,
    tops: &BTreeSet<String>,
    packages: &BTreeSet<String>,
    nested: Option<&str>,
) -> Beside {
    let is_beside = |path: &str| {
        let package = up_from(path).find(|up| packages.contains(*up));
        let is_own = package.is_some_and(|package| {
            let rest = path.get(package.len() + 1..);
            rest.is_none_or(|rest| !is_in(rest, nested))
        });
        !is_own && above(path).any(|above| tops.contains(above))
    };
    let is_file = |path: &str| look.kind(path).is_some_and(|kind| kind != Kind::Dir);
    beside
        .placed
        .retain(|path| (is_file(path) || look.is_empty_folder(path)) && is_beside(path));
    beside
        .linked
        .retain(|link| look.kind(&link.path) == Some(Kind::Link) && is_beside(&link.path));
    beside.loose.retain(|path| look.kind(path).is_some());
    beside
}

/// The path that `target`, the text of the link at `path`, leads to; `None` when it is
/// absolute or leaves the project, and when it goes up again after a name: that could be a link too, and up from where
/// it leads. No package manager writes one so.
pub(crate) fn led_to(path: &str, target: &str) -> Option<String> {
    let mut at: Vec<&str> = split(path)
        .0
        .split('/')
        .filter(|step| !step.is_empty())
        .collect();
    if target.starts_with('/') {
        return None;
    }
    let mut named = false;
    for step in target.split('/') {
        match step {
            "" | "." => {}
            ".." if named => return None,
            ".." => drop(at.pop()?),
            step => {
                named = true;
                at.push(step);
            }
        }
    }
    Some(at.join("/"))
}

/// Keeps of `items` those that fit in `left` bytes of JSON, and says whether any did not.
pub(crate) fn fit<T: serde::Serialize>(items: Vec<T>, left: &mut usize) -> (Vec<T>, bool) {
    let all = items.len();
    let mut kept = Vec::new();
    for item in items {
        let size = serde_json::to_string(&item).map_or(usize::MAX, |json| json.len() + 1);
        if let Some(rest) = left.checked_sub(size) {
            *left = rest;
            kept.push(item);
        }
    }
    let cut = kept.len() < all;
    (kept, cut)
}

#[cfg(test)]
pub(crate) mod tests;
