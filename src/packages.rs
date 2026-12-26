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
mod commit;
pub(crate) mod compare;
pub(crate) mod npm;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use serde::Deserialize;

use crate::stage::tree::{Entries, Id, Kind, in_git, split};
use crate::state::{Incomplete, PackageDoubt, PackageLinked};
use address::Address;
use archive::{Archive, Wants};
use cache::Files;
use compare::Installed;

/// Every package manager that is known. This is the one place that names them all.
static ALL: &[&dyn Adapter] = &[&npm::NPM];

const MAX_THREADS: usize = 8;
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

/// The hash of an archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hash {
    Sha512([u8; 64]),
    Sha256([u8; 32]),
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
    /// The outermost folders that hold packages.
    fn tops(&self, look: &Look) -> Vec<String>;
    /// What is known of the packages in them. `look` has nothing that is in the folder of another adapter's.
    fn project<'a>(&'a self, look: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete>;
    /// What it needs of an archive.
    fn wants(&self) -> Wants;
    /// What the tool makes of an archive as it installs it, in each way it can. A package is as its archive when it is one of these to the last
    /// file, and else its differences are those from the nearest, the first of them where two are as near. Asked only of an archive that has
    /// the hash it was to have.
    fn layouts(&self, archive: &Archive) -> Vec<Layout>;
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
    /// The lockfile that names the package: the one that governs its folder, when it has the hash of an archive for this package, read as the tool reads
    /// it, and no other lockfile says otherwise. It is told from lockfiles alone. What the tool would install by them today, with the settings, the hooks and the
    /// manifests of the project, is not looked at.
    pub lock: Option<Lock>,
}

/// What a lockfile says of the package at a folder: which one it is, and which archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lock {
    /// The path of the lockfile, which governs the folder: the nearest one above the outermost folder that holds the package.
    pub path: String,
    pub package: Package,
    /// The hash it has for the archive. An entry that has none, or one of a kind that is not read, names nothing.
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
    /// The tree of the commit `name`, whose object is at `object`, as git keeps one by itself.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Swift's packages are folders of a commit")
    )]
    Commit {
        package: Package,
        object: Place,
        name: Id,
    },
}

/// A file the engine opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    /// In the stage, and in what the adapter sees of it.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Swift keeps its commits in the project")
    )]
    Stage(String),
    /// Below the nth of [`Adapter::caches`].
    Cache(usize, String),
}

/// The files the tool makes of an archive, by path.
#[derive(Debug, Clone)]
pub(crate) struct Layout(pub BTreeMap<String, archive::File>);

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
    /// Where its word on a package is.
    fn word_at(&self, package: &Package) -> Address;
    /// Where the archive is.
    fn archive_at(&self, package: &Package) -> Address;
    /// What it signs of a version, for the archive with the hash `hash`: all of `package` and of `hash` is in it, or a signature over another
    /// counts for this one.
    fn message(&self, package: &Package, hash: &Hash) -> String;
    /// Its word on `package`, of the answer; `None` when the answer has none, or is about another.
    fn word(&self, package: &Package, answer: &str) -> Option<Word>;
    /// Its word as a cache has it. It counts only by a signature.
    fn cached_word(&self, caches: &Files, package: &Package) -> Option<Word>;
    /// Where a cache has the archive with the hash `hash`, if it does.
    fn cached_archive(&self, hash: &Hash) -> Option<Place>;
    /// The hash of the archive a cache has for `package`, which can be another than the published one.
    fn cached_as(&self, caches: &Files, package: &Package) -> Option<Hash>;
}

/// What a host says of a version.
#[derive(Debug, Clone)]
pub(crate) struct Word {
    /// The hash of the archive; for one of a kind that is not known here, what is signed of it, which proves nothing and tells a signature
    /// that does not hold.
    pub reference: Result<Hash, String>,
    /// `None` when it signed nothing.
    pub signed: Option<Signed>,
    /// Whether the host has withdrawn the version. It is still what was published.
    #[expect(dead_code, reason = "npm says it of none, crates.io does")]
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

    /// Its caches on this machine.
    pub(crate) fn files(&self) -> Files<'_> {
        Files(&self.caches)
    }

    /// The file at `place` in one of its caches, of at most `most` bytes; `None` for one that is in the stage.
    pub(crate) fn cached(&self, place: &Place, most: u64) -> Option<impl Read + use<>> {
        match place {
            Place::Stage(_) => None,
            Place::Cache(nth, path) => self.files().reader(*nth, path, most),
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

    /// The outermost folder with packages that `path` is below.
    pub(crate) fn top_of<'a>(&self, path: &'a str) -> Option<&'a str> {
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

/// The entries of `stage` that the engine takes in, but for those in the folders `others`. This is the one place that leaves any out:
/// git's own, and those of another adapter's.
fn seen<'a>(stage: &Stage<'a>, others: &BTreeSet<String>) -> Seen<'a> {
    let entries = stage.entries.iter();
    let entries = entries.filter(|(path, _)| is_seen(path, others));
    entries.map(|(path, e)| (path.as_str(), e.kind)).collect()
}

fn is_seen(path: &str, others: &BTreeSet<String>) -> bool {
    !in_git(path) && (others.is_empty() || !up_from(path).any(|up| others.contains(up)))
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

/// `name` as a disk that ignores case has it: a Mac's opens `package-lock.json` for one with a Kelvin sign or a long s in it too.
pub(crate) fn folded(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// What an adapter sees of a stage and of the user's caches: names, and the text of files within a bound.
pub(crate) struct Look<'a> {
    stage: &'a Stage<'a>,
    entries: &'a Seen<'a>,
    lockfiles: &'a Lockfiles<'a>,
    /// The folders of other adapters.
    others: &'a BTreeSet<String>,
    manager: &'a Manager,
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

    /// The lockfiles of this kind that are in `folder`, empty for the root: whatever has the name of one, in any case.
    pub(crate) fn lockfiles_in(&self, folder: &str, kind: &str) -> impl Iterator<Item = &'a str> {
        let all = self.lockfiles.get(folder).into_iter().flatten();
        all.filter(move |(of, _)| *of == kind)
            .map(|(_, path)| *path)
    }

    /// The text of the target of the link at `path`.
    pub(crate) fn target(&self, path: &str) -> Option<String> {
        (self.stage.target)(path).filter(|_| is_seen(path, self.others))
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
        self.manager.files()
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
            return Some(Box::new(self.manager.cached(place, most)?));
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

/// The outermost folders of the packages of each of `managers`, in their order. A package belongs to the outermost one that holds it, so
/// one that is in another is none, and one that two name is the first's.
fn tops(
    stage: &Stage,
    managers: &Managers,
    late: &(dyn Fn() -> bool + Sync),
) -> Vec<BTreeSet<String>> {
    let others = BTreeSet::new();
    let entries = seen(stage, &others);
    let lockfiles = Lockfiles::new();
    let mut named: Vec<(String, usize)> = Vec::new();
    for (n, manager) in managers.iter().enumerate() {
        let look = Look {
            stage,
            entries: &entries,
            lockfiles: &lockfiles,
            others: &others,
            manager,
            late,
        };
        let own = manager.adapter.tops(&look).into_iter();
        // One of the stage.
        let own = own.filter(|top| look.kind(top) == Some(Kind::Dir));
        named.extend(own.map(|top| (top, n)));
    }
    // A folder comes before those in it.
    named.sort_unstable();
    let mut taken: HashSet<String> = HashSet::new();
    let mut tops = vec![BTreeSet::new(); managers.0.len()];
    for (top, n) in named {
        if !up_from(&top).any(|up| taken.contains(up)) {
            taken.insert(top.clone());
            tops[n].insert(top);
        }
    }
    tops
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
    let tops = tops(stage, managers, late);
    let each = managers.iter().zip(&tops).enumerate();
    each.map(|(n, (manager, own))| {
        let others = tops.iter().enumerate().filter(|(other, _)| *other != n);
        let others = others.flat_map(|(_, tops)| tops.iter().cloned()).collect();
        inspect_one(stage, manager, own, &others, late, cancelled)
    })
    .collect()
}

/// The packages of one of the managers, whose folders are `tops`; those of the other ones are `others`.
fn inspect_one(
    stage: &Stage,
    manager: &Manager,
    tops: &BTreeSet<String>,
    others: &BTreeSet<String>,
    late: &(dyn Fn() -> bool + Sync),
    cancelled: &dyn Fn() -> bool,
) -> Result<Found, Incomplete> {
    let stop = AtomicBool::new(false);
    let late = &|| late() || stop.load(Ordering::Relaxed);
    let entries = &seen(stage, others);
    let look = &Look {
        stage,
        entries,
        lockfiles: &lockfiles(entries, manager.adapter),
        others,
        manager,
        late,
    };
    let project = &*manager.adapter.project(look)?;
    let nested = project.nested();
    let packages = folders_of(project.packages(), nested, look, tops);
    let beside = project.beside(&packages, &|| late() || cancelled())?;
    let Beside {
        loose,
        linked,
        placed,
    } = checked(beside, look, tops, &packages, nested);
    let below = |path: &str| up_from(path).any(|up| tops.contains(up));
    let holds = look.entries().filter(|(path, kind)| {
        *kind == Kind::Dir && !packages.contains(*path) && below(path) && project.holds(path)
    });
    let found = Found {
        manager: manager.adapter.name(),
        manifest: manager.adapter.manifest(),
        nested,
        tops: tops.clone(),
        holds: holds.map(|(path, _)| path.to_owned()).collect(),
        packages: BTreeMap::new(),
        loose,
        linked,
        placed,
        settings: project.settings(),
    };
    let folders = contents_of(look, &packages, nested);
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = threads.min(MAX_THREADS).min(folders.len());
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some((folder, files)) = folders.get(next.fetch_add(1, Ordering::Relaxed)) {
            if late() {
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
        packages.map(|packages| Found { packages, ..found })
    })
}

/// What of `beside` can be so. What is taken for the tool's own work has no member of its own, so it is a file or a link below one of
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
        .retain(|path| is_file(path) && is_beside(path));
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
