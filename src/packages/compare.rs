// SPDX-License-Identifier: Apache-2.0
//! Comparing a package with what it should be. [`Standing`] is made here alone: its field is private to this module, so no adapter can
//! give one.

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Read;

use super::archive::{self, Archive, MAX_ARCHIVE};
use super::cache::{Files, is_plain};
use super::commit::{Folder, Tracked};
use super::{
    Adapter, Hash, Layout, Lock, Look, Package, Place, Project, Reference, Swap, TOLERATED, above,
    is_tolerated, up_from,
};
use crate::repo::{NoCommit, Repo, hex};
use crate::stage::swhid;
use crate::stage::tree::{Id, Kind, folder_of, split};
use crate::state::{Incomplete, PackageAltered, PackageDifference, PackageDoubted, PathDifference};

/// The most differences listed for one package.
pub(super) const MAX_DIFFERENCES: usize = 50;
/// The longest name, and the longest version, that is taken.
pub(super) const MAX_CLAIM: usize = 256;

/// What is known of the folder of a package, for who reads it. Only a [`Standing`] says it of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compared {
    /// Its files are those of the published archive at hand, or of the commit, all of them and no other.
    Intact,
    /// They are not.
    Altered,
    /// There is nothing at hand to compare with, and its host may be asked: who has the archive can compare.
    Claimed,
    /// There is none, and it is from elsewhere, or it is not known from where.
    Unconfirmed,
}

/// The answer of a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Standing(Compared);

impl Standing {
    /// What it says.
    pub(crate) fn is(self) -> Compared {
        self.0
    }
}

/// A package that was compared.
#[derive(Debug, Clone)]
pub(crate) struct Installed {
    pub standing: Standing,
    /// What the package is, by its host, when it is as published or can be asked about; what its manifest says when not.
    pub package: Option<Package>,
    /// Whether its host may be asked about `package`: that it is as its archive is no leave to.
    pub may_be_asked: bool,
    /// Whether a cache has it that its host gave this archive under the name of `package`.
    pub from_host: bool,
    /// Whether the lockfile has `package` at its host's own address, though that host may not be asked about it ([`Claim::at_host`](super::Claim)).
    pub at_host: bool,
    /// The path of the lockfile that names `package`, none for one that is altered. When the package is as its archive, that one has the hash
    /// this lockfile has for it; when it was not compared, the lockfile only names it.
    pub lock: Option<String>,
    pub altered: Option<PackageAltered>,
    pub doubted: Option<PackageDoubted>,
}

impl Installed {
    /// Whether there was something to compare it with, whatever came of it.
    pub(crate) fn is_compared(&self) -> bool {
        self.standing.is() == Compared::Intact || self.altered.is_some()
    }
}

/// Whether the file at `path` is one that can speak for the package at `folder`, whose outermost folder is among `tops`: a regular file above
/// that one, in no other of them, with no other lockfile of its kind beside it or nearer ([`Adapter::lockfile`]).
fn governs(look: &Look, tops: &BTreeSet<String>, path: &str, folder: &str) -> bool {
    let (at, name) = split(path);
    let is_file = matches!(look.kind(path), Some(Kind::File { .. }));
    let top = up_from(folder).find(|up| tops.contains(*up));
    let Some((top, kind)) = top.zip(look.manager.adapter.lockfile(name)) else {
        return false;
    };
    // The folders above the outermost one, from the inside out, and last the root.
    let between = above(top).chain([""]).take_while(|up| *up != at);
    let is_above = at.is_empty() || above(top).any(|up| up == at);
    let is_other = |up| look.lockfiles_in(up, kind).any(|other| other != path);
    is_file && is_above && !between.chain([at]).any(is_other)
}

/// Compares the package at `folder`, whose files are `files` by path in the stage and in the package. `tops` are the outermost folders of its
/// manager.
pub(super) fn installed(
    look: &Look,
    project: &dyn Project,
    tops: &BTreeSet<String>,
    folder: &str,
    files: &[(&str, &str)],
) -> Result<Installed, Incomplete> {
    let adapter = look.manager.adapter;
    let claim = project.claim(folder);
    let is_short = |p: &Package| p.name.len() <= MAX_CLAIM && p.version.len() <= MAX_CLAIM;
    let is_package = |p: &Package| is_short(p) && adapter.is_package(p);
    let declared = claim.declared.filter(is_short);
    let at_host = claim.lockfile.clone().filter(|_| claim.at_host);
    let by_lockfile = claim.lockfile.map(|package| package.to_string());
    let doubted = (!claim.doubts.is_empty()).then(|| PackageDoubted {
        path: folder.to_owned(),
        claims: declared.as_ref().map(Package::to_string),
        lockfile: by_lockfile.filter(|text| text.len() <= 2 * MAX_CLAIM),
        why: claim.doubts,
    });
    let ask = claim.ask.ok().filter(is_package);
    let ask_as_reference = claim.ask_as_reference.filter(is_package);
    let lock = claim.lock;
    let is_kind = |lock: &Lock| matches!(lock.hash, Hash::Commit(_)) == adapter.locks_commits();
    let lock = lock.filter(|lock| is_kind(lock) && governs(look, tops, &lock.path, folder));
    let compared_with = match &claim.reference {
        Some(Reference::Archive { hash, .. }) => Some(*hash),
        Some(Reference::Commit { name, .. }) => Some(Hash::Commit(*name)),
        None => None,
    };
    let of = |standing, ask: &Option<Package>, package: Option<Package>, altered| {
        // What an adapter says of the two goes for nothing: the archive or the commit that it was compared with is the one the lockfile has.
        let names = |lock: &&Lock| match standing {
            Compared::Intact => compared_with == Some(lock.hash),
            Compared::Claimed | Compared::Unconfirmed => true,
            Compared::Altered => false,
        };
        let lock = lock.as_ref().filter(names);
        let lock = lock.filter(|lock| package.as_ref() == Some(&lock.package));
        let may_be_asked = ask.is_some() && *ask == package;
        // Of one that takes a file of another package it cannot be told whether it did, so what was not compared is not held against it.
        let is_swap = |p: &Package| adapter.swap().is_some_and(|swap| p.name == swap.name);
        let is_plain = standing == Compared::Intact
            || standing == Compared::Unconfirmed && !package.as_ref().is_some_and(is_swap);
        Installed {
            standing: Standing(standing),
            may_be_asked,
            from_host: claim.from_host,
            at_host: is_plain && !may_be_asked && at_host.is_some() && at_host == package,
            lock: lock.map(|lock| lock.path.clone()),
            package,
            altered,
            doubted: doubted.clone(),
        }
    };
    let unknown = || match &ask {
        Some(package) => of(Compared::Claimed, &ask, Some(package.clone()), None),
        None => of(Compared::Unconfirmed, &ask, declared.clone(), None),
    };
    let mut submodules = None;
    let (package, integrity, differences) = match claim.reference {
        Some(Reference::Archive {
            package,
            at,
            hash,
            integrity,
        }) if is_package(&package) => {
            let file = look.at(&at, MAX_ARCHIVE);
            let found = file.and_then(|file| Published::read(adapter, file, &hash, look.late));
            if look.is_late() {
                return Err(Incomplete::OutOfTime);
            }
            let Some(published) = found else {
                return Ok(unknown());
            };
            let differences = by_any(look, folder, files, &published);
            // Not every layout was looked at then.
            if look.is_late() {
                return Err(Incomplete::OutOfTime);
            }
            (package, integrity, differences)
        }
        Some(Reference::Commit {
            package,
            repository: Place::Cache(nth, repository),
            name,
        }) if is_package(&package) => {
            let read = |repo: &Repo| by_commit(look, folder, files, repo, name);
            let read = look.files().in_repository(nth, &repository, read);
            let differences = match read {
                // A list that depended on the time would tell the same files apart.
                Err(NoCommit::OutOfTime) => return Err(Incomplete::OutOfTime),
                Err(_) => return Ok(unknown()),
                Ok((differences, at)) => {
                    submodules = (at.count > 0 && differences.count == 0).then_some(at);
                    differences
                }
            };
            (package, format!("git:{}", hex(&name)), differences)
        }
        _ => return Ok(unknown()),
    };
    let ask = ask_as_reference.or_else(|| ask.clone());
    if differences.count == 0 && submodules.is_none() {
        return Ok(of(Compared::Intact, &ask, Some(package), None));
    }
    let has_submodule = submodules.is_some();
    let differences = submodules.unwrap_or(differences);
    // Whether the file is that of the signed package it is taken from is for `verify` to tell.
    let is_swap = adapter.swap().is_some_and(|swap| {
        package.name == swap.name && is_swapped(look, project, folder, swap, &differences)
    });
    let altered = PackageAltered {
        path: folder.to_owned(),
        claims: declared.as_ref().map(Package::to_string),
        published: package.to_string(),
        integrity,
        count: differences.count,
        differences: differences.first.into_values().collect(),
    };
    // What differs, or could not be compared, is told all the same.
    Ok(match is_swap || has_submodule {
        true if ask.as_ref() == Some(&package) => {
            of(Compared::Claimed, &ask, Some(package), Some(altered))
        }
        // Nobody can tell, or be asked.
        true => of(Compared::Unconfirmed, &ask, declared.clone(), Some(altered)),
        false => of(Compared::Altered, &ask, declared.clone(), Some(altered)),
    })
}

/// How `files` differ from the layout of `published` that is nearest to them, the first of those as near. Out of time it is not known which one is.
fn by_any(look: &Look, folder: &str, files: &[(&str, &str)], published: &Published) -> Differences {
    let mut nearest: Option<Differences> = None;
    for layout in published.layouts() {
        let left = nearest.as_ref().map_or(u64::MAX, |one| one.count);
        let one = by_file(look, folder, files, &layout.0, published.archive.folders());
        if one.count < left {
            nearest = Some(one);
        }
        if nearest.as_ref().is_some_and(|one| one.count == 0) || look.is_late() {
            break;
        }
    }
    // There is always one: [`Published`] is made of no archive without.
    nearest.unwrap_or_default()
}

/// A file that a package should have.
trait Wanted {
    fn kind(&self) -> Kind;
    fn id(&self) -> Id;
    /// Its first bytes, as many as [`is_tolerated`] looks at, when it has the name of one that is let through.
    fn first(&self) -> &[u8];
}

impl Wanted for archive::File {
    fn kind(&self) -> Kind {
        Kind::File {
            exec: self.is_exec(),
        }
    }
    fn id(&self) -> Id {
        archive::File::id(self)
    }
    fn first(&self) -> &[u8] {
        archive::File::first(self)
    }
}

impl Wanted for Tracked {
    fn kind(&self) -> Kind {
        self.kind
    }
    fn id(&self) -> Id {
        self.id
    }
    fn first(&self) -> &[u8] {
        &self.first
    }
}

/// How `files` differ from `wanted`, in the folders `folders` and those the files are in.
fn by_file<W: Wanted>(
    look: &Look,
    folder: &str,
    files: &[(&str, &str)],
    wanted: &BTreeMap<String, W>,
    folders: &HashSet<String>,
) -> Differences {
    let stage = look.stage;
    let mut differences = Differences::default();
    let mut seen = HashSet::new();
    // A folder with nothing but what is let through is one more than was published.
    let filled = files
        .iter()
        .filter(|(path, _)| !stage.tolerated.contains(*path));
    let filled: HashSet<&str> = filled.map(|(path, _)| split(path).0).collect();
    for (path, rest) in files {
        let (Some(kind), id) = (look.kind(path), stage.ids.get(*path)) else {
            continue;
        };
        // A folder is what is in it; an empty one is more than was published.
        if kind == Kind::Dir && (filled.contains(path) || folders.contains(*rest)) {
            continue;
        }
        seen.insert(*rest);
        if stage.tolerated.contains(*path) {
            continue;
        }
        let want = wanted.get(*rest);
        let same = want.is_some_and(|want| Some(&want.id()) == id && kind == want.kind());
        if !same {
            differences.add(PackageDifference {
                path: (*rest).to_owned(),
                kind: match want {
                    Some(_) => PathDifference::Modified,
                    None => PathDifference::Added,
                },
                state: id.map(|id| swhid(kind, id)),
                original: want.map(|want| original(&want.id())),
            });
        }
    }
    // Made for the first that is missing, since of most packages none is.
    let masked =
        LazyCell::new(|| -> HashSet<&str> { stage.masked.iter().map(|m| &m[..]).collect() });
    for (rest, want) in wanted {
        if !seen.contains(rest.as_str()) {
            let path = format!("{folder}/{rest}");
            differences.add(PackageDifference {
                path: rest.clone(),
                kind: match up_from(&path).any(|up| masked.contains(up)) {
                    true => PathDifference::Masked,
                    false => PathDifference::Missing,
                },
                state: None,
                original: Some(original(&want.id())),
            });
        }
    }
    differences
}

/// How the hash of a submodule starts, which is a commit's and no file's.
const SUBMODULE: &str = "swh:1:rev:";

/// Whether what is listed of a package that was not altered is its submodules, which could not be compared.
pub(crate) fn is_by_submodules(altered: &PackageAltered) -> bool {
    let is_one = |one: &PackageDifference| {
        let original = one.original.as_ref();
        original.is_some_and(|original| original.starts_with(SUBMODULE))
    };
    !altered.differences.is_empty() && altered.differences.iter().all(is_one)
}

/// How `files` differ from the folder of the commit `name` of `repo`, and the submodules in it. A submodule is a folder of which only the commit of
/// another repository is known: nothing below it is compared, and it can be missing. [`NoCommit::OutOfTime`] when the time is out, and another error when
/// the commit cannot be read whole and the hash of the folder is not that of its tree.
fn by_commit(
    look: &Look,
    folder: &str,
    files: &[(&str, &str)],
    repo: &Repo,
    name: Id,
) -> Result<(Differences, Differences), NoCommit> {
    let tree = repo.tree_of(name)?;
    if is_folder(look, files, &tree) {
        return Ok(Default::default());
    }
    let commit = Folder::read(repo, tree, look.late)?;
    let mut differences = Differences::default();
    let mut submodules = Differences::default();
    let mut met = HashSet::new();
    let mut own = Vec::new();
    for (path, rest) in files {
        let mut ups = up_from(rest);
        let up = ups.find_map(|up| commit.submodules.get_key_value(up));
        let Some((at, id)) = up else {
            own.push((*path, *rest));
            continue;
        };
        if at != rest {
            continue;
        }
        met.insert(*rest);
        let kind = look.kind(path);
        let one = PackageDifference {
            path: at.clone(),
            kind: PathDifference::Modified,
            state: kind
                .zip(look.stage.ids.get(*path))
                .map(|(kind, id)| swhid(kind, id)),
            original: Some(format!("{SUBMODULE}{}", hex(id))),
        };
        // A file, or a link that leads elsewhere, is nothing that a repository can be put in.
        match kind {
            Some(Kind::Dir) => submodules.add(one),
            _ => differences.add(one),
        }
    }
    for (at, id) in &commit.submodules {
        if !met.contains(&at[..]) {
            submodules.add(PackageDifference {
                path: at.clone(),
                kind: PathDifference::Missing,
                state: None,
                original: Some(format!("{SUBMODULE}{}", hex(id))),
            });
        }
    }
    differences.join(by_file(look, folder, &own, &commit.files, &commit.folders));
    Ok((differences, submodules))
}

/// Whether `files` are the folder whose hash is `tree`. git has no empty folder, so with one they are not. The files that are let through are all
/// taken in, or none is: where that is not enough, the files have to be compared one by one.
fn is_folder(look: &Look, files: &[(&str, &str)], tree: &Id) -> bool {
    let is_let = |path: &str| look.stage.tolerated.contains(path);
    let of = |with_let: bool| {
        let all = files.iter().filter(|(path, _)| with_let || !is_let(path));
        let filled: HashSet<&str> = all.clone().map(|(path, _)| split(path).0).collect();
        let mut own = Vec::new();
        for (path, rest) in all {
            match look.kind(path)? {
                Kind::Dir if filled.contains(path) => {}
                Kind::Dir => return None,
                kind => own.push(((*rest).to_owned(), kind, *look.stage.ids.get(*path)?)),
            }
        }
        folder_of(own.into_iter())
    };
    of(false) == Some(*tree) || of(true) == Some(*tree)
}

/// What a commit has, as far as a package is held against it by its hash alone.
pub(crate) struct OfCommit(Folder);

impl OfCommit {
    /// The commit `name` of the bare repository at `place` in one of the caches `files`. [`NoCommit::OutOfTime`] when `late()`, and another error when it
    /// is not there, cannot be read or is over the bounds.
    pub(crate) fn read(
        files: &Files,
        place: &Place,
        name: Id,
        late: &dyn Fn() -> bool,
    ) -> Result<OfCommit, NoCommit> {
        let Place::Cache(nth, path) = place else {
            return Err(NoCommit::NoRepository);
        };
        let read = |repo: &Repo| Folder::read(repo, repo.tree_of(name)?, late);
        files.in_repository(*nth, path, read).map(OfCommit)
    }

    /// The hashes that the folder of a package can have as the composition gives them when it is this commit's, as [`Published::contents`] of an archive.
    /// `None` when it has a submodule: what is in that one, the hash is of too.
    pub(crate) fn contents(&self) -> Option<Vec<Id>> {
        let is_whole = self.0.submodules.is_empty();
        is_whole.then(|| OfCommit::ids(&self.0.files))
    }

    /// Whether a package with the files of `other` can be this commit's: they differ at most in what is below the paths of its
    /// submodules. A file or a link at such a path is no submodule.
    pub(crate) fn can_be(&self, other: &OfCommit) -> bool {
        let mut files = other.0.files.clone();
        files.retain(|path, _| !above(path).any(|up| self.0.submodules.contains_key(up)));
        let own = OfCommit::ids(&self.0.files);
        OfCommit::ids(&files).iter().any(|id| own.contains(id))
    }

    fn ids(files: &BTreeMap<String, Tracked>) -> Vec<Id> {
        contents_of(files).into_iter().flatten().collect()
    }
}

/// Whether the one difference of the package at `folder` is the file `swap` says, and that file is as it is in a folder that has the name of
/// one it is taken from.
fn is_swapped(
    look: &Look,
    project: &dyn Project,
    folder: &str,
    swap: &Swap,
    differences: &Differences,
) -> bool {
    if differences.count != 1 || !differences.first.contains_key(swap.path) {
        return false;
    }
    let ids = look.stage.ids;
    let own = ids.get(&format!("{folder}/{}", swap.path));
    own.is_some_and(|own| {
        look.entries().any(|(at, _)| {
            let giver = at.strip_suffix(swap.path);
            let giver = giver.and_then(|at| at.strip_suffix('/'));
            let named = giver.and_then(|at| project.named(at));
            named.is_some_and(|name| name.starts_with(swap.from)) && ids.get(at) == Some(own)
        })
    })
}

/// The differences of a package: how many, and the first by path.
#[derive(Default)]
struct Differences {
    count: u64,
    first: BTreeMap<String, PackageDifference>,
}

impl Differences {
    fn add(&mut self, one: PackageDifference) {
        self.count += 1;
        self.first.insert(one.path.clone(), one);
        if self.first.len() > MAX_DIFFERENCES {
            self.first.pop_last();
        }
    }

    /// Adds those of `other`, which are at other paths.
    fn join(&mut self, other: Differences) {
        let more = other.count - other.first.len() as u64;
        other.first.into_values().for_each(|one| self.add(one));
        self.count += more;
    }
}

pub(super) fn original(id: &Id) -> String {
    swhid(Kind::File { exec: false }, id)
}

/// What the tool makes of an archive. No layout is kept: each is made as it is looked at, and there is at least one.
pub(crate) struct Published {
    adapter: &'static dyn Adapter,
    archive: Archive,
}

/// A file one package takes from another.
pub(crate) struct Given(archive::File);

impl Published {
    /// What `adapter` says its tool makes of `archive`, when that has the hash `wanted`. `None` when it has another, when it cannot be read
    /// within the bounds, when a path of it is not plain, and when there is no layout of plain paths.
    pub(crate) fn read(
        adapter: &'static dyn Adapter,
        archive: impl Read,
        wanted: &Hash,
        late: &dyn Fn() -> bool,
    ) -> Option<Published> {
        let archive = archive::read(archive, wanted, &adapter.wants(), late)?;
        Published::of(adapter, archive)
    }

    pub(super) fn of(adapter: &'static dyn Adapter, archive: Archive) -> Option<Published> {
        let apart = archive.apart().iter().map(|(path, _)| path);
        let is_good = archive.files().keys().chain(apart).all(|p| is_plain(p));
        let one = Published { adapter, archive };
        (is_good && one.layouts().next().is_some()).then_some(one)
    }

    /// Those with no path but plain ones.
    fn layouts(&self) -> impl Iterator<Item = Layout> {
        let all = self.adapter.layouts(&self.archive);
        all.filter(|layout| layout.0.keys().all(|path| is_plain(path)))
    }

    /// The hashes the package's folder can have as the composition gives them, when nothing was done to it since: two tools, or two versions
    /// of one, do not make the same of an archive.
    pub(crate) fn contents(&self) -> Vec<Id> {
        let each = self.layouts().flat_map(|layout| contents_of(&layout.0));
        each.flatten().collect()
    }

    /// The file of `swap`, as another package has it to give.
    pub(crate) fn to_give(&self, swap: &Swap) -> Option<Given> {
        let mut file = self.layouts().next()?.0.remove(swap.path)?;
        // The install script makes it so.
        file.set_exec(true);
        Some(Given(file))
    }

    /// [`Published::contents`] with the file of `swap` that was given.
    pub(crate) fn swapped(&self, swap: &Swap, given: &Given) -> Vec<Id> {
        let of = |mut layout: Layout| {
            layout.0.get_mut(swap.path)?.clone_from(&given.0);
            Some(contents_of(&layout.0))
        };
        let all = self.layouts().filter_map(of);
        all.flatten().flatten().collect()
    }

    #[cfg(test)]
    pub(super) fn layout(&self) -> (BTreeMap<String, archive::File>, &HashSet<String>) {
        (self.layouts().next().unwrap().0, self.archive.folders())
    }
}

/// The hashes of a folder with `files`: without those let through wherever they are, and without any other of such a name,
/// which Finder writes over.
fn contents_of<W: Wanted>(files: &BTreeMap<String, W>) -> [Option<Id>; 2] {
    let of = |any: bool| {
        let own = files.iter().filter(|(path, file)| {
            let first = || {
                let named = TOLERATED.iter().find(|(name, _)| *name == split(path).1);
                Some(match named.filter(|_| any) {
                    Some((_, magic)) => magic.to_vec(),
                    None => file.first().to_vec(),
                })
            };
            !is_tolerated(path, file.kind(), first)
        });
        folder_of(own.map(|(path, f)| (path.clone(), f.kind(), f.id())))
    };
    [of(false), of(true)]
}
