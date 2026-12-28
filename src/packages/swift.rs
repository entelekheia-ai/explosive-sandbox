// SPDX-License-Identifier: Apache-2.0
//! SwiftPM's packages, as `swift package resolve` leaves them in `.build`: each a clone in `checkouts`, at the commit that `Package.resolved` names.
//!
//! The commit is read in SwiftPM's own cache on this machine, in the bare repository of the package's address, which says besides that SwiftPM asked that
//! address before. A package's manifest is a program, and is not read: what a package is, its lockfile says.

mod host;
mod resolved;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use super::archive::{Archive, Wants};
use super::{
    Adapter, Beside, Claim, Hash, Host, Layouts, Lock, Look, Mask, NotAsked, Package, Place,
    Project, Reference, Unneeded, above, folded,
};
use crate::repo::{hex, id_of};
use crate::stage::tree::{Kind, split};
use crate::state::{Incomplete, PackageDoubt};
use host::{GitHost, Repository};
use resolved::{Pin, Pins};

const LOCK: &str = "Package.resolved";
const MANIFEST: &str = "Package.swift";
/// What SwiftPM has in its folder: the clones, the repositories that they are made from, and what it knows of both.
const CHECKOUTS: &str = "checkouts";
const IN_CHECKOUTS: &str = "/checkouts/";
const REPOSITORIES: &str = "repositories";
const STATE: &str = "workspace-state.json";
/// The `.git` of every clone, in the folder that has `checkouts`.
const GIT_OF_CLONES: &str = "checkouts/*/.git";
/// The folders that SwiftPM makes for every project, where one of them has nothing in it.
const EMPTY: [&str; 3] = [CHECKOUTS, REPOSITORIES, "artifacts"];
/// The name of that folder, unless another was asked for.
const BUILD: &str = ".build";
/// What SwiftPM writes there for every project, whatever is in it, to the byte.
const FIXED: [(&str, &str); 2] = [
    (
        "CACHEDIR.TAG",
        "Signature: 8a477f597d28d172789f06886806bc55\n\
         # This file is a cache directory tag created by (Swift Package Manager).\n\
         # For information about cache directory tags, see:\n\
         #.   http://www.brynosaurus.com/cachedir/",
    ),
    (".buildSystem_debug", "swiftbuild"),
];
/// What the last SwiftPM that worked there left: the number of its process, and nothing else.
const LAST: &str = ".lock";
/// The most bytes read of all lockfiles, and of what SwiftPM knows of its folder. A pin has some 300 bytes.
const MAX_LOCK: u64 = 8 << 20;
const MAX_STATE: u64 = 8 << 20;
/// The most lockfiles read. With more above the folders of packages, or too large ones, the project is not read.
const MAX_LOCKS: usize = 64;
/// The place of SwiftPM's cache in [`Adapter::caches`].
const CACHE: usize = 0;

/// The adapter of Swift packages.
pub(crate) static SWIFT: Swift = Swift;

/// SwiftPM, with the host of each package's own address.
pub(crate) struct Swift;

impl Adapter for Swift {
    fn name(&self) -> &'static str {
        "swift"
    }

    fn manifest(&self) -> &'static str {
        MANIFEST
    }

    fn caches(&self) -> Vec<Option<PathBuf>> {
        let home = std::env::home_dir().filter(|home| home.is_absolute());
        vec![home.map(|home| home.join("Library/Caches/org.swift.swiftpm"))]
    }

    /// A name is a host and the path of a repository there. A version is one of three numbers, or the commit of a package that is at a branch or at a commit.
    fn is_package(&self, package: &Package) -> bool {
        let Package { name, version } = package;
        Repository::named(name).is_some()
            && (super::cargo::is_version(version) || id_of(version).is_some())
    }

    /// The folder that has `checkouts`, when a package in that is one that its lockfile names, or when it is the `.build` right beside a `Package.swift`: any
    /// other with these names is the project's own. One in the `checkouts` of another is of a package.
    fn tops(&self, look: &Look) -> Vec<String> {
        // Past a bound `project`, which is always asked, fails by the same one, and there is no list of the run.
        let tree = Tree::read(look).ok();
        tree.map_or_else(Vec::new, |tree| tree.tops.into_keys().collect())
    }

    fn project<'a>(&'a self, look: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete> {
        Ok(Box::new(Tree::read(look)?))
    }

    fn wants(&self) -> Wants {
        Wants::default()
    }

    /// None: no package is of an archive.
    fn layouts<'a>(&'a self, _: &'a Archive) -> Layouts<'a> {
        Box::new(std::iter::empty())
    }

    fn lockfile(&self, name: &str) -> Option<&'static str> {
        // Asked of every entry of a project.
        (name.starts_with(['p', 'P']) && folded(name) == "package.resolved").then_some(LOCK)
    }

    fn locks_commits(&self) -> bool {
        true
    }

    fn host(&self) -> Option<&dyn Host> {
        Some(&GitHost)
    }

    fn unneeded(&self) -> Option<&dyn Unneeded> {
        Some(self)
    }
}

/// The `.git` of each clone, and the repositories they were made from. SwiftPM builds without either, with what it knows of them left there.
impl Unneeded for Swift {
    fn top_of(&self, path: &str) -> Option<String> {
        let (folder, name) = split(path);
        match name {
            REPOSITORIES if !folder.is_empty() => Some(in_top(folder, CHECKOUTS)),
            ".git" => Some(split(folder).0.to_owned())
                .filter(|up| split(up).1 == CHECKOUTS && !split(up).0.is_empty()),
            _ => None,
        }
    }

    fn of(&self, look: &Look, top: &str) -> Vec<Mask> {
        let (mut bytes, mut files) = (MAX_LOCK, MAX_LOCKS);
        let Ok(Some((_, Some(pins)))) = lock_of(look, top, &mut bytes, &mut files) else {
            return Vec::new();
        };
        let packages = folders_in(look, &in_top(top, CHECKOUTS));
        let packages = packages.filter(|folder| pins.get(split(folder).1).is_some());
        let clones: Vec<_> = packages.map(|folder| in_top(folder, ".git")).collect();
        if clones.is_empty() {
            return Vec::new();
        }
        let mask = |below, folders| Mask {
            above: top.to_owned(),
            below,
            folders,
        };
        let repositories = in_top(top, REPOSITORIES);
        let is_swifts = are_repositories(look, &repositories);
        let repositories = is_swifts.then(|| mask(REPOSITORIES, vec![repositories]));
        let clones = mask(GIT_OF_CLONES, clones);
        [clones].into_iter().chain(repositories).collect()
    }
}

/// Whether all that is right in `folder` is what SwiftPM has there: bare repositories, each in a folder with the name of the package and eight digits of a hash.
fn are_repositories(look: &Look, folder: &str) -> bool {
    let depth = folder.len() + 1;
    let is_file = |path: String| matches!(look.kind(&path), Some(Kind::File { .. }));
    let is_one = |(path, kind): (&str, Kind)| {
        let named = path[depth..].rsplit_once('-');
        let is_named = named.is_some_and(|(name, hash)| {
            let is_digit = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
            !name.is_empty() && hash.len() == 8 && hash.bytes().all(is_digit)
        });
        is_named
            && kind == Kind::Dir
            && is_file(in_top(path, "config"))
            && is_file(in_top(path, "HEAD"))
            && look.kind(&in_top(path, "objects")) == Some(Kind::Dir)
    };
    let below = look.below(folder);
    let mut right_in = below.filter(|(path, _)| !path[depth..].contains('/'));
    right_in.all(is_one)
}

/// Whether `text` is the number of a process as SwiftPM writes one.
fn is_process(text: &str) -> bool {
    text.parse::<i32>()
        .is_ok_and(|n| n > 0 && n.to_string() == text)
}

fn in_top(top: &str, name: &str) -> String {
    format!("{top}/{name}")
}

/// The folders that have one named `checkouts`, but for the project's own.
fn with_checkouts(look: &Look) -> Vec<String> {
    let folders = look
        .entries()
        .filter(|(path, kind)| *kind == Kind::Dir && split(path).1 == CHECKOUTS);
    let above = folders.map(|(path, _)| split(path).0);
    above
        .filter(|top| !top.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether `top` is the folder that SwiftPM makes beside a package's manifest.
fn is_beside_manifest(look: &Look, top: &str) -> bool {
    let (folder, name) = split(top);
    let manifest = match folder {
        "" => MANIFEST.to_owned(),
        _ => in_top(folder, MANIFEST),
    };
    name == BUILD && matches!(look.kind(&manifest), Some(Kind::File { .. }))
}

/// The folders right in `folder`.
fn folders_in<'a>(look: &Look<'a>, folder: &str) -> impl Iterator<Item = &'a str> + use<'a> {
    let depth = folder.len() + 1;
    let below = look.below(folder);
    below
        .filter(move |(path, kind)| *kind == Kind::Dir && !path[depth..].contains('/'))
        .map(|(path, _)| path)
}

/// The path of the lockfile that governs `top`, and what it says; `None` in the place of the first when there is none, and of the second when it is not as SwiftPM
/// writes one or is not alone in its folder. It is the nearest above `top`: SwiftPM writes none in its own folder.
#[allow(clippy::type_complexity)]
fn lock_of<'a>(
    look: &Look<'a>,
    top: &str,
    bytes: &mut u64,
    files: &mut usize,
) -> Result<Option<(&'a str, Option<Pins>)>, Incomplete> {
    for up in above(top).chain([""]) {
        let mut all = look.lockfiles_in(up, LOCK);
        let Some(path) = all.next() else {
            continue;
        };
        if all.next().is_some() {
            return Ok(Some((path, None)));
        }
        let text = look.lockfile(path, bytes, files)?;
        return Ok(Some((path, text.and_then(|text| Pins::read(&text)))));
    }
    Ok(None)
}

/// What is known of the packages of a project.
struct Tree<'a> {
    look: &'a Look<'a>,
    /// The folders that hold `checkouts`, none in the `checkouts` of another, each with the path of its lockfile.
    tops: BTreeMap<String, Option<&'a str>>,
    /// What each lockfile says, by its path.
    pins: BTreeMap<&'a str, Option<Pins>>,
}

impl<'a> Tree<'a> {
    fn read(look: &'a Look<'a>) -> Result<Tree<'a>, Incomplete> {
        let mut named = with_checkouts(look);
        // Listed once: one `checkouts` can be in another, and what is below them all would be gone through for each.
        let folders = look.entries().filter(|(_, kind)| *kind == Kind::Dir);
        let folders = folders.map(|(path, _)| split(path));
        let mut clones: Vec<(&str, &str)> =
            { folders.filter(|(at, _)| split(at).1 == CHECKOUTS) }.collect();
        clones.sort_unstable();
        // A folder comes before those in it.
        named.sort_unstable();
        let (mut tops, mut pins) = (BTreeMap::new(), BTreeMap::new());
        let (mut bytes, mut files) = (MAX_LOCK, MAX_LOCKS);
        for top in named {
            if look.is_late() {
                return Err(Incomplete::OutOfTime);
            }
            // Beside the `checkouts` of another it is one of its own, whose packages are compared.
            let is_in = |up: &str| top[up.len()..].starts_with(IN_CHECKOUTS);
            if above(&top).any(|up| tops.contains_key(up) && is_in(up)) {
                continue;
            }
            // One that governs many is read once.
            let nearest = above(&top)
                .chain([""])
                .find_map(|up| look.lockfiles_in(up, LOCK).next());
            if let Some(path) = nearest.filter(|path| !pins.contains_key(path))
                && let Some((_, read)) = lock_of(look, &top, &mut bytes, &mut files)?
            {
                pins.insert(path, read);
            }
            let pins = nearest.and_then(|path| pins.get(path)?.as_ref());
            let names_one = |pins: &Pins| {
                let checkouts = in_top(&top, CHECKOUTS);
                let from = clones.partition_point(|(at, _)| *at < &checkouts[..]);
                let mut own = clones[from..].iter().take_while(|(at, _)| *at == checkouts);
                own.any(|(_, name)| pins.get(name).is_some())
            };
            if is_beside_manifest(look, &top) || pins.is_some_and(names_one) {
                tops.insert(top, nearest);
            }
        }
        Ok(Tree { look, tops, pins })
    }

    /// The path of the lockfile that governs the clone at `folder`, and what it says.
    fn lock_of(&self, folder: &str) -> Option<(&'a str, Option<&Pins>)> {
        let path = (*self.tops.get(split(split(folder).0).0)?)?;
        Some((path, self.pins.get(path)?.as_ref()))
    }

    /// The folder in SwiftPM's cache that has the repository of `pin`, when SwiftPM made it from this address, with `.git` at its end or without: it keeps
    /// one repository for the two, made from the one that it met first.
    fn repository_of(&self, pin: &Pin) -> Option<String> {
        host::cached(&self.look.files(), &pin.name).map(|(at, _)| at)
    }

    /// Whether what SwiftPM knows of `top` is no more than its lockfile says.
    fn is_state(&self, top: &str) -> bool {
        // A project with no package has no lockfile.
        let none = Pins::default();
        let pins = match self.tops.get(top).copied().flatten() {
            Some(path) => self.pins.get(path).and_then(Option::as_ref),
            None => Some(&none),
        };
        let text = self.look.text(&in_top(top, STATE), MAX_STATE);
        pins.zip(text)
            .is_some_and(|(pins, text)| resolved::is_state(&text, pins))
    }
}

impl Project for Tree<'_> {
    /// Each folder in `checkouts`: SwiftPM puts nothing else there. One that the lockfile has nothing for is a package that nothing is known of.
    fn packages(&self) -> Vec<String> {
        let all = self.tops.keys();
        let all = all.flat_map(|top| folders_in(self.look, &in_top(top, CHECKOUTS)));
        all.map(str::to_owned).collect()
    }

    fn holds(&self, path: &str) -> bool {
        self.tops.contains_key(path)
            || split(path).1 == CHECKOUTS && self.tops.contains_key(split(path).0)
    }

    /// What git has beside the files of a clone.
    fn nested(&self) -> Option<&'static str> {
        Some(".git")
    }

    /// SwiftPM's own work is what it writes for every project, a folder of its own with nothing in it, and what it knows of the packages when that is what the lockfile says. What a build left, a library that
    /// was compiled before and all else are files like any other.
    fn beside(
        &self,
        packages: &BTreeSet<String>,
        late: &dyn Fn() -> bool,
    ) -> Result<Beside, Incomplete> {
        let mut beside = Beside::default();
        for top in self.tops.keys() {
            if late() {
                return Err(Incomplete::OutOfTime);
            }
            let is_plain = |path: &String| self.look.kind(path) == Some(Kind::File { exec: false });
            for (name, text) in FIXED {
                let path = in_top(top, name);
                let has = || self.look.text(&path, text.len() as u64);
                if is_plain(&path) && has().as_deref() == Some(text) {
                    beside.placed.insert(path);
                }
            }
            let last = in_top(top, LAST);
            if is_plain(&last)
                && self
                    .look
                    .text(&last, 10)
                    .is_some_and(|text| is_process(&text))
            {
                beside.placed.insert(last);
            }
            let state = in_top(top, STATE);
            if is_plain(&state) && self.is_state(top) {
                beside.placed.insert(state);
            }
            let empty = EMPTY.map(|name| in_top(top, name)).into_iter();
            let empty = empty.filter(|path| self.look.is_empty_folder(path));
            beside.placed.extend(empty);
            let checkouts = in_top(top, CHECKOUTS);
            let depth = checkouts.len() + 1;
            let right_in = self.look.below(&checkouts).map(|(path, _)| path);
            let loose = right_in.filter(|path| {
                !path[depth..].contains('/')
                    && !packages.contains(*path)
                    && !self.look.is_tolerated(path)
            });
            beside.loose.extend(loose.map(str::to_owned));
        }
        Ok(beside)
    }

    fn claim(&self, folder: &str) -> Claim {
        let lock = self.lock_of(folder);
        let pin = lock.and_then(|(_, pins)| pins?.get(split(folder).1));
        let package = pin.map(Pin::package);
        let is_there = |pins: &Pins| pins.has(split(folder).1);
        let doubts = match (pin, lock) {
            (Some(_), _) => Vec::new(),
            // At an address of another form, or at two.
            (None, Some((_, Some(pins)))) if is_there(pins) => vec![PackageDoubt::OtherSource],
            (None, Some(_)) => vec![PackageDoubt::NotInLockfile],
            (None, None) => vec![PackageDoubt::NoName],
        };
        let at = pin.and_then(|pin| self.repository_of(pin));
        let has_version = pin.is_some_and(|pin| pin.version.is_some());
        let asked = package.clone().filter(|_| has_version && at.is_some());
        let commit = pin.map(|pin| Hash::Commit(pin.commit));
        // Under the tag of its version: only then the host gave this commit by that name.
        let from_host = asked.as_ref().is_some_and(|package| {
            let given = GitHost.cached_as(&self.look.files(), package);
            given.is_some() && given == commit
        });
        let named = package.clone().zip(pin);
        Claim {
            // Its manifest says it nowhere, and is not read.
            declared: package.clone(),
            lockfile: package,
            ask: asked.ok_or(NotAsked::NoEvidence),
            ask_as_reference: None,
            at_host: has_version,
            doubts,
            reference: named
                .clone()
                .zip(at)
                .map(|((package, pin), at)| Reference::Commit {
                    package,
                    repository: Place::Cache(CACHE, at),
                    name: pin.commit,
                }),
            from_host,
            lock: lock.zip(named).map(|((path, _), (package, pin))| Lock {
                path: path.to_owned(),
                package,
                hash: Hash::Commit(pin.commit),
            }),
        }
    }
}

impl Pin {
    /// Its name, and its version. One at a branch or at a commit has none, and goes by the commit: no host has a word on that.
    fn package(&self) -> Package {
        Package {
            name: self.name.clone(),
            version: { self.version.clone() }.unwrap_or_else(|| hex(&self.commit)),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
