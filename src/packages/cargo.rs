// SPDX-License-Identifier: Apache-2.0
//! Cargo's crates, as `cargo vendor` leaves them in a folder of the project.
//!
//! The archive is the `.crate` of that name and version in cargo's own cache on this machine that has the hash of `Cargo.lock`, from whichever
//! registry. What cargo writes beside the files of a crate is made anew from the archive: nothing in the one that is there is believed.
//! Cargo's cached index of crates.io says besides which names it asked that host for before.

mod index;
mod written;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::archive::{Archive, File, MAX_ARCHIVE, Wants};
use super::cache::Files;
use super::compare::MAX_CLAIM;
use super::{
    Adapter, Beside, Claim, Hash, Host, Layout, Layouts, Lock as Named, Look, NotAsked, Package,
    Place, Project, Reference, above, folded,
};
use crate::stage::tree::split;
use crate::state::{Incomplete, PackageDoubt};
use index::{CratesIo, OWN_FOLDERS, path_of, sum_in};
use written::{Lock, Manifest, Source};

const LOCK: &str = "Cargo.lock";
const MANIFEST: &str = "Cargo.toml";
/// The list of hashes that cargo adds to each crate, and will not take one without.
const SUMS: &str = ".cargo-checksum.json";
/// crates.io, as every version of cargo writes it in a lockfile.
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";
/// The most bytes read of all lockfiles, of a manifest, and of what cargo keeps of the index on one crate. The largest found had 4.5 MB.
const MAX_LOCK: u64 = 32 << 20;
const MAX_MANIFEST: u64 = 1 << 20;
const MAX_INDEX: u64 = 64 << 20;
/// The most bytes read of cargo's list in a crate, which has a line for each of its files.
const MAX_LIST: u64 = 32 << 20;
/// The most lockfiles read. With more above the folders of crates, or too large ones, the project is not read.
const MAX_LOCKS: usize = 64;
/// The most registries that are looked in, and the most entries that are looked at to find them.
const MAX_REGISTRIES: usize = 16;
const MAX_LISTED: usize = 1024;
/// The place of cargo's home in [`Adapter::caches`].
const HOME: usize = 0;
/// The longest name crates.io takes.
const MAX_NAME: usize = 64;

/// The adapter of crates.
pub(crate) static CARGO: Cargo = Cargo;

/// Cargo, with crates.io as the one registry that can be asked.
pub(crate) struct Cargo;

impl Adapter for Cargo {
    fn name(&self) -> &'static str {
        "cargo"
    }

    fn manifest(&self) -> &'static str {
        MANIFEST
    }

    fn caches(&self) -> Vec<Option<PathBuf>> {
        vec![home()]
    }

    fn is_package(&self, package: &Package) -> bool {
        is_name(&package.name) && is_version(&package.version)
    }

    /// A folder with one in it that has cargo's list, whatever its name. The project's own folder is none.
    fn tops(&self, look: &Look) -> Result<Vec<String>, Incomplete> {
        Ok(tops(look).into_iter().map(str::to_owned).collect())
    }

    fn project<'a>(&'a self, look: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete> {
        Ok(Box::new(Tree::read(look)?))
    }

    fn wants(&self) -> Wants {
        Wants {
            texts: &[MANIFEST],
            sha256: true,
            ..Wants::default()
        }
    }

    /// As each version of cargo leaves it, the latest first.
    fn layouts<'a>(&'a self, archive: &'a Archive) -> Layouts<'a> {
        let Hash::Sha256(whole) = archive.hash() else {
            return Box::new(std::iter::empty());
        };
        let files: Vec<_> = archive.files().iter().collect();
        let paths: Vec<&str> = files.iter().map(|(path, _)| &path[..]).collect();
        let mut met = HashSet::new();
        let mut ways = vendored(archive, &paths);
        ways.retain(|way| met.insert(way.clone()));
        let made = move |way: Way| {
            let files = files.iter().zip(way);
            let kept = files.filter_map(|((path, file), is_kept)| is_kept.then_some((path, file)));
            with_sums(
                &kept.map(|(path, file)| (&path[..], *file)).collect(),
                whole,
            )
        };
        Box::new(ways.into_iter().filter_map(made))
    }

    fn lockfile(&self, name: &str) -> Option<&'static str> {
        // Asked of every entry of a project.
        (name.starts_with(['c', 'C']) && folded(name) == "cargo.lock").then_some(LOCK)
    }

    fn host(&self) -> Option<&dyn Host> {
        Some(&CratesIo)
    }
}

type Kept<'a> = BTreeMap<&'a str, &'a File>;
/// Of each file of an archive, in their order, whether it is left. An archive can have so many files that a map for each way takes too much room.
type Way = Vec<bool>;

/// Which of `paths`, those of the files of `archive`, `cargo vendor` leaves in the folder of a crate, for each way it can. `.cargo-ok` is cargo's own, and never unpacked.
///
/// - Since 1.94: without `.gitignore` and `.gitattributes` at any depth, and without what is in a `.git`.
/// - 1.89 to 1.93: without these three at the root alone.
/// - 1.37 to 1.88: also without `*.orig` and `*.rej`, the folder `target` at the root, and a folder with a manifest of its own. These versions list the files
///   as they do to publish a crate, so what that added to the files that the manifest asks for is left out again:
///   - up to 1.83, `Cargo.lock` in a crate with no program and no example;
///   - where the manifest has an `include`, `.cargo_vcs_info.json`, the readme and the file of the license.
/// - 1.37 to 1.53: also without whatever has a name that starts with a dot. Since 1.42 only where the manifest has no `include`.
///
/// Which targets a crate has and what an `include` matches is not read: each way is one.
fn vendored(archive: &Archive, paths: &[&str]) -> Vec<Way> {
    let but = |way: &Way, out: &dyn Fn(&str) -> bool| -> Way {
        let each = way.iter().zip(paths);
        each.map(|(is_kept, path)| *is_kept && !out(path)).collect()
    };
    let all = but(&vec![true; paths.len()], &|path| {
        split(path).1 == ".cargo-ok"
    });
    let is_gits = |name: &str| matches!(name, ".gitignore" | ".gitattributes" | ".git");
    let is_in_git = |path: &str| path.split('/').any(|step| step == ".git");
    let latest = but(&all, &|path| is_gits(split(path).1) || is_in_git(path));
    let at_root = but(&all, &is_gits);
    let inner = { paths.iter().zip(&at_root) }.filter(|(_, is_kept)| **is_kept);
    let inner = inner.filter_map(|(path, _)| path.strip_suffix(MANIFEST));
    let inner: HashSet<&str> = inner.filter_map(|path| path.strip_suffix('/')).collect();
    let listed = but(&at_root, &|path| {
        path.ends_with(".orig")
            || path.ends_with(".rej")
            || path.starts_with("target/")
            || above(path).any(|up| inner.contains(up))
    });
    let mut included = vec![but(&listed, &|path| path == ".cargo_vcs_info.json")];
    let text = archive.text(MANIFEST);
    let text = text.and_then(|text| std::str::from_utf8(text).ok());
    let manifest = text.and_then(Manifest::read).unwrap_or_default();
    for added in [manifest.readme, manifest.license_file]
        .into_iter()
        .flatten()
    {
        let added = added.trim_start_matches("./");
        let without = included.iter().map(|one| but(one, &|path| path == added));
        included.extend(without.collect::<Vec<_>>());
    }
    let has_dot = |path: &str| path.split('/').any(|step| step.starts_with('.'));
    let mut each = vec![latest, at_root];
    for one in std::iter::once(listed).chain(included) {
        let without_dots = but(&one, &has_dot);
        for one in [one, without_dots] {
            let without_lock = but(&one, &|path| path == LOCK);
            each.extend([one, without_lock]);
        }
    }
    each
}

/// `kept` with cargo's list of their hashes, for an archive with the hash `whole`. `None` when cargo has two of them under one name: it writes a
/// slash for each backslash.
fn with_sums(kept: &Kept, whole: &[u8; 32]) -> Option<Layout> {
    /// In the order that cargo's own JSON has: by name, in one line, with no blank.
    #[derive(Serialize)]
    struct Sums<'a> {
        files: BTreeMap<Cow<'a, str>, Hex<'a>>,
        package: Hex<'a>,
    }
    struct Hex<'a>(&'a [u8; 32]);
    impl Serialize for Hex<'_> {
        fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
            to.serialize_str(&hex_of(self.0))
        }
    }
    let mut sums = Sums {
        files: BTreeMap::new(),
        package: Hex(whole),
    };
    for (path, file) in kept {
        let name = match path.contains('\\') {
            true => Cow::from(path.replace('\\', "/")),
            false => Cow::from(*path),
        };
        let before = sums.files.insert(name, Hex(file.sha256()?));
        before.is_none().then_some(())?;
    }
    // Each can be as large as the files' names together, so none stays longer than it has to.
    let text = serde_json::to_string(&sums).ok()?;
    drop(sums);
    let made = File::made(text.as_bytes())?;
    drop(text);
    let files = kept.iter();
    let mut files: BTreeMap<_, _> = files
        .map(|(path, file)| ((*path).to_owned(), (*file).clone()))
        .collect();
    files.insert(SUMS.to_owned(), made);
    Some(Layout(files))
}

/// The folders of crates. One can be in another: anybody can write a list beside the folder that holds the crates, and no crate is to be passed over for
/// that.
fn tops<'a>(look: &Look<'a>) -> BTreeSet<&'a str> {
    let lists = look
        .entries()
        .filter(|(path, _)| Own::of(split(path).1) == Some(Own::List));
    let all = lists.map(|(path, _)| split(split(path).0).0);
    all.filter(|top| !top.is_empty()).collect()
}

/// The two files that make a folder a crate, in any case: where a disk ignores it cargo opens them so. As cargo leaves a crate they have their own names, so
/// one in another case is a difference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Own {
    List,
    Manifest,
}

impl Own {
    fn of(name: &str) -> Option<Own> {
        // Asked of every entry of a project.
        let is = |want: &str| folded(name) == folded(want);
        match name.bytes().next()? {
            b'.' if is(SUMS) => Some(Own::List),
            b'c' | b'C' if is(MANIFEST) => Some(Own::Manifest),
            _ => None,
        }
    }
}

/// The paths of these files in a crate. Of two that differ by case alone, that with cargo's own name.
#[derive(Debug, Default)]
struct Crate<'a> {
    list: Option<&'a str>,
    manifest: Option<&'a str>,
}

/// The hash of each archive that was looked at to choose one, by its path in cargo's home: none is hashed twice for that.
#[derive(Default)]
struct Hashes(Mutex<HashMap<String, Option<[u8; 32]>>>);

impl Hashes {
    /// The hash of the file at `path`. What is found when it is `late` is thrown away with all the rest.
    fn of(&self, caches: &Files, path: &str, late: &dyn Fn() -> bool) -> Option<[u8; 32]> {
        let mut all = self.0.lock().expect("no thread panics with it");
        if let Some(known) = all.get(path) {
            return *known;
        }
        let hash = hash_of(caches, path, late);
        all.insert(path.to_owned(), hash);
        hash
    }
}

type BySum<'a> = HashMap<(&'a str, [u8; 32]), Option<Package>>;

/// What is known of the crates of a project.
struct Tree<'a> {
    look: &'a Look<'a>,
    tops: BTreeSet<&'a str>,
    crates: BTreeMap<&'a str, Crate<'a>>,
    /// The lockfiles above the folders of crates, by their folder; `None` for one that is not as cargo writes one, or is not alone.
    locks: BTreeMap<&'a str, Option<Lock>>,
    /// The path of each that is alone, by the name it has: a disk that ignores case opens it as cargo's.
    paths: BTreeMap<&'a str, &'a str>,
    /// The name of the package whose manifest is beside a lockfile, by their folder.
    beside: BTreeMap<&'a str, String>,
    hashes: Hashes,
    /// The entry of the lockfile in a folder that has a hash, as [`Tree::by_sum`] gave it.
    by_sum: Mutex<BySum<'a>>,
}

impl<'a> Tree<'a> {
    fn read(look: &'a Look<'a>) -> Result<Tree<'a>, Incomplete> {
        let tops = tops(look);
        let above_all: BTreeSet<&str> = tops.iter().flat_map(|top| folders_above(top)).collect();
        let has_lock = |at: &&str| look.lockfiles_in(at, LOCK).next().is_some();
        let mut at: Vec<&str> = above_all.into_iter().filter(has_lock).collect();
        at.sort_by_key(|at| (!at.is_empty(), at.matches('/').count(), *at));
        let (mut locks, mut beside) = (BTreeMap::new(), BTreeMap::new());
        let mut paths = BTreeMap::new();
        let (mut bytes, mut files) = (MAX_LOCK, MAX_LOCKS);
        for at in at {
            if look.is_late() {
                return Err(Incomplete::OutOfTime);
            }
            let mut all = look.lockfiles_in(at, LOCK);
            let Some(path) = all.next().filter(|_| all.next().is_none()) else {
                locks.insert(at, None);
                continue;
            };
            let text = look.lockfile(path, &mut bytes, &mut files)?;
            let lock = text.and_then(|text| Lock::read(&text));
            let is_read = lock.is_some();
            locks.insert(at, lock);
            // Only of one that names something is it asked whose it is.
            if !is_read {
                continue;
            }
            paths.insert(at, path);
            let text = look.text(&join(at, MANIFEST), MAX_MANIFEST);
            let text = text.unwrap_or_default();
            if let Some(name) = Manifest::read(&text).and_then(|manifest| manifest.name) {
                beside.insert(at, name.to_owned());
            }
        }
        let mut tree = Tree {
            look,
            tops,
            crates: BTreeMap::new(),
            locks,
            paths,
            beside,
            hashes: Hashes::default(),
            by_sum: Mutex::default(),
        };
        tree.crates = tree.crates();
        match look.is_late() {
            true => Err(Incomplete::OutOfTime),
            false => Ok(tree),
        }
    }

    /// The folder of the lockfile that governs the crate at `folder`: the nearest one above the folder of crates it is in, whatever is there.
    fn lock_of(&self, folder: &str) -> Option<(&'a str, Option<&Lock>)> {
        let mut up = folders_above(split(folder).0);
        let (at, lock) = up.find_map(|up| self.locks.get_key_value(up))?;
        Some((at, lock.as_ref()))
    }

    /// What its manifest says that the crate is.
    fn declared(&self, one: &Crate) -> Option<Package> {
        declared(&self.look.text(one.manifest?, MAX_MANIFEST)?)
    }

    /// The crates: each folder right in one of [`Tree::tops`] that has cargo's list or a manifest, since a crate without its list is still one. Of one in another, the
    /// outer one is the crate when there is the archive to compare it with, and else only what holds the inner one.
    fn crates(&self) -> BTreeMap<&'a str, Crate<'a>> {
        let mut crates: BTreeMap<&str, Crate> = BTreeMap::new();
        for (path, _) in self.look.entries() {
            let (folder, name) = split(path);
            let Some(own) = Own::of(name).filter(|_| self.tops.contains(split(folder).0)) else {
                continue;
            };
            let one = crates.entry(folder).or_default();
            let place = match own {
                Own::List => &mut one.list,
                Own::Manifest => &mut one.manifest,
            };
            if place.is_none() || matches!(name, SUMS | MANIFEST) {
                *place = Some(path);
            }
        }
        let hold: HashSet<&str> = crates.keys().flat_map(|one| above(one)).collect();
        crates.retain(|folder, one| !hold.contains(folder) || self.is_compared(folder, one));
        crates
    }

    /// Whether the lockfile has the crate at `folder`, and a cache the archive with the hash that it has there.
    fn is_compared(&self, folder: &str, one: &Crate) -> bool {
        let is = || {
            let (at, lock) = self.lock_of(folder)?;
            let package = self.taken_for(at, lock?, folder, one, self.declared(one).as_ref())?;
            Some(self.is_here(lock?, &package))
        };
        is().unwrap_or(false)
    }

    /// Whether a cache has the archive of `package` with the hash that `lock` has for it.
    fn is_here(&self, lock: &Lock, package: &Package) -> bool {
        let sum = lock.get(package).and_then(|locked| locked.sum);
        sum.is_some_and(|sum| {
            let mut all = places_of(&self.look.files(), package).into_iter();
            all.any(|path| self.hash_of(&path) == Some(sum))
        })
    }

    /// The hash of the archive at `path` in cargo's home.
    fn hash_of(&self, path: &str) -> Option<[u8; 32]> {
        let late = || self.look.is_late();
        self.hashes.of(&self.look.files(), path, &late)
    }

    /// The package of `lock`, which is in `at`, that the crate at `folder` is taken for: the one its manifest declares, else the one its folder is named for, else
    /// the one that has the hash of cargo's list in it. The project names the folder, and writes the list, so an entry that there is an archive of comes before one
    /// that there is none of. That only chooses what the crate is compared with. Cargo itself goes by the manifest, and builds no crate whose list has
    /// another hash than the lockfile.
    fn taken_for(
        &self,
        at: &'a str,
        lock: &Lock,
        folder: &str,
        one: &Crate,
        declared: Option<&Package>,
    ) -> Option<Package> {
        if let Some(own) = declared.filter(|package| lock.has(package)) {
            return Some(own.clone());
        }
        let named = lock.named(split(folder).1);
        if { named.as_ref() }.is_some_and(|named| self.is_here(lock, named)) {
            return named;
        }
        let listed = self.listed(one).and_then(|sum| self.by_sum(at, lock, sum));
        let is_here = |listed: &Package| self.is_here(lock, listed);
        let has_sum = |named: &Package| lock.get(named).is_some_and(|locked| locked.sum.is_some());
        match (named, listed) {
            (Some(named), Some(listed)) if has_sum(&named) && !is_here(&listed) => Some(named),
            (named, listed) => listed.or(named),
        }
    }

    /// The entry of `lock`, which is in `at`, with the hash `sum`: the first that there is an archive of, else the first.
    fn by_sum(&self, at: &'a str, lock: &Lock, sum: [u8; 32]) -> Option<Package> {
        let mut known = self.by_sum.lock().expect("no thread panics with it");
        let of = || {
            let all = lock.with_sum(&sum);
            // What is found out of time is thrown away.
            let mut timely = all.iter().take_while(|_| !self.look.is_late());
            let here = timely.find(|one| self.is_here(lock, one));
            here.or(all.first()).cloned()
        };
        known.entry((at, sum)).or_insert_with(of).clone()
    }

    /// The hash that cargo's list in the crate has for its archive.
    fn listed(&self, one: &Crate) -> Option<[u8; 32]> {
        #[derive(Deserialize)]
        struct Listed {
            package: Option<String>,
        }
        let text = self.look.text(one.list?, MAX_LIST)?;
        let listed: Listed = serde_json::from_str(&text).ok()?;
        bytes_of(&listed.package?)
    }

    /// Whether no lockfile above the one in `at` says that this one does not govern its folder, or that `package` is another archive than `sum`.
    /// Cargo goes by the one of the outermost workspace. One that has not the package is of another project, but when it has the package that is in `at`
    /// for its own, or it is not known which one is there.
    fn is_alone(&self, at: &str, package: &Package, sum: [u8; 32]) -> bool {
        let agrees = |up: &str| match self.locks.get(up) {
            None => true,
            Some(None) => false,
            Some(Some(lock)) if lock.has(package) => {
                let locked = lock.get(package).filter(|_| !lock.has_other(package));
                locked.and_then(|locked| locked.sum) == Some(sum)
            }
            Some(Some(lock)) => {
                let own = self.beside.get(at);
                own.is_some_and(|own| !lock.has_local(own))
            }
        };
        at.is_empty() || folders_above(at).all(agrees)
    }

    /// The hashes that cargo's cached index of crates.io has for `package`: any at all says that cargo asked crates.io for it.
    fn asked_for(&self, package: &Package) -> Vec<[u8; 32]> {
        let Some(path) = path_of(&package.name) else {
            return Vec::new();
        };
        let of = |registry: &&str| {
            let path = format!("registry/index/{registry}/.cache/{path}");
            sum_in(&self.look.files().read(HOME, &path, MAX_INDEX)?, package)
        };
        OWN_FOLDERS.iter().filter_map(of).collect()
    }
}

impl Project for Tree<'_> {
    fn packages(&self) -> Vec<String> {
        { self.crates.keys() }
            .map(|one| (*one).to_owned())
            .collect()
    }

    fn holds(&self, path: &str) -> bool {
        self.tops.contains(path) && !above(path).any(|up| self.crates.contains_key(up))
    }

    /// Nothing is cargo's own work there. What is there and is no crate is a file like any other, and counted as loose.
    fn beside(
        &self,
        packages: &BTreeSet<String>,
        _: &dyn Fn() -> bool,
    ) -> Result<Beside, Incomplete> {
        let hold: HashSet<&str> = { self.tops.iter() }
            .flat_map(|top| above(top).chain([*top]))
            .collect();
        let loose = self.look.entries().map(|(path, _)| path).filter(|path| {
            let is_right_in = self.tops.contains(split(path).0) && !hold.contains(path);
            let is_crates = || above(path).chain([*path]).any(|up| packages.contains(up));
            is_right_in && !is_crates() && !self.look.is_tolerated(path)
        });
        Ok(Beside {
            loose: loose.map(str::to_owned).collect(),
            ..Beside::default()
        })
    }

    /// Which crate it is taken for says [`Tree::taken_for`].
    fn claim(&self, folder: &str) -> Claim {
        // One that is no crate has neither.
        let none = Crate::default();
        let one = self.crates.get(folder).unwrap_or(&none);
        let declared = self.declared(one);
        let name = split(folder).1;
        let (at, lock) = self.lock_of(folder).unzip();
        let lock = lock.flatten();
        let package = at.zip(lock);
        let package =
            package.and_then(|(at, lock)| self.taken_for(at, lock, folder, one, declared.as_ref()));
        let locked = lock.and_then(|lock| lock.get(package.as_ref()?));
        let is_twice = lock
            .zip(package.as_ref())
            .is_some_and(|(lock, package)| lock.has_other(package));
        let from = match is_twice {
            true => Some(Source::Elsewhere),
            false => locked.map(|locked| locked.source),
        };
        let doubts = doubts(
            name,
            declared.as_ref(),
            lock.is_some(),
            package.as_ref(),
            from,
        );
        let good = package.as_ref().filter(|package| CARGO.is_package(package));
        let from_crates_io = locked.is_some_and(|locked| locked.source == Source::CratesIo);
        let asked_for = good.filter(|_| from_crates_io);
        let asked_for = asked_for.map_or_else(Vec::new, |package| self.asked_for(package));
        let ask = match (good, locked) {
            (Some(package), _) if !asked_for.is_empty() => Ok(package.clone()),
            (_, Some(_)) if !from_crates_io => Err(NotAsked::Elsewhere),
            (None, Some(_)) => Err(NotAsked::NoName),
            _ => Err(NotAsked::NoEvidence),
        };
        let sum = locked.and_then(|locked| locked.sum);
        let named = package.as_ref().zip(sum);
        let reference = named.filter(|_| good.is_some()).and_then(|(package, sum)| {
            Some(Reference::Archive {
                package: package.clone(),
                at: archive_of(&self.look.files(), package, sum, &|path| self.hash_of(path))?,
                hash: Hash::Sha256(sum),
                integrity: format!("sha256:{}", hex_of(&sum)),
            })
        });
        let lock = at
            .zip(named)
            // Of two entries it is not known which one the folder is.
            .filter(|(at, (package, sum))| !is_twice && self.is_alone(at, package, *sum));
        let lock = lock.and_then(|(at, (package, sum))| {
            Some(Named {
                path: (*self.paths.get(at)?).to_owned(),
                package: package.clone(),
                hash: Hash::Sha256(sum),
            })
        });
        Claim {
            from_host: sum.is_some_and(|sum| asked_for.contains(&sum)),
            declared,
            lockfile: package,
            ask,
            ask_as_reference: None,
            at_host: from_crates_io,
            doubts,
            reference,
            lock,
        }
    }
}

/// What the manifest `text` says the crate is.
fn declared(text: &str) -> Option<Package> {
    let manifest = Manifest::read(text)?;
    let short = |text: &&str| text.len() <= MAX_CLAIM;
    Some(Package {
        name: manifest.name.filter(short)?.to_owned(),
        version: manifest.version.filter(short)?.to_owned(),
    })
}

/// What does not agree about who the crate in the folder `name` is. `package` is the one it is taken for, and `from` where the lockfile has that
/// from: elsewhere too when it has it twice.
fn doubts(
    name: &str,
    declared: Option<&Package>,
    has_lock: bool,
    package: Option<&Package>,
    from: Option<Source>,
) -> Vec<PackageDoubt> {
    let mut why = Vec::new();
    match from {
        None if has_lock => why.push(PackageDoubt::NotInLockfile),
        Some(from) if from != Source::CratesIo => why.push(PackageDoubt::OtherSource),
        _ => {}
    }
    let Some(declared) = declared else {
        why.push(PackageDoubt::NoName);
        return why;
    };
    let is_folders = name.strip_prefix(&declared.name[..]).is_some_and(|rest| {
        rest.is_empty() || rest.strip_prefix('-') == Some(&declared.version[..])
    });
    if !is_folders || package.is_some_and(|package| package.name != declared.name) {
        why.push(PackageDoubt::OtherName);
    }
    let is_other =
        |package: &Package| package.name == declared.name && package.version != declared.version;
    if package.is_some_and(is_other) {
        why.push(PackageDoubt::OtherVersion);
    }
    why
}

/// The home of cargo of this user, by the variable cargo reads, else in the home directory.
fn home() -> Option<PathBuf> {
    let set = std::env::var_os("CARGO_HOME").filter(|home| !home.is_empty());
    set.map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".cargo")))
        .filter(|path| path.is_absolute())
}

/// Where cargo's cache has the archive of `package` with the hash `sum`, from whichever registry. Of one alone the hash is not looked at: who opens it does.
/// `hash_of` gives that of a file in cargo's home. `None` when there is none, and for what is no name or no version of a crate.
fn archive_of(
    caches: &Files,
    package: &Package,
    sum: [u8; 32],
    hash_of: &dyn Fn(&str) -> Option<[u8; 32]>,
) -> Option<Place> {
    let mut places = places_of(caches, package);
    let nth = match places.len() {
        1 => 0,
        _ => { places.iter() }.position(|path| hash_of(path) == Some(sum))?,
    };
    Some(Place::Cache(HOME, places.swap_remove(nth)))
}

/// The paths in cargo's home that can have the archive of `package`, one for each registry that has a file of that name, crates.io's first. None for what is no
/// name or no version of a crate.
fn places_of(caches: &Files, package: &Package) -> Vec<String> {
    if !CARGO.is_package(package) {
        return Vec::new();
    }
    let Package { name, version } = package;
    let registries = registries(caches).into_iter();
    let places =
        registries.map(|registry| format!("registry/cache/{registry}/{name}-{version}.crate"));
    let is_there = |path: &String| caches.reader(HOME, path, MAX_ARCHIVE).is_some();
    places.filter(is_there).collect()
}

/// The hash of the file at `path` in cargo's home; `None` when there is none of a size that is read, and when it is `late`.
fn hash_of(caches: &Files, path: &str, late: &dyn Fn() -> bool) -> Option<[u8; 32]> {
    let mut file = caches.reader(HOME, path, MAX_ARCHIVE)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0; 128 * 1024];
    loop {
        match file.read(&mut buf).ok()? {
            0 => return Some(hasher.finalize().into()),
            _ if late() => return None,
            n => hasher.update(&buf[..n]),
        }
    }
}

/// The names of the folders that cargo keeps for the archives of its registries: crates.io's first, then by name.
fn registries(files: &Files) -> Vec<String> {
    let home = files.caches.get(HOME).and_then(Option::as_ref);
    let all = home.and_then(|home| std::fs::read_dir(home.join("registry/cache")).ok());
    let all = all.into_iter().flatten().take(MAX_LISTED).flatten();
    let names = all.filter_map(|entry| entry.file_name().into_string().ok());
    let mut names: Vec<String> = names.filter(|name| is_registry(name)).collect();
    names.sort_by_cached_key(|name| (!OWN_FOLDERS.contains(&&name[..]), name.clone()));
    names.truncate(MAX_REGISTRIES);
    names
}

/// Whether a folder of cargo's home with the name `folder` is a registry's: the host, a dash and 16 hex digits.
fn is_registry(folder: &str) -> bool {
    let (host, hash) = folder.rsplit_once('-').unwrap_or_default();
    !host.is_empty() && hash.len() == 16 && hash.bytes().all(is_hex)
}

/// The folders above `path`, from the inside out, and last the root.
fn folders_above(path: &str) -> impl Iterator<Item = &str> {
    above(path).chain([""])
}

fn join(folder: &str, name: &str) -> String {
    match folder {
        "" => name.to_owned(),
        _ => format!("{folder}/{name}"),
    }
}

/// Whether crates.io takes `name` for a crate.
fn is_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_".contains(&b);
    name.len() <= MAX_NAME
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(plain)
}

/// Whether `version` is three numbers, and what can follow them.
pub(super) fn is_version(version: &str) -> bool {
    let is_number = |text: &str| {
        let is_plain = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        is_plain && (text == "0" || !text.starts_with('0'))
    };
    let is_text = |text: &str| {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
        { text.split('.') }.all(|part| !part.is_empty() && part.bytes().all(plain))
    };
    let (rest, build) = version.split_once('+').unzip();
    let rest = rest.unwrap_or(version);
    let (numbers, before) = rest.split_once('-').unzip();
    let numbers: Vec<&str> = numbers.unwrap_or(rest).split('.').collect();
    version.len() <= MAX_CLAIM
        && numbers.len() == 3
        && numbers.iter().all(|number| is_number(number))
        && [before, build].into_iter().flatten().all(is_text)
}

fn is_hex(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes of a SHA-256 as cargo writes one: 64 digits, no letter a capital.
fn bytes_of(hex: &str) -> Option<[u8; 32]> {
    (hex.len() == 64 && hex.bytes().all(is_hex)).then_some(())?;
    let mut bytes = [0; 32];
    for (n, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * n..2 * n + 2], 16).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
pub(crate) mod tests;
