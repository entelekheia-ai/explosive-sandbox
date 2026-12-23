// SPDX-License-Identifier: Apache-2.0
//! The installed npm packages, each compared with the archive that was published.
//!
//! The project says what a folder is: its lockfile and the package's own manifest. Neither is believed. The archive is
//! the one npm keeps in the user's cache, where npm's own index says that it came from the public registry under that
//! name and version, and its SHA-512 is checked. That is as good as npm was when it fetched it: a project's `.npmrc`
//! can send npm through a proxy that answers for the registry. Nothing is downloaded and nothing is written: the archive
//! is read as a stream, within bounds.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use sha2::{Digest, Sha256, Sha512};

use crate::pnpm::{self, Registries};
use crate::stage::tree::{Blob, Entries, Id, Kind, folder_of, in_git, object, split};
use crate::state::{
    Incomplete, NpmSetting, PackageAltered, PackageDifference, PackageDoubt, PackageDoubted,
    PackageLinked, PathDifference,
};

/// The lockfile. The nearest one above a package's outermost `node_modules` speaks for it.
const LOCK: &str = "package-lock.json";
/// The most bytes read of all of them, of a package's manifest, and of an entry of npm's index.
const MAX_LOCK: u64 = 32 << 20;
const MAX_MANIFEST: u64 = 1 << 20;
const MAX_INDEX: u64 = 4 << 20;
/// The largest archive read, the most it may unpack to, and the most files in it.
pub(crate) const MAX_ARCHIVE: u64 = 256 << 20;
const MAX_UNPACKED: u64 = 1 << 30;
const MAX_FILES: usize = 100_000;
/// The most bytes of a header that extends another, and of a path.
const MAX_HEADER: u64 = 64 * 1024;
const MAX_PATH: usize = 4096;
/// The most folders on the way to a file of an archive, and the most bytes their names take together.
const MAX_DEPTH: usize = 64;
const MAX_NAMES: usize = 32 << 20;
/// The most lockfiles read, those nearest the root.
const MAX_LOCKS: usize = 64;
/// The most differences listed for one package.
const MAX_DIFFERENCES: usize = 50;
/// The longest name, and the longest version, that is taken.
const MAX_CLAIM: usize = 256;
const MAX_THREADS: usize = 8;
/// The registry that `pkg:npm/` names.
pub(crate) const REGISTRY: &str = "https://registry.npmjs.org";
const MODULES: &str = "node_modules";
/// Where pnpm keeps the packages, in the `node_modules` at the root.
const PNPM: &str = ".pnpm";
/// The most bytes of a script pnpm makes of a command, and the most links followed to the file it runs.
const MAX_SCRIPT: u64 = 64 * 1024;
/// The most bytes read of what pnpm keeps of the registry's word on a package, for all its versions.
const MAX_RECORD: u64 = 64 << 20;
const MAX_LINKS: usize = 16;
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

/// A SHA-512.
pub(crate) type Hash = [u8; 64];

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

/// What is known of the folder of a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Its files are those of the copy npm's cache has of the published archive, all of them and no other.
    Intact,
    /// They are not.
    Altered,
    /// The lockfile has it from the public registry, and there is no published archive at hand to compare with: who has one can.
    Claimed,
    /// There is none, and it is from elsewhere, or it is not known from where.
    Unconfirmed,
}

#[derive(Debug, Clone)]
pub(crate) struct Installed {
    pub standing: Standing,
    /// What the package is, by the registry, when it is as that copy; what its manifest says when not.
    pub package: Option<Package>,
    pub altered: Option<PackageAltered>,
    pub doubted: Option<PackageDoubted>,
}

/// What a lockfile says, by the package's folder, of the folders the stage has. Only one of version 2 or later says so.
#[derive(Default)]
struct Lock {
    packages: HashMap<String, Locked>,
}

impl Lock {
    /// Reads `text`, keeping only what is of a folder or link that `is_there`: a lockfile can have any number more.
    fn read(text: &str, is_there: &dyn Fn(&str) -> bool) -> Option<Lock> {
        let mut lock = Lock::default();
        let mut json = serde_json::Deserializer::from_str(text);
        let whole = Whole {
            is_there,
            lock: &mut lock,
        };
        whole.deserialize(&mut json).ok()?;
        json.end().ok()?;
        Some(lock)
    }
}

struct Whole<'a> {
    is_there: &'a dyn Fn(&str) -> bool,
    lock: &'a mut Lock,
}

impl<'de> DeserializeSeed<'de> for Whole<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Whole<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a lockfile")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            if key == "packages" {
                let packages = Packages {
                    is_there: self.is_there,
                    lock: self.lock,
                };
                map.next_value_seed(packages)?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

struct Packages<'a> {
    is_there: &'a dyn Fn(&str) -> bool,
    lock: &'a mut Lock,
}

impl<'de> DeserializeSeed<'de> for Packages<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Packages<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the packages of a lockfile")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(folder) = map.next_key::<String>()? {
            if (self.is_there)(&folder) {
                let locked = map.next_value()?;
                self.lock.packages.insert(folder, locked);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

/// What the lockfile says of one folder.
#[derive(Default, Deserialize)]
struct Locked {
    /// Only when it is not the folder's.
    name: Option<String>,
    version: Option<String>,
    resolved: Option<String>,
    integrity: Option<String>,
    #[serde(default)]
    link: bool,
}

/// The parts of a manifest that are read.
#[derive(Deserialize)]
struct Manifest {
    name: Option<String>,
    version: Option<String>,
    bin: Option<serde_json::Value>,
    directories: Option<serde_json::Value>,
}

/// What reads a stage: the text of a file up to a size.
pub(crate) type Text<'a> = &'a (dyn Fn(&str, u64) -> Option<String> + Sync);

/// What is known of the packages of a stage.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub packages: BTreeMap<String, Installed>,
    /// What Node can load as a package, or in the place of one, and is no package's folder: a file or a link in a
    /// `node_modules`, a folder whose name starts with a dot, or Yarn's table of packages kept elsewhere.
    pub loose: Vec<String>,
    /// The links in a `node_modules` that the lockfile has as links to a folder of the project, whose manifest has the
    /// link's name: npm's workspaces.
    pub linked: Vec<PackageLinked>,
    /// What is known to be npm's or pnpm's own work beside the packages, and is no package: links to the folder of a package under its
    /// name, and in a `.bin` the links and the scripts for the commands of packages. Whatever is not here, nor a package, nor linked is
    /// a file like any other.
    pub placed: HashSet<String>,
    /// The settings in the project's `.npmrc` files by which npm can have been given another archive than the registry's.
    pub npmrc: Vec<NpmSetting>,
}

/// The caches of the installers on this machine.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Caches<'a> {
    pub npm: Option<&'a Path>,
    pub pnpm: Option<&'a Path>,
}

/// The stage the packages are in.
pub(crate) struct Stage<'a> {
    pub entries: &'a Entries,
    pub ids: &'a HashMap<String, Id>,
    /// The paths a mask removed from it.
    pub masked: &'a [String],
    /// The files that are let through ([`is_tolerated`]).
    pub tolerated: &'a HashSet<String>,
    pub text: Text<'a>,
    /// The text of the target of a link.
    pub target: &'a dyn Fn(&str) -> Option<String>,
}

/// The package folder `path` is or is in, the innermost one. A name that starts with a dot, `.bin` for one, is npm's own
/// and no package's. Packages are installed in the `node_modules` of the project's folders and in the one at the root of a
/// package: any deeper in a package came with it, and is a folder of its own files.
pub(crate) fn owner(path: &str) -> Option<&str> {
    let mut package = None;
    let mut ends = path
        .match_indices('/')
        .map(|(at, _)| at)
        .chain([path.len()]);
    let mut start = 0;
    while let Some(end) = ends.next() {
        let step = &path[start..end];
        start = end + 1;
        if step != MODULES {
            if package.is_some() {
                return package;
            }
            continue;
        }
        let Some(first) = ends.next() else {
            return package;
        };
        let name = &path[start..first];
        start = first + 1;
        package = if name.starts_with('.') {
            None
        } else if name.starts_with('@') {
            let end = ends.next()?;
            start = end + 1;
            Some(&path[..end])
        } else {
            Some(&path[..first])
        };
    }
    package
}

/// The folder of the lockfile that speaks for the package at `folder`, among those of `locks`.
fn lock_of<'a, L>(locks: &'a BTreeMap<String, L>, folder: &str) -> Option<(&'a str, &'a L)> {
    let mut above = match folder.find("/node_modules/") {
        Some(at) => &folder[..at],
        None => "",
    };
    loop {
        if let Some((at, lock)) = locks.get_key_value(above) {
            return Some((at, lock));
        }
        if above.is_empty() {
            return None;
        }
        above = split(above).0;
    }
}

/// Whether `rest`, a path in a package, belongs to what is installed in it.
/// Whether `rest`, a path in a package, is of what is installed in it.
pub(crate) fn is_nested(rest: &str) -> bool {
    rest.split('/').next() == Some(MODULES)
}

/// Whether `path` is in a `node_modules`, or is one.
fn in_modules(path: &str) -> bool {
    path.split('/').any(|step| step == MODULES)
}

/// npm's cache of this user, by the variable npm reads, else in the home directory.
pub(crate) fn npm_cache() -> Option<PathBuf> {
    let set = ["npm_config_cache", "NPM_CONFIG_CACHE"]
        .iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from);
    set.or_else(|| Some(std::env::home_dir()?.join(".npm")))
        .filter(|path| path.is_absolute())
}

/// Every package folder of `stage`, compared with what npm's cache has of it, and what is loose beside them. A list
/// that depended on the time would tell the same files apart, so it is an error when `late()`, and when `cancelled()`.
pub(crate) fn inspect(
    stage: &Stage,
    caches: Caches,
    late: &(dyn Fn() -> bool + Sync),
    cancelled: &dyn Fn() -> bool,
) -> Result<Found, Incomplete> {
    let stop = AtomicBool::new(false);
    let late = &|| late() || stop.load(Ordering::Relaxed);
    let mut contents: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (path, entry) in stage.entries.iter().filter(|(path, _)| !in_git(path)) {
        let Some(folder) = owner(path) else {
            continue;
        };
        if folder == path {
            if entry.kind == Kind::Dir {
                contents.entry(folder).or_default();
            }
        } else if let Some(files) = contents.get_mut(folder) {
            files.push((path, &path[folder.len() + 1..]));
        }
    }
    let mut at: Vec<&str> = stage
        .entries
        .iter()
        .filter(|(path, e)| split(path).1 == LOCK && matches!(e.kind, Kind::File { .. }))
        .map(|(path, _)| path.as_str())
        .filter(|path| !in_git(path) && !in_modules(path))
        .collect();
    at.sort_by_key(|path| (path.matches('/').count(), *path));
    let mut locks = BTreeMap::new();
    let mut left = MAX_LOCK;
    for path in at.into_iter().take(MAX_LOCKS) {
        if late() {
            return Err(Incomplete::OutOfTime);
        }
        let Some(text) = (stage.text)(path, left) else {
            continue;
        };
        left -= text.len() as u64;
        let above = split(path).0;
        let is_there = |folder: &str| {
            let path = join(above, folder);
            owner(&path) == Some(&path) && stage.entries.contains_key(&path)
        };
        if let Some(lock) = Lock::read(&text, &is_there) {
            locks.insert(above.to_owned(), lock);
        }
    }
    let npmrc = npm_settings(stage);
    let locks = Locks {
        npm: locks,
        pnpm: pnpm_locks(stage, &mut left),
        registries: registries(stage),
        npm_elsewhere: npmrc
            .iter()
            .any(|s| matches!(s, NpmSetting::Registry | NpmSetting::OtherFile)),
    };
    let Beside {
        loose,
        linked,
        placed,
    } = beside(stage, &contents, &locks, &|| late() || cancelled())?;
    let (stage_of, folders) = (Shared::of(stage), contents.into_iter().collect::<Vec<_>>());
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = threads.min(MAX_THREADS).min(folders.len());
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some((folder, files)) = folders.get(next.fetch_add(1, Ordering::Relaxed)) {
            if late() {
                return Err(Incomplete::OutOfTime);
            }
            let one = inspect_one(&stage_of, caches, &locks, folder, files, late)?;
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
        packages.map(|packages| Found {
            packages,
            loose,
            linked,
            placed,
            npmrc,
        })
    })
}

/// The lockfiles of a stage, by their folder.
struct Locks {
    npm: BTreeMap<String, Lock>,
    pnpm: pnpm::Locks,
    /// Where pnpm installed from, by the `node_modules` it installed in.
    registries: BTreeMap<String, Registries>,
    /// Whether the project sends npm to another registry: the lockfile can then have the public address for a package of that one.
    npm_elsewhere: bool,
}

/// The files of the project's own folders with this name, those nearest the root first.
fn named<'a>(stage: &Stage<'a>, is: impl Fn(&str) -> bool) -> Vec<&'a str> {
    let files = stage.entries.iter().filter(|(path, e)| {
        is(split(path).1) && e.kind != Kind::Dir && !in_git(path) && !in_modules(path)
    });
    let mut files: Vec<_> = files.map(|(path, _)| path.as_str()).collect();
    files.sort_by_key(|path| (path.matches('/').count(), *path));
    files
}

fn pnpm_locks(stage: &Stage, left: &mut u64) -> pnpm::Locks {
    let mut locks = BTreeMap::new();
    for path in named(stage, |name| name == pnpm::LOCK)
        .into_iter()
        .take(MAX_LOCKS)
    {
        let Some(text) = (stage.text)(path, *left) else {
            continue;
        };
        *left -= text.len() as u64;
        if let Some(lock) = pnpm::locked(&text) {
            locks.insert(split(path).0.to_owned(), lock);
        }
    }
    locks
}

/// What pnpm keeps of each installation in the project's own folders.
fn registries(stage: &Stage) -> BTreeMap<String, Registries> {
    let files = stage.entries.keys().filter(|path| {
        let (folder, name) = split(path);
        name == pnpm::MODULES_FILE && outermost(folder) == Some(folder) && !in_git(path)
    });
    let read = |path: &String| {
        let text = (stage.text)(path, MAX_LOCK)?;
        Some((split(path).0.to_owned(), Registries::read(&text)))
    };
    files.take(MAX_LOCKS).filter_map(read).collect()
}

/// The first `node_modules` on the way to `path`, or `path` itself.
fn outermost(path: &str) -> Option<&str> {
    let ends = path.match_indices('/').map(|(end, _)| end);
    let mut above = ends.chain([path.len()]).map(|end| &path[..end]);
    above.find(|above| split(above).1 == MODULES)
}

/// The path of `path` from the folder `above` it.
fn key_in<'a>(above: &str, path: &'a str) -> &'a str {
    if above.is_empty() {
        path
    } else {
        &path[above.len() + 1..]
    }
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// The path that `target`, the text of the link at `path`, leads to; `None` when it is
/// absolute or leaves the project, and when it goes up again after a name: that could be a link too, and up from where
/// it leads. npm writes none so.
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

/// What is beside the packages of a stage: [`Found::loose`], [`Found::linked`] and [`Found::placed`].
#[derive(Default)]
struct Beside {
    loose: Vec<String>,
    linked: Vec<PackageLinked>,
    placed: HashSet<String>,
}

/// What Node can load beside the packages of `stage`, whose folders are `packages`. npm's own list in a `node_modules` is neither, nor are its links in `.bin` to a command that
/// a package declares by that name. An entry of the stage is never reached through a link, so what a link leads to is looked up as it is.
fn beside(
    stage: &Stage,
    packages: &BTreeMap<&str, Vec<(&str, &str)>>,
    locks: &Locks,
    late: &dyn Fn() -> bool,
) -> Result<Beside, Incomplete> {
    // Of the packages, each read once.
    let mut manifests: HashMap<String, Option<Manifest>> = HashMap::new();
    let mut in_manifest = |folder: &str, is: &dyn Fn(&Manifest) -> bool| {
        let manifest = manifests.entry(folder.to_owned()).or_insert_with(|| {
            let text = (stage.text)(&format!("{folder}/package.json"), MAX_MANIFEST)?;
            serde_json::from_str(&text).ok()
        });
        manifest.as_ref().is_some_and(is)
    };
    // The names the manifests of the project's folders declare, each read once.
    let mut names: HashMap<String, Option<String>> = HashMap::new();
    let mut to_project = |path: &str| {
        let target = (stage.target)(path)?;
        let to = led_to(path, &target)?;
        let is_locked = lock_of(&locks.pnpm, path).is_some()
            || lock_of(&locks.npm, path).is_some_and(|(above, lock)| {
                let locked = lock.packages.get(key_in(above, path)).filter(|l| l.link);
                let to_there = |l: &Locked| Some(join(above, l.resolved.as_deref()?));
                locked.and_then(to_there).as_ref() == Some(&to)
            });
        let is_own = stage.entries.get(&to)?.kind == Kind::Dir
            && !in_git(&to)
            && !in_modules(&to)
            && !to.is_empty();
        if !is_locked || !is_own {
            return None;
        }
        let name = names.entry(to).or_insert_with_key(|to| {
            let text = (stage.text)(&format!("{to}/package.json"), MAX_MANIFEST)?;
            serde_json::from_str::<Manifest>(&text).ok()?.name
        });
        (name.as_deref() == named_by(path)).then(|| PackageLinked {
            path: path.to_owned(),
            target,
        })
    };
    let mut found = Beside::default();
    for (n, (path, entry)) in stage.entries.iter().enumerate() {
        // What a package came with is compared with it.
        let own = owner(path).is_some_and(|package| {
            let rest = path.get(package.len() + 1..);
            packages.contains_key(package) && rest.is_some_and(|rest| !is_nested(rest))
        });
        if in_git(path) || own {
            continue;
        }
        let (folder, name) = split(path);
        let is_folder = entry.kind == Kind::Dir;
        let modules = split(folder).1 == MODULES;
        let scoped = split(folder).1.starts_with('@') && split(split(folder).0).1 == MODULES;
        let in_bin = split(folder).1 == ".bin" && split(split(folder).0).1 == MODULES;
        let counts = if name == MODULES && !in_bin {
            !is_folder
        } else if matches!(name, ".pnp.cjs" | ".pnp.js") {
            true
        } else if modules && name == ".bin" && is_folder {
            false
        } else if in_bin {
            let to = match entry.kind {
                Kind::Link => (stage.target)(path).and_then(|target| led_to(path, &target)),
                Kind::File { exec: true } => (stage.text)(path, MAX_SCRIPT).and_then(|text| {
                    let script = pnpm::script(&text)?;
                    // Node looks in no folder but those the packages are in.
                    let in_place = |folder: &String| {
                        let to = led_to(path, folder);
                        to.is_some_and(|to| split(&to).1 == MODULES)
                    };
                    let target = script.folders.iter().all(in_place).then_some(script.target);
                    followed(stage, led_to(path, target?)?)
                }),
                _ => None,
            };
            // The file is one a package has for a command of that name.
            let is_file = |to: &String| {
                let entry = stage.entries.get(to);
                entry.is_some_and(|e| matches!(e.kind, Kind::File { .. }))
            };
            let is_command = to.filter(is_file).is_some_and(|to| {
                let folder = owner(&to).filter(|folder| packages.contains_key(*folder));
                folder.is_some_and(|folder| {
                    in_manifest(folder, &|m| declares(m, name, &to[folder.len() + 1..]))
                })
            });
            if is_command {
                found.placed.insert(path.clone());
            }
            !is_command
        } else if split(folder).1 == PNPM && split(split(folder).0).1 == MODULES {
            !is_folder && !is_own_list(path, entry.kind)
        } else if modules {
            let own_list = is_own_list(path, entry.kind);
            let scope = is_folder && name.starts_with('@');
            let store = is_folder && name == PNPM;
            !(own_list || store || scope || is_folder && packages.contains_key(path.as_str()))
        } else {
            scoped && !packages.contains_key(path.as_str())
        };
        // Beside links to commands a file is let through on no ground: what looks there runs what it finds.
        if !counts || stage.tolerated.contains(path) && !in_bin {
            continue;
        }
        let is_link = entry.kind == Kind::Link && (modules || scoped);
        if (is_link || n % 1024 == 0) && late() {
            return Err(Incomplete::OutOfTime);
        }
        let to = is_link
            .then(|| led_to(path, &(stage.target)(path)?))
            .flatten();
        let to = to.filter(|to| packages.contains_key(to.as_str()));
        let lock = lock_of(&locks.pnpm, path).map(|(_, lock)| lock);
        let is_so = |m: &Manifest| {
            let (Some(name), Some(under)) = (&m.name, named_by(path)) else {
                return false;
            };
            // Under another name when the lockfile has it so.
            let package = || Some(format!("{name}@{}", m.version.as_ref()?));
            let alias = || {
                lock.zip(package())
                    .is_some_and(|(lock, p)| lock.aliases.contains(&(under.to_owned(), p)))
            };
            name == under || alias()
        };
        if to.is_some_and(|to| in_manifest(&to, &is_so)) {
            found.placed.insert(path.clone());
            continue;
        }
        match is_link.then(|| to_project(path)).flatten() {
            Some(link) => found.linked.push(link),
            None => found.loose.push(path.clone()),
        }
    }
    Ok(found)
}

/// Where `path` leads when each link on the way is followed; `None` when one leaves the project, or there are too many.
fn followed(stage: &Stage, mut path: String) -> Option<String> {
    for _ in 0..MAX_LINKS {
        let mut ends = path.match_indices('/').map(|(end, _)| end);
        let is_link = |at: &str| stage.entries.get(at).is_some_and(|e| e.kind == Kind::Link);
        let Some(end) = ends.find(|end| is_link(&path[..*end])) else {
            return Some(path);
        };
        let to = led_to(&path[..end], &(stage.target)(&path[..end])?)?;
        path = format!("{to}{}", &path[end..]);
    }
    None
}

/// The settings of [`Found::npmrc`], by name alone: a value can hold a password.
fn npm_settings(stage: &Stage) -> Vec<NpmSetting> {
    let mut files = stage.entries.iter().filter(|(path, e)| {
        split(path).1.eq_ignore_ascii_case(".npmrc")
            && e.kind != Kind::Dir
            && !in_git(path)
            && !in_modules(path)
    });
    let mut found = HashSet::new();
    let is_npmrc = |path: &String| split(path).1.eq_ignore_ascii_case(".npmrc");
    if stage.masked.iter().any(is_npmrc) {
        found.insert(NpmSetting::Unread);
    }
    for (path, _) in files.by_ref().take(MAX_LOCKS) {
        let Some(text) = (stage.text)(path, MAX_MANIFEST) else {
            found.insert(NpmSetting::Unread);
            continue;
        };
        // npm ends a line at a lone CR too, and trims a mark of byte order.
        for line in text.split(['\n', '\r']) {
            let (key, value) = line.split_once('=').unwrap_or((line, "true"));
            let blank = |c: char| c.is_whitespace() || c == '\u{feff}';
            let plain = |text: &str| {
                text.trim_matches(blank)
                    .trim_matches(['"', '\''])
                    .to_ascii_lowercase()
            };
            let value = plain(value);
            let setting = match plain(key).replace('_', "-").as_str() {
                "registry" if value.trim_end_matches('/') != REGISTRY => NpmSetting::Registry,
                "proxy" | "http-proxy" | "https-proxy" => NpmSetting::Proxy,
                "strict-ssl" if value != "true" => NpmSetting::StrictSsl,
                "ca" | "ca[]" | "cafile" => NpmSetting::Ca,
                "userconfig" | "globalconfig" => NpmSetting::OtherFile,
                // A key that npm makes of a variable or of an escape could be any of them.
                key if key.contains(['$', '\\']) => NpmSetting::Unread,
                _ => continue,
            };
            found.insert(setting);
        }
    }
    if files.next().is_some() {
        found.insert(NpmSetting::Unread);
    }
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_unstable();
    found
}

/// The part of a [`Stage`] the threads share.
struct Shared<'a> {
    entries: &'a Entries,
    ids: &'a HashMap<String, Id>,
    masked: &'a [String],
    tolerated: &'a HashSet<String>,
    text: Text<'a>,
}

impl<'a> Shared<'a> {
    fn of(stage: &Stage<'a>) -> Shared<'a> {
        Shared {
            entries: stage.entries,
            ids: stage.ids,
            masked: stage.masked,
            tolerated: stage.tolerated,
            text: stage.text,
        }
    }
}

fn inspect_one(
    stage: &Shared,
    caches: Caches,
    locks: &Locks,
    folder: &str,
    files: &[(&str, &str)],
    late: &(dyn Fn() -> bool + Sync),
) -> Result<Installed, Incomplete> {
    let manifest: Option<Manifest> = (stage.text)(&format!("{folder}/package.json"), MAX_MANIFEST)
        .and_then(|text| serde_json::from_str(&text).ok());
    let short = |text: &String| text.len() <= MAX_CLAIM;
    let declared = manifest.as_ref().and_then(|m| {
        Some(Package {
            name: m.name.clone().filter(short)?,
            version: m.version.clone().filter(short)?,
        })
    });
    let lock = lock_of(&locks.npm, folder);
    let locked = lock.and_then(|(at, lock)| lock.packages.get(key_in(at, folder)));
    let source = locked.and_then(|locked| Source::of(folder, locked));
    let doubted = doubt(
        folder,
        declared.as_ref(),
        lock.is_some(),
        locked,
        source.as_ref(),
    );
    let by_pnpm = lock_of(&locks.pnpm, folder).zip(declared.clone());
    let by_pnpm = by_pnpm.filter(|((_, lock), package)| {
        let Some(hash) = lock.packages.get(&package.to_string()) else {
            return false;
        };
        let from = outermost(folder).and_then(|top| locks.registries.get(top));
        // Without the name of the registry, the public one's own word on this archive.
        let is_told = || {
            let file = caches.pnpm.filter(|_| is_name(&package.name));
            let mut files = file
                .into_iter()
                .flat_map(|cache| pnpm::records(cache, &package.name));
            files.any(|file| {
                let text = read(&file, MAX_RECORD).unwrap_or_default();
                holds(&text, format!("\"{hash}\"").as_bytes())
            })
        };
        from.is_some_and(|from| from.has_public(&package.name)) || is_told()
    });
    let from_registry = source
        .as_ref()
        .filter(|s| s.from_registry && !locks.npm_elsewhere)
        .map(|s| &s.package);
    let from_registry = from_registry.or(by_pnpm.as_ref().map(|(_, package)| package));
    let claimed =
        from_registry.filter(|package| is_name(&package.name) && is_version(&package.version));
    let unknown = Installed {
        standing: match claimed {
            Some(_) => Standing::Claimed,
            None => Standing::Unconfirmed,
        },
        package: claimed.cloned().or_else(|| declared.clone()),
        altered: None,
        doubted: doubted.clone(),
    };
    let Some((source, cache)) = source.filter(|s| s.from_registry).zip(caches.npm) else {
        return Ok(unknown);
    };
    let Some(published) = published(cache, &source, late)? else {
        return Ok(unknown);
    };
    let mut differences = Differences::default();
    let mut seen = HashSet::new();
    let mut filled: HashSet<&str> = HashSet::new();
    for (path, _) in files {
        // A folder with nothing but what is let through is one more than was published.
        if !stage.tolerated.contains(*path) {
            filled.insert(split(path).0);
        }
    }
    for (path, rest) in files.iter().filter(|(_, rest)| !is_nested(rest)) {
        let (kind, id) = (stage.entries[*path].kind, stage.ids.get(*path));
        // A folder is what is in it; an empty one is more than was published.
        if kind == Kind::Dir && (filled.contains(path) || published.folders.contains(*rest)) {
            continue;
        }
        seen.insert(*rest);
        if stage.tolerated.contains(*path) {
            continue;
        }
        let want = published.files.get(*rest);
        let same =
            want.is_some_and(|(want, exec)| Some(want) == id && kind == Kind::File { exec: *exec });
        if !same {
            differences.add(PackageDifference {
                path: (*rest).to_owned(),
                kind: match want {
                    Some(_) => PathDifference::Modified,
                    None => PathDifference::Added,
                },
                state: id.map(|id| crate::stage::swhid(kind, id)),
                original: want.map(|(id, _)| original(id)),
            });
        }
    }
    for (rest, (id, _)) in &published.files {
        if !seen.contains(rest.as_str()) {
            let path = format!("{folder}/{rest}");
            let masked = |m: &String| {
                path.strip_prefix(m.as_str())
                    .is_some_and(|end| end.is_empty() || end.starts_with('/'))
            };
            differences.add(PackageDifference {
                path: rest.clone(),
                kind: match stage.masked.iter().any(masked) {
                    true => PathDifference::Masked,
                    false => PathDifference::Missing,
                },
                state: None,
                original: Some(original(id)),
            });
        }
    }
    // Whether the file is that of the signed package it is taken from is for `verify` to tell.
    let is_swap = || {
        let (name, path, from) = SWAPS;
        let own = differences.first.get(path);
        let own = own.filter(|_| differences.count == 1 && source.package.name == name);
        let own = own.and(stage.ids.get(&format!("{folder}/{path}")));
        own.is_some_and(|own| {
            stage.ids.iter().any(|(at, id)| {
                let at = at.strip_suffix(path).and_then(|at| at.strip_suffix('/'));
                id == own
                    && at
                        .and_then(named_by)
                        .is_some_and(|name| name.starts_with(from))
            })
        })
    };
    let is_swap = is_swap();
    if differences.count == 0 {
        return Ok(Installed {
            standing: Standing::Intact,
            package: Some(source.package),
            altered: None,
            doubted,
        });
    }
    Ok(Installed {
        // What differs is told all the same.
        standing: match is_swap {
            true => Standing::Claimed,
            false => Standing::Altered,
        },
        altered: Some(PackageAltered {
            path: folder.to_owned(),
            claims: declared.as_ref().map(Package::to_string),
            published: source.package.to_string(),
            integrity: source.integrity.clone(),
            count: differences.count,
            differences: differences.first.into_values().collect(),
        }),
        package: match is_swap {
            true => Some(source.package),
            false => declared,
        },
        doubted,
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
}

fn original(id: &Id) -> String {
    crate::stage::swhid(Kind::File { exec: false }, id)
}

/// Where the lockfile says a folder came from.
struct Source {
    package: Package,
    url: String,
    /// The hash of the archive, as `sha512-` and base64.
    integrity: String,
    /// Whether the address is that of this name and version at the public registry.
    from_registry: bool,
}

impl Source {
    fn of(folder: &str, locked: &Locked) -> Option<Source> {
        let name = locked.name.clone();
        let name = name.or_else(|| named_by(folder).map(str::to_owned))?;
        let version = locked.version.clone()?;
        let url = locked.resolved.clone()?;
        let package = Package { name, version };
        let from_registry = !locked.link
            && is_name(&package.name)
            && is_version(&package.version)
            && url == url_of(&package);
        Some(Source {
            package,
            url,
            integrity: locked.integrity.clone().unwrap_or_default(),
            from_registry,
        })
    }
}

/// The address the public registry has the archive of `package` at.
pub(crate) fn url_of(package: &Package) -> String {
    let Package { name, version } = package;
    let base = split(name).1;
    format!("{REGISTRY}/{name}/-/{base}-{version}.tgz")
}

/// Whether npm takes `name` for a package, or once did: capitals were allowed.
pub(crate) fn is_name(name: &str) -> bool {
    let part = |part: &str| {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
        !part.is_empty() && !part.starts_with(['.', '_']) && part.bytes().all(plain)
    };
    name.len() <= MAX_CLAIM
        && match name.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(s, n)| part(s) && part(n)),
            None => part(name),
        }
}

/// Whether `version` has only what a version is written with.
pub(crate) fn is_version(version: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b".-+".contains(&b);
    version.len() <= MAX_CLAIM
        && version.starts_with(|c: char| c.is_ascii_digit())
        && version.bytes().all(plain)
}

/// The name a package folder has by its path.
fn named_by(folder: &str) -> Option<&str> {
    folder.rsplit_once("node_modules/").map(|(_, name)| name)
}

/// What does not agree about who a package is; `None` when nothing does not.
fn doubt(
    folder: &str,
    declared: Option<&Package>,
    has_lock: bool,
    locked: Option<&Locked>,
    source: Option<&Source>,
) -> Option<PackageDoubted> {
    let mut why = Vec::new();
    match locked {
        None if has_lock => why.push(PackageDoubt::NotInLockfile),
        // One that came in its parent's archive has no address.
        Some(locked) if locked.link || locked.resolved.is_some() => {
            let elsewhere = source.is_none_or(|s| !s.from_registry);
            why.extend(elsewhere.then_some(PackageDoubt::OtherSource));
        }
        _ => {}
    }
    let by_lock = locked.and_then(|l| l.name.as_deref());
    match declared {
        None => why.push(PackageDoubt::NoName),
        Some(declared) => {
            let names = [named_by(folder), by_lock];
            if names.iter().flatten().any(|name| *name != declared.name) {
                why.push(PackageDoubt::OtherName);
            }
            let version = locked.and_then(|l| l.version.as_ref());
            if version.is_some_and(|version| *version != declared.version) {
                why.push(PackageDoubt::OtherVersion);
            }
        }
    }
    (!why.is_empty()).then(|| PackageDoubted {
        path: folder.to_owned(),
        claims: declared.map(Package::to_string),
        lockfile: source
            .map(|s| s.package.to_string())
            .filter(|text| text.len() <= 2 * MAX_CLAIM),
        why,
    })
}

/// What `npm install` makes of an archive. Its files by path, with the hash each has as git's blob, and whether npm makes
/// it executable.
#[derive(Default)]
pub(crate) struct Published {
    files: BTreeMap<String, (Id, bool)>,
    /// The folders above its files, and those that are entries of their own: npm makes them all.
    folders: HashSet<String>,
    /// The hashes the package's folder can have as the composition gives them, when nothing was done to it since: npm and pnpm do
    /// not make the same of an archive.
    pub contents: Vec<Id>,
    /// What pnpm makes of it, with its commands executable; both only for [`Published::swapped`].
    by_pnpm: BTreeMap<String, Unpacked>,
    by_npm: BTreeMap<String, Unpacked>,
}

/// The one package known to put a file of another in the place of its own as it is installed, that file, and how the names of the
/// packages it is taken from start. These have the same version and the file at the same path.
pub(crate) const SWAPS: (&str, &str, &str) = ("esbuild", "bin/esbuild", "@esbuild/");

impl Published {
    /// The file of [`SWAPS`], as another package has it to give.
    pub(crate) fn to_give(&self) -> Option<Given> {
        let mut file = self.by_npm.get(SWAPS.1)?.clone();
        // The install script makes it so.
        file.exec = true;
        Some(Given(file))
    }

    /// [`Published::contents`] with the file of [`SWAPS`] that was given.
    pub(crate) fn swapped(&self, given: &Given) -> Vec<Id> {
        let of = |files: &BTreeMap<String, Unpacked>| {
            let mut files = files.clone();
            files.get_mut(SWAPS.1)?.clone_from(&given.0);
            Some(contents_of(&files))
        };
        let all = [&self.by_npm, &self.by_pnpm].into_iter().filter_map(of);
        all.flatten().flatten().collect()
    }
}

/// A file one package takes from another.
pub(crate) struct Given(Unpacked);

/// The hashes of a folder with `files`: without those let through wherever they are, and without any other of such a name,
/// which Finder writes over.
fn contents_of(files: &BTreeMap<String, Unpacked>) -> [Option<Id>; 2] {
    let of = |any: bool| {
        let own = files.iter().filter(|(path, file)| {
            let kind = Kind::File { exec: file.exec };
            let first = || {
                let named = TOLERATED.iter().find(|(name, _)| *name == split(path).1);
                Some(match named.filter(|_| any) {
                    Some((_, magic)) => magic.to_vec(),
                    None => file.first.clone(),
                })
            };
            !is_tolerated(path, kind, first)
        });
        folder_of(own.map(|(path, f)| (path.clone(), Kind::File { exec: f.exec }, f.id)))
    };
    [of(false), of(true)]
}

/// The files of the archive of `source`; `None` when the cache does not have it as the registry's, or it cannot be read
/// within the bounds.
fn published(
    cache: &Path,
    source: &Source,
    late: &(dyn Fn() -> bool + Sync),
) -> Result<Option<Published>, Incomplete> {
    let cache = cache.join("_cacache");
    let wanted = sha512_of(&source.integrity).filter(|w| came_as(&cache, &source.url) == Some(*w));
    let found = wanted.and_then(|wanted| unpacked(&cache, &wanted, late));
    match late() {
        true => Err(Incomplete::OutOfTime),
        false => Ok(found),
    }
}

/// The files of the archive with the hash `wanted`, when npm's cache at `cache` has it.
pub(crate) fn unpacked(cache: &Path, wanted: &Hash, late: &dyn Fn() -> bool) -> Option<Published> {
    checked(cached(cache, wanted, MAX_ARCHIVE)?, wanted, late)
}

/// The files of `archive`, when what was read of it has the hash `wanted`. It is hashed as it is read, once: what is read
/// again can be other bytes.
pub(crate) fn checked(
    archive: impl Read,
    wanted: &Hash,
    late: &dyn Fn() -> bool,
) -> Option<Published> {
    struct Hashed<R>(R, Sha512);
    impl<R: Read> Read for Hashed<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(buf)?;
            self.1.update(&buf[..n]);
            Ok(n)
        }
    }
    let mut archive = Hashed(archive.take(MAX_ARCHIVE), Sha512::new());
    let found = unpack(BufReader::with_capacity(128 * 1024, &mut archive), late)?;
    // To the end, in which nothing is by what the reader above accepts.
    std::io::copy(&mut archive, &mut std::io::sink()).ok()?;
    (archive.1.finalize()[..] == wanted[..]).then_some(found)
}

/// What npm's cache at `cache` has under `hash`, when it has at most `most` bytes. That it has this hash is not checked.
pub(crate) fn cached(cache: &Path, hash: &Hash, most: u64) -> Option<File> {
    open(&sharded(&cache.join("content-v2/sha512"), hash), most)
}

/// The SHA-512 that npm's index says the answer to `url` had, by its last word on it.
pub(crate) fn came_as(cache: &Path, url: &str) -> Option<Hash> {
    #[derive(Deserialize)]
    struct Line {
        key: String,
        integrity: Option<String>,
    }
    let key = format!("make-fetch-happen:request-cache:{url}");
    let file = sharded(&cache.join("index-v5"), &Sha256::digest(key.as_bytes()));
    let text = String::from_utf8(read(&file, MAX_INDEX)?).ok()?;
    let mut last = None;
    for line in text.lines() {
        let Some((_, json)) = line.split_once('\t') else {
            continue;
        };
        let Ok(line) = serde_json::from_str::<Line>(json) else {
            continue;
        };
        if line.key == key {
            last = line.integrity;
        }
    }
    sha512_of(&last?)
}

/// The path of `hash` in a folder of npm's cache.
fn sharded(root: &Path, hash: &[u8]) -> PathBuf {
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    root.join(&hex[..2]).join(&hex[2..4]).join(&hex[4..])
}

/// The hash in an `integrity` of one SHA-512.
pub(crate) fn sha512_of(integrity: &str) -> Option<Hash> {
    use base64::Engine;
    let text = integrity.strip_prefix("sha512-")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .ok()?;
    bytes.try_into().ok()
}

/// Opens the regular file at `path`, when it has at most `most` bytes.
fn open(path: &Path, most: u64) -> Option<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.len() <= most).then_some(file)
}

fn read(path: &Path, most: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path, most)?
        .take(most + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= most).then_some(bytes)
}

/// A file of an archive as it is read.
#[derive(Clone)]
struct Unpacked {
    id: Id,
    exec: bool,
    /// Whether anyone at all may execute it, by which pnpm goes.
    any: bool,
    /// The hash npm leaves it with as a command: it takes the `\r` off a first line that names an interpreter.
    as_command: Option<Id>,
    /// Its first bytes, as many as [`is_tolerated`] looks at.
    first: Vec<u8>,
}

/// The files `npm install` makes of an archive. `None` for one it would not have installed as it is read here: a path
/// that leaves the folder, one path twice with two contents or in two cases, something after its end, or more than the bounds.
fn unpack(archive: impl Read, late: &dyn Fn() -> bool) -> Option<Published> {
    let gunzip = flate2::read::MultiGzDecoder::new(archive).take(MAX_UNPACKED);
    let mut tar = tar::Archive::new(gunzip);
    let mut files: BTreeMap<String, Unpacked> = BTreeMap::new();
    let mut ignores = Vec::new();
    let mut folders = HashSet::new();
    // Each path by its name in lowercase: two that differ only so are one on most Macs.
    let mut cases: HashMap<String, String> = HashMap::new();
    let mut names = MAX_NAMES;
    let mut manifest = None;
    let mut long = None;
    // Raw, since a header that extends the next entry is otherwise held whole at any size.
    for entry in tar.entries().ok()?.raw(true) {
        let mut entry = entry.ok()?;
        if late() || files.len() + folders.len() + ignores.len() >= MAX_FILES {
            return None;
        }
        let kind = entry.header().entry_type();
        if let Some(extends) = Extends::of(kind) {
            if entry.size() > MAX_HEADER {
                return None;
            }
            let mut content = Vec::new();
            entry.read_to_end(&mut content).ok()?;
            match extends {
                Extends::Path => {
                    let end = content
                        .iter()
                        .position(|b| *b == 0)
                        .unwrap_or(content.len());
                    content.truncate(end);
                    long = Some(content);
                }
                Extends::Records => long = pax_path(&content)?.or(long),
                Extends::All if pax_path(&content)?.is_some() => return None,
                Extends::All | Extends::Link => {}
            }
            continue;
        }
        let path = match long.take() {
            Some(path) => path,
            None => entry.header().path_bytes().into_owned(),
        };
        let path = String::from_utf8(path)
            .ok()
            .filter(|path| path.len() <= MAX_PATH)?;
        // Before there was a type for it, a folder was a name that ends in a slash.
        let is_folder = kind.is_dir() || kind.is_file() && path.ends_with('/');
        // npm leaves links and devices out.
        if !is_folder && !kind.is_file() && !kind.is_contiguous() {
            continue;
        }
        // The first folder is the archive's own, `package` as a rule. A step that is no name is one npm could count, but for a
        // dot after that folder, which goes nowhere.
        let mut steps: Vec<&str> = path.strip_suffix('/').unwrap_or(&path).split('/').collect();
        if steps[0] != "." {
            steps.retain(|step| *step != ".");
        }
        if steps.len() > MAX_DEPTH || steps.iter().any(|step| matches!(*step, "" | "." | "..")) {
            return None;
        }
        // npm reads what a folder has for a body as entries.
        if is_folder && entry.size() > 0 {
            return None;
        }
        let rest = steps[1..].join("/");
        if rest.is_empty() || is_nested(&rest) {
            continue;
        }
        let above = rest.match_indices('/').map(|(end, _)| &rest[..end]);
        folders.extend(above.map(str::to_owned));
        for (end, _) in rest.match_indices('/').chain([(rest.len(), "")]) {
            let part = &rest[..end];
            let folded = part.to_lowercase();
            match cases.get(&folded) {
                Some(one) if one == part => {}
                Some(_) => return None,
                None => {
                    names = names.checked_sub(part.len() + folded.len())?;
                    cases.insert(folded, part.to_owned());
                }
            }
        }
        if is_folder {
            folders.insert(rest);
            continue;
        }
        let mode = entry.header().mode().ok()?;
        let (exec, any) = (mode & 0o100 != 0, mode & 0o111 != 0);
        let size = entry.size();
        if rest == "package.json" {
            if size > MAX_MANIFEST {
                return None;
            }
            let mut content = Vec::new();
            entry.read_to_end(&mut content).ok()?;
            manifest = serde_json::from_slice::<Manifest>(&content).ok();
            let id = object("blob", &content).ok()?;
            let file = Unpacked {
                id,
                exec,
                any,
                as_command: None,
                first: Vec::new(),
            };
            if content.len() as u64 != size || files.insert(rest, file).is_some() {
                return None;
            }
            continue;
        }
        let (id, as_command, first) = hash_entry(&mut entry, size, late)?;
        let file = Unpacked {
            id,
            exec,
            any,
            as_command,
            first,
        };
        // Twice the same is one file: some tools write it by two names of one path.
        let is_same = |other: Unpacked| (other.id, other.exec, other.any) == (id, exec, any);
        if split(&rest).1 == ".gitignore" {
            ignores.push((rest, file));
        } else if !files.insert(rest, file).is_none_or(is_same) {
            return None;
        }
    }
    // Whatever follows the end, a reader that goes on would install.
    let mut after = tar.into_inner();
    let mut buf = vec![0; 128 * 1024];
    loop {
        match after.read(&mut buf).ok()? {
            0 => break,
            n if buf[..n].iter().all(|b| *b == 0) && !late() => {}
            _ => return None,
        }
    }
    if after.limit() == 0 {
        return None;
    }
    // pnpm keeps every name, and makes a command executable only where it is one of something.
    let mut as_pnpm = files.clone();
    as_pnpm.extend(ignores.iter().cloned());
    as_pnpm.values_mut().for_each(|file| file.exec = file.any);
    let mut contents = contents_of(&as_pnpm).to_vec();
    // npm installs a `.gitignore` under the other name, unless there is one of that name.
    for (path, file) in ignores {
        let other = format!("{}.npmignore", &path[..path.len() - ".gitignore".len()]);
        files.entry(other).or_insert(file);
    }
    if let Some(manifest) = manifest {
        for files in [&mut files, &mut as_pnpm] {
            for command in commands(&manifest, files) {
                if let Some(file) = files.get_mut(&command) {
                    file.exec = true;
                    file.id = file.as_command.unwrap_or(file.id);
                }
            }
        }
    }
    contents.extend(contents_of(&as_pnpm));
    contents.extend(contents_of(&files));
    let by_npm = files.clone();
    let files = files.into_iter().map(|(path, f)| (path, (f.id, f.exec)));
    Some(Published {
        by_npm,
        by_pnpm: as_pnpm,
        files: files.collect(),
        folders,
        contents: contents.into_iter().flatten().collect(),
    })
}

/// An entry that says something of those after it.
enum Extends {
    /// GNU's long path of the next one.
    Path,
    /// GNU's long target of the next link, which npm leaves out.
    Link,
    /// The records of the next one.
    Records,
    /// The records of all that follow.
    All,
}

impl Extends {
    fn of(kind: tar::EntryType) -> Option<Extends> {
        match () {
            () if kind.is_gnu_longname() => Some(Extends::Path),
            () if kind.is_gnu_longlink() => Some(Extends::Link),
            () if kind.is_pax_local_extensions() => Some(Extends::Records),
            () if kind.is_pax_global_extensions() => Some(Extends::All),
            () => None,
        }
    }
}

/// The path in the pax records `content`, if any. `None` for broken records, and for those that readers do not all heed
/// alike.
fn pax_path(mut content: &[u8]) -> Option<Option<Vec<u8>>> {
    let mut path = None;
    while !content.is_empty() {
        let space = content.iter().position(|b| *b == b' ')?;
        let len: usize = std::str::from_utf8(&content[..space]).ok()?.parse().ok()?;
        let record = content.get(space + 1..len)?.strip_suffix(b"\n")?;
        let equals = record.iter().position(|b| *b == b'=')?;
        match &record[..equals] {
            // npm heeds these, and takes a line break in a value for the end of the record.
            b"size" | b"mode" | b"type" => return None,
            _ if record.contains(&b'\n') => return None,
            b"path" => path = Some(record[equals + 1..].to_vec()),
            _ => {}
        }
        content = &content[len..];
    }
    Some(path)
}

/// The hash of an entry of `size` bytes as git's blob, the one it has as a command when that is another, and its first
/// bytes.
fn hash_entry(
    entry: &mut impl Read,
    size: u64,
    late: &dyn Fn() -> bool,
) -> Option<(Id, Option<Id>, Vec<u8>)> {
    // As much of the first line as npm looks at.
    let mut head = Vec::new();
    entry.by_ref().take(2048).read_to_end(&mut head).ok()?;
    let line = head.iter().position(|b| *b == b'\n');
    let cr = line.filter(|n| head.starts_with(b"#!") && *n > 2 && head[n - 1] == b'\r');
    let mut whole = Blob::new(size);
    whole.add(&head);
    let mut command = cr.map(|n| {
        let mut blob = Blob::new(size - 1);
        blob.add(&head[..n - 1]);
        blob.add(&head[n..]);
        blob
    });
    let mut buf = vec![0; 64 * 1024];
    loop {
        match entry.read(&mut buf).ok()? {
            0 => break,
            n => {
                whole.add(&buf[..n]);
                if let Some(command) = &mut command {
                    command.add(&buf[..n]);
                }
            }
        }
        if late() {
            return None;
        }
    }
    let command = match command {
        Some(command) => Some(command.done()?),
        None => None,
    };
    head.truncate(MAX_MAGIC);
    Some((whole.done()?, command, head))
}

/// The paths of the files npm makes commands of: those `bin` names, else all in the folder `directories.bin` names.
fn commands(manifest: &Manifest, files: &BTreeMap<String, Unpacked>) -> Vec<String> {
    match &manifest.bin {
        Some(serde_json::Value::String(one)) => vec![plain(one)],
        Some(serde_json::Value::Object(map)) => map
            .values()
            .filter_map(|path| Some(plain(path.as_str()?)))
            .collect(),
        _ => {
            let folder = manifest
                .directories
                .as_ref()
                .and_then(|d| d.get("bin")?.as_str());
            let Some(folder) = folder.map(plain).filter(|folder| !folder.is_empty()) else {
                return Vec::new();
            };
            let below = format!("{folder}/");
            files
                .keys()
                .filter(|path| path.starts_with(&below))
                .cloned()
                .collect()
        }
    }
}

/// Whether `part` is in `text`.
fn holds(text: &[u8], part: &[u8]) -> bool {
    // The hash is long and hardly anything else starts as it does.
    let (first, rest) = part.split_at(1);
    let mut from = 0;
    while let Some(at) = text[from..].iter().position(|b| *b == first[0]) {
        from += at + 1;
        if text[from..].starts_with(rest) {
            return true;
        }
    }
    false
}

/// Whether a package with this `manifest` has the command `name` in its file `file`.
fn declares(manifest: &Manifest, name: &str, file: &str) -> bool {
    let is = |path: &serde_json::Value| path.as_str().is_some_and(|path| plain(path) == file);
    match &manifest.bin {
        Some(one @ serde_json::Value::String(_)) => {
            let own = manifest.name.as_deref().map(|own| split(own).1);
            own == Some(name) && is(one)
        }
        Some(serde_json::Value::Object(map)) => map
            .iter()
            .any(|(key, path)| split(key).1 == name && is(path)),
        _ => {
            let folder = manifest.directories.as_ref();
            let folder = folder.and_then(|d| d.get("bin")?.as_str()).map(plain);
            folder.is_some_and(|folder| {
                !folder.is_empty()
                    && file.starts_with(&format!("{folder}/"))
                    && split(file).1 == name
            })
        }
    }
}

/// Whether what is at `path` can be what npm or pnpm keeps for itself of what it installed. What it holds is not looked at.
pub(crate) fn is_own_list(path: &str, kind: Kind) -> bool {
    let (folder, name) = split(path);
    let of_pnpm = split(folder).1 == PNPM && split(split(folder).0).1 == MODULES;
    let own = [
        ".package-lock.json",
        ".modules.yaml",
        ".package-map.json",
        ".pnpm-workspace-state.json",
        ".pnpm-workspace-state-v1.json",
    ];
    kind == Kind::File { exec: false }
        && (split(folder).1 == MODULES && own.contains(&name) || of_pnpm && name == "lock.yaml")
}

/// A path as npm reads it in a manifest.
fn plain(path: &str) -> String {
    let steps = path.split('/').filter(|step| !matches!(*step, "" | "."));
    steps.collect::<Vec<_>>().join("/")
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

/// The hash of the content of an archive in memory.
#[cfg(test)]
pub(crate) fn content_of(archive: &[u8]) -> Id {
    *unpack(archive, &|| false).unwrap().contents.last().unwrap()
}

#[cfg(test)]
pub(crate) mod tests;
