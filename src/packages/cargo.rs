// SPDX-License-Identifier: Apache-2.0
//! Cargo's crates, as `cargo vendor` leaves them in a folder of the project.
//!
//! The archive is the `.crate` of that name and version in cargo's own cache on this machine, from whichever registry, and its hash is the one that
//! `Cargo.lock` has. What cargo writes beside the files of a crate is made anew from the archive: nothing in the one that is there is believed.
//! Cargo's cached index of crates.io says besides which names it asked that host for before.

mod index;
mod written;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;

use serde::Serialize;

use super::archive::{Archive, File, MAX_ARCHIVE, Wants};
use super::cache::Files;
use super::compare::MAX_CLAIM;
use super::{
    Adapter, Beside, Claim, Hash, Host, Layout, Layouts, Lock as Named, Look, NotAsked, Package,
    Place, Project, Reference, above, folded,
};
use crate::stage::tree::{Kind, split};
use crate::state::{Incomplete, PackageDoubt};
use index::{CratesIo, INDEX, path_of, sum_in};
use written::{Lock, Locked, Manifest, Source};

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
/// The most lockfiles read, those nearest the root.
const MAX_LOCKS: usize = 64;
/// The most registries of each kind that are looked in, and the most entries that are looked at to find them.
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
    fn tops(&self, look: &Look) -> Vec<String> {
        tops(look).into_iter().map(str::to_owned).collect()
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
        let mut met = HashSet::new();
        let mut layouts = Vec::new();
        for kept in vendored(archive) {
            if met.insert(kept.keys().copied().collect::<Vec<_>>()) {
                layouts.extend(with_sums(&kept, whole));
            }
        }
        Box::new(layouts.into_iter())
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

/// The files of `archive` that `cargo vendor` leaves in the folder of a crate, for each way it can. `.cargo-ok` is cargo's own, and never unpacked.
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
fn vendored(archive: &Archive) -> Vec<Kept<'_>> {
    let files = archive.files().iter();
    let mut all: Kept = files.map(|(path, file)| (&path[..], file)).collect();
    all.retain(|path, _| split(path).1 != ".cargo-ok");
    let is_gits = |name: &str| matches!(name, ".gitignore" | ".gitattributes" | ".git");
    let is_in_git = |path: &str| path.split('/').any(|step| step == ".git");
    let latest = but(&all, &|path| is_gits(split(path).1) || is_in_git(path));
    let at_root = but(&all, &is_gits);
    let inner = at_root
        .keys()
        .filter_map(|path| path.strip_suffix(MANIFEST));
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

/// Those of `files` that are not `out`.
fn but<'a>(files: &Kept<'a>, out: &dyn Fn(&str) -> bool) -> Kept<'a> {
    let kept = files.iter().filter(|(path, _)| !out(path));
    kept.map(|(path, file)| (*path, *file)).collect()
}

/// `kept` with cargo's list of their hashes, for an archive with the hash `whole`. `None` when cargo has two of them under one name: it writes a
/// slash for each backslash.
fn with_sums(kept: &Kept, whole: &[u8; 32]) -> Option<Layout> {
    /// In the order that cargo's own JSON has: by name, in one line, with no blank.
    #[derive(Serialize)]
    struct Sums {
        files: BTreeMap<String, String>,
        package: String,
    }
    let mut sums = Sums {
        files: BTreeMap::new(),
        package: hex_of(whole),
    };
    for (path, file) in kept {
        let name = path.replace('\\', "/");
        let before = sums.files.insert(name, hex_of(file.sha256()?));
        before.is_none().then_some(())?;
    }
    let files = kept.iter();
    let mut files: BTreeMap<_, _> = files
        .map(|(path, file)| ((*path).to_owned(), (*file).clone()))
        .collect();
    let sums = serde_json::to_string(&sums).ok()?;
    files.insert(SUMS.to_owned(), File::made(sums.as_bytes())?);
    Some(Layout(files))
}

/// The folders of crates. One can be in another: anybody can write a list beside the folder that holds the crates, and no crate is to be passed over for
/// that.
fn tops<'a>(look: &Look<'a>) -> BTreeSet<&'a str> {
    let lists = look.entries().filter(|(path, _)| split(path).1 == SUMS);
    let all = lists.map(|(path, _)| split(split(path).0).0);
    all.filter(|top| !top.is_empty()).collect()
}

/// What is known of the crates of a project.
struct Tree<'a> {
    look: &'a Look<'a>,
    tops: BTreeSet<&'a str>,
    crates: BTreeSet<&'a str>,
    /// The lockfiles above the folders of crates, by their folder; `None` for one that is not read as cargo writes one, or is not alone.
    locks: BTreeMap<&'a str, Option<Lock>>,
    /// The name of the package whose manifest is beside a lockfile, by their folder.
    beside: BTreeMap<&'a str, String>,
    /// The folders in cargo's home that have crates.io's index.
    indexes: Vec<String>,
}

impl<'a> Tree<'a> {
    fn read(look: &'a Look<'a>) -> Result<Tree<'a>, Incomplete> {
        let tops = tops(look);
        let above_all: BTreeSet<&str> = tops.iter().flat_map(|top| folders_above(top)).collect();
        let has_lock = |at: &&str| look.lockfiles_in(at, LOCK).next().is_some();
        let mut at: Vec<&str> = above_all.into_iter().filter(has_lock).collect();
        at.sort_by_key(|at| (!at.is_empty(), at.matches('/').count(), *at));
        let (mut locks, mut beside) = (BTreeMap::new(), BTreeMap::new());
        let mut left = MAX_LOCK;
        for (n, at) in at.into_iter().enumerate() {
            if look.is_late() {
                return Err(Incomplete::OutOfTime);
            }
            let path = join(at, LOCK);
            let is_file = matches!(look.kind(&path), Some(Kind::File { .. }));
            let is_good = is_file && look.lockfiles_in(at, LOCK).all(|other| other == path);
            let text = (is_good && n < MAX_LOCKS).then(|| look.text(&path, left));
            let text = text.flatten();
            left -= text.as_ref().map_or(0, |text| text.len() as u64);
            locks.insert(at, text.and_then(|text| Lock::read(&text)));
            let text = (n < MAX_LOCKS).then(|| look.text(&join(at, MANIFEST), MAX_MANIFEST));
            let text = text.flatten().unwrap_or_default();
            if let Some(name) = Manifest::read(&text).and_then(|manifest| manifest.name) {
                beside.insert(at, name.to_owned());
            }
        }
        let files = look.files();
        let mut indexes = registries(&files, "index");
        indexes.retain(|name| host_of(name) == Some(INDEX));
        let mut tree = Tree {
            look,
            tops,
            crates: BTreeSet::new(),
            locks,
            beside,
            indexes,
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

    fn declared(&self, folder: &str) -> Option<Package> {
        declared(&self.look.text(&join(folder, MANIFEST), MAX_MANIFEST)?)
    }

    /// The crates: each folder right in one of [`Tree::tops`] that has cargo's list or a manifest, since a crate without its list is still one. Of one in another, the
    /// outer one is the crate when there is an archive to compare it with, and else only what holds the inner one.
    fn crates(&self) -> BTreeSet<&'a str> {
        let entries = self.look.entries().map(|(path, _)| split(path));
        let folders = entries.filter(|(folder, name)| {
            matches!(*name, SUMS | MANIFEST) && self.tops.contains(split(folder).0)
        });
        let folders: BTreeSet<&str> = folders.map(|(folder, _)| folder).collect();
        let hold: HashSet<&str> = folders.iter().flat_map(|one| above(one)).collect();
        let is_one = |folder: &&str| !hold.contains(folder) || self.is_compared(folder);
        folders.iter().copied().filter(is_one).collect()
    }

    /// Whether the lockfile has the crate at `folder`, by its manifest or its name, and a cache its archive.
    fn is_compared(&self, folder: &str) -> bool {
        let archive = || {
            // What is found out of time is thrown away.
            (!self.look.is_late()).then_some(())?;
            let (_, lock) = self.lock_of(folder)?;
            let package = taken_for(lock?, self.declared(folder).as_ref(), split(folder).1)?;
            lock?.get(&package)?.sum?;
            archive_of(&self.look.files(), &package)
        };
        archive().is_some()
    }

    /// Whether no lockfile above the one in `at` says that this one does not govern its folder, or that `package` is another archive than `sum`.
    /// Cargo goes by the one of the outermost workspace. One that has not the package is of another project, but when it has the package that is in `at`
    /// for its own, or it is not known which one is there.
    fn is_alone(&self, at: &str, package: &Package, sum: [u8; 32]) -> bool {
        let agrees = |up: &str| match self.locks.get(up) {
            None => true,
            Some(None) => false,
            Some(Some(lock)) if lock.has(package) => {
                lock.get(package).and_then(|locked| locked.sum) == Some(sum)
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
        let of = |registry: &String| {
            let path = format!("registry/index/{registry}/.cache/{path}");
            sum_in(&self.look.files().read(HOME, &path, MAX_INDEX)?, package)
        };
        self.indexes.iter().filter_map(of).collect()
    }
}

impl Project for Tree<'_> {
    fn packages(&self) -> Vec<String> {
        { self.crates.iter() }
            .map(|one| (*one).to_owned())
            .collect()
    }

    fn holds(&self, path: &str) -> bool {
        self.tops.contains(path) && !above(path).any(|up| self.crates.contains(up))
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

    /// The crate is the one its manifest declares when the lockfile has that, else the one that the name of its folder says.
    fn claim(&self, folder: &str) -> Claim {
        let declared = self.declared(folder);
        let name = split(folder).1;
        let (at, lock) = self.lock_of(folder).unzip();
        let lock = lock.flatten();
        let package = lock.and_then(|lock| taken_for(lock, declared.as_ref(), name));
        let locked = lock.and_then(|lock| lock.get(package.as_ref()?));
        let doubts = doubts(
            name,
            declared.as_ref(),
            lock.is_some(),
            package.as_ref(),
            locked,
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
                at: archive_of(&self.look.files(), package)?,
                hash: Hash::Sha256(sum),
                integrity: format!("sha256:{}", hex_of(&sum)),
            })
        });
        let lock = at
            .zip(named)
            .filter(|(at, (package, sum))| self.is_alone(at, package, *sum));
        let lock = lock.map(|(at, (package, sum))| Named {
            path: join(at, LOCK),
            package: package.clone(),
            hash: Hash::Sha256(sum),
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

/// The package of `lock` that the crate in the folder `name` is taken for.
fn taken_for(lock: &Lock, declared: Option<&Package>, name: &str) -> Option<Package> {
    let own = declared.filter(|package| lock.has(package)).cloned();
    own.or_else(|| lock.named(name))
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

/// What does not agree about who the crate in the folder `name` is. `package` is the one it is taken for, and `locked` what the lockfile has of that.
fn doubts(
    name: &str,
    declared: Option<&Package>,
    has_lock: bool,
    package: Option<&Package>,
    locked: Option<&Locked>,
) -> Vec<PackageDoubt> {
    let mut why = Vec::new();
    match locked {
        None if has_lock => why.push(PackageDoubt::NotInLockfile),
        Some(locked) if locked.source != Source::CratesIo => why.push(PackageDoubt::OtherSource),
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

/// Where cargo's cache has the archive of `package`: the first of the registries that has one, crates.io's before the others. That it is the right one is
/// not checked. `None` when there is none, and for what is no name or no version of a crate.
fn archive_of(caches: &Files, package: &Package) -> Option<Place> {
    CARGO.is_package(package).then_some(())?;
    let Package { name, version } = package;
    let registries = registries(caches, "cache").into_iter();
    let mut places =
        registries.map(|registry| format!("registry/cache/{registry}/{name}-{version}.crate"));
    let is_there = |path: &String| caches.reader(HOME, path, MAX_ARCHIVE).is_some();
    Some(Place::Cache(HOME, places.find(is_there)?))
}

/// The names of the folders that cargo keeps for its registries in `kind`, a folder of `registry` in its home: crates.io's first, then by name.
fn registries(files: &Files, kind: &str) -> Vec<String> {
    let home = files.0.get(HOME).and_then(Option::as_ref);
    let all = home.and_then(|home| std::fs::read_dir(home.join("registry").join(kind)).ok());
    let all = all.into_iter().flatten().take(MAX_LISTED).flatten();
    let names = all.filter_map(|entry| entry.file_name().into_string().ok());
    let mut names: Vec<String> = names.filter(|name| host_of(name).is_some()).collect();
    names.sort_by_cached_key(|name| (host_of(name) != Some(INDEX), name.clone()));
    names.truncate(MAX_REGISTRIES);
    names
}

/// The host of the registry whose folder has the name `folder`: all but a dash and 16 hex digits at its end.
fn host_of(folder: &str) -> Option<&str> {
    let (host, hash) = folder.rsplit_once('-')?;
    let is_hash = hash.len() == 16 && hash.bytes().all(is_hex);
    (is_hash && !host.is_empty()).then_some(host)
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
fn is_version(version: &str) -> bool {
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
