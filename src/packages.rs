// SPDX-License-Identifier: Apache-2.0
//! The installed npm packages, each compared with the archive that was published.
//!
//! The project says what a folder is: its lockfile and the package's own manifest. Neither is believed. The archive is
//! the one npm keeps in the user's cache, where npm's own index says that it came from the public registry under that
//! name and version, and its SHA-512 is checked. Nothing is downloaded and nothing is written: the archive is unpacked
//! in memory, within bounds.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Deserialize;
use sha2::{Digest, Sha256, Sha512};

use crate::stage::tree::{Entries, Id, Kind, in_git, object, split};
use crate::state::{
    Incomplete, PackageAltered, PackageDifference, PackageDoubt, PackageDoubted, PathDifference,
};

/// The lockfile. The nearest one above a package's outermost `node_modules` speaks for it.
const LOCK: &str = "package-lock.json";
/// The most bytes read of all of them, of a package's manifest, and of an entry of npm's index.
const MAX_LOCK: u64 = 32 << 20;
const MAX_MANIFEST: u64 = 1 << 20;
const MAX_INDEX: u64 = 4 << 20;
/// The largest archive read, the most it may unpack to, and the most files in it.
const MAX_ARCHIVE: u64 = 256 << 20;
const MAX_UNPACKED: u64 = 1 << 30;
const MAX_FILES: usize = 100_000;
/// The most lockfiles read, those nearest the root.
const MAX_LOCKS: usize = 64;
/// The most differences listed for one package.
const MAX_DIFFERENCES: usize = 50;
/// The longest name, and the longest version, that is taken.
const MAX_CLAIM: usize = 256;
const MAX_THREADS: usize = 8;
/// The registry that `pkg:npm/` names.
const REGISTRY: &str = "https://registry.npmjs.org";
const MODULES: &str = "node_modules";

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
    /// Its files are those of the published archive, all of them and no other.
    Intact,
    /// They are not.
    Altered,
    /// There is no published archive at hand to compare with.
    Unconfirmed,
}

#[derive(Debug, Clone)]
pub(crate) struct Installed {
    pub standing: Standing,
    /// What the package is, by the registry, when it is intact; what its manifest says when not.
    pub package: Option<Package>,
    pub altered: Option<PackageAltered>,
    pub doubted: Option<PackageDoubted>,
}

#[derive(Deserialize)]
struct Lock {
    /// By the package's folder. Only in a lockfile of version 2 or later.
    #[serde(default)]
    packages: HashMap<String, Locked>,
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
}

/// What reads a stage: the text of a file up to a size.
pub(crate) type Text<'a> = &'a (dyn Fn(&str, u64) -> Option<String> + Sync);

/// The stage the packages are in.
pub(crate) struct Stage<'a> {
    pub entries: &'a Entries,
    pub ids: &'a HashMap<String, Id>,
    /// The paths a mask removed from it.
    pub masked: &'a [String],
    pub text: Text<'a>,
}

/// The package folder `path` is or is in, the innermost one. A name that starts with a dot, `.bin` for one, is npm's own
/// and no package's.
pub(crate) fn owner(path: &str) -> Option<&str> {
    let mut at = path.len();
    let start = loop {
        at = path[..at].rfind(MODULES)?;
        let end = at + MODULES.len();
        let whole = at == 0 || path.as_bytes()[at - 1] == b'/';
        if whole && path.as_bytes().get(end) == Some(&b'/') {
            break end + 1;
        }
    };
    let mut ends = path[start..].match_indices('/').map(|(at, _)| start + at);
    let first = ends.next();
    let end = if path[start..].starts_with('@') {
        first?;
        ends.next()
    } else {
        first
    };
    (!path[start..].starts_with('.')).then(|| &path[..end.unwrap_or(path.len())])
}

/// The folder of the lockfile that speaks for the package at `folder`, among those of `locks`.
fn lock_of<'a>(locks: &'a BTreeMap<String, Lock>, folder: &str) -> Option<(&'a str, &'a Lock)> {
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
fn is_nested(rest: &str) -> bool {
    rest.split('/').any(|step| step == MODULES)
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

/// Every package folder of `stage`, compared with what npm's cache `cache` has of it. A list that depended on the time
/// would tell the same files apart, so it is an error when `late()`.
pub(crate) fn inspect(
    stage: &Stage,
    cache: Option<&Path>,
    late: &(dyn Fn() -> bool + Sync),
) -> Result<BTreeMap<String, Installed>, Incomplete> {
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
        .filter(|path| !in_git(path) && !is_nested(path))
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
        if let Ok(lock) = serde_json::from_str::<Lock>(&text) {
            locks.insert(split(path).0.to_owned(), lock);
        }
    }
    let folders: Vec<_> = contents.into_iter().collect();
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = threads.min(MAX_THREADS).min(folders.len());
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some((folder, files)) = folders.get(next.fetch_add(1, Ordering::Relaxed)) {
            if late() {
                return Err(Incomplete::OutOfTime);
            }
            let one = inspect_one(stage, cache, lock_of(&locks, folder), folder, files, late)?;
            done.push(((*folder).to_owned(), one));
        }
        Ok(done)
    };
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        let mut all = BTreeMap::new();
        for thread in threads {
            all.extend(thread.join().unwrap_or(Err(Incomplete::Unreadable))?);
        }
        Ok(all)
    })
}

fn inspect_one(
    stage: &Stage,
    cache: Option<&Path>,
    lock: Option<(&str, &Lock)>,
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
    let locked = lock.and_then(|(at, lock)| {
        let key = if at.is_empty() {
            folder
        } else {
            &folder[at.len() + 1..]
        };
        lock.packages.get(key)
    });
    let source = locked.and_then(|locked| Source::of(folder, locked));
    let doubted = doubt(
        folder,
        declared.as_ref(),
        lock.is_some(),
        locked,
        source.as_ref(),
    );
    let unconfirmed = Installed {
        standing: Standing::Unconfirmed,
        package: declared.clone(),
        altered: None,
        doubted: doubted.clone(),
    };
    let Some((source, cache)) = source.filter(|s| s.from_registry).zip(cache) else {
        return Ok(unconfirmed);
    };
    let Some(published) = published(cache, &source, late)? else {
        return Ok(unconfirmed);
    };
    let mut differences = Vec::new();
    let mut seen = HashSet::new();
    let mut filled: HashSet<&str> = HashSet::new();
    for (path, _) in files {
        filled.insert(split(path).0);
    }
    for (path, rest) in files.iter().filter(|(_, rest)| !is_nested(rest)) {
        let (kind, id) = (stage.entries[*path].kind, stage.ids.get(*path));
        // A folder is what is in it; an empty one is more than was published.
        if kind == Kind::Dir && (filled.contains(path) || published.folders.contains(*rest)) {
            continue;
        }
        let want = published.files.get(*rest);
        seen.insert(*rest);
        let same =
            want.is_some_and(|(want, exec)| Some(want) == id && kind == Kind::File { exec: *exec });
        if !same {
            differences.push(PackageDifference {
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
            differences.push(PackageDifference {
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
    if differences.is_empty() {
        return Ok(Installed {
            standing: Standing::Intact,
            package: Some(source.package),
            altered: None,
            doubted,
        });
    }
    differences.sort_by(|a, b| a.path.cmp(&b.path));
    let count = differences.len() as u64;
    differences.truncate(MAX_DIFFERENCES);
    Ok(Installed {
        standing: Standing::Altered,
        altered: Some(PackageAltered {
            path: folder.to_owned(),
            claims: declared.as_ref().map(Package::to_string),
            published: source.package.to_string(),
            integrity: source.integrity,
            count,
            differences,
        }),
        package: declared,
        doubted,
    })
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
        let base = name.rsplit('/').next()?;
        let from_registry =
            !locked.link && url == format!("{REGISTRY}/{name}/-/{base}-{version}.tgz");
        Some(Source {
            package: Package { name, version },
            url,
            integrity: locked.integrity.clone().unwrap_or_default(),
            from_registry,
        })
    }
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
struct Published {
    files: BTreeMap<String, (Id, bool)>,
    /// The folders that are entries of their own: npm makes them, also when nothing is in them.
    folders: HashSet<String>,
}

/// The files of the archive of `source`; `None` when the cache does not have it as the registry's, or it cannot be read
/// within the bounds.
fn published(
    cache: &Path,
    source: &Source,
    late: &(dyn Fn() -> bool + Sync),
) -> Result<Option<Published>, Incomplete> {
    let cache = cache.join("_cacache");
    let archive = || {
        let wanted = sha512_of(&source.integrity)?;
        if came_as(&cache, &source.url)? != wanted {
            return None;
        }
        let bytes = read(
            &sharded(&cache.join("content-v2/sha512"), &wanted),
            MAX_ARCHIVE,
        )?;
        (Sha512::digest(&bytes)[..] == wanted[..]).then_some(bytes)
    };
    let Some(bytes) = archive() else {
        return Ok(None);
    };
    let unpacked = unpack(&bytes, late);
    if late() {
        return Err(Incomplete::OutOfTime);
    }
    Ok(unpacked)
}

/// The SHA-512 that npm's index says the answer to `url` had, by its last word on it.
fn came_as(cache: &Path, url: &str) -> Option<[u8; 64]> {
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
fn sha512_of(integrity: &str) -> Option<[u8; 64]> {
    use base64::Engine;
    let text = integrity.strip_prefix("sha512-")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .ok()?;
    bytes.try_into().ok()
}

/// The regular file at `path`, when it has at most `most` bytes.
fn read(path: &Path, most: u64) -> Option<Vec<u8>> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > most {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(most + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= most).then_some(bytes)
}

/// The files `npm install` makes of an archive. `None` for one it would not have installed as it is read here: a path
/// that leaves the folder, one path twice, or more than the bounds.
fn unpack(archive: &[u8], late: &dyn Fn() -> bool) -> Option<Published> {
    let gunzip = flate2::read::MultiGzDecoder::new(archive).take(MAX_UNPACKED);
    let mut tar = tar::Archive::new(gunzip);
    let mut out = Published::default();
    let mut folded = HashSet::new();
    let mut manifest = None;
    for entry in tar.entries().ok()? {
        let mut entry = entry.ok()?;
        if late() || out.files.len() + out.folders.len() >= MAX_FILES {
            return None;
        }
        let kind = entry.header().entry_type();
        // npm leaves links and devices out.
        if !kind.is_file() && !kind.is_dir() {
            continue;
        }
        let path = String::from_utf8(entry.path_bytes().into_owned()).ok()?;
        // The first folder is the archive's own, `package` as a rule.
        let mut steps = path.split('/').filter(|step| !matches!(*step, "" | "."));
        steps.next()?;
        let steps: Vec<&str> = steps.collect();
        if path.starts_with('/') || steps.contains(&"..") {
            return None;
        }
        let mut rest = steps.join("/");
        if kind.is_dir() {
            out.folders.insert(rest);
            continue;
        }
        if rest.is_empty() || is_nested(&rest) {
            continue;
        }
        // npm installs it under the other name.
        if let Some(folder) = rest.strip_suffix(".gitignore")
            && (folder.is_empty() || folder.ends_with('/'))
        {
            rest = format!("{folder}.npmignore");
        }
        let exec = entry.header().mode().ok()? & 0o100 != 0;
        let size = usize::try_from(entry.size()).ok()?;
        if size as u64 > MAX_UNPACKED {
            return None;
        }
        let mut content = Vec::new();
        entry.read_to_end(&mut content).ok()?;
        if content.len() != size || !folded.insert(rest.to_lowercase()) {
            return None;
        }
        if rest == "package.json" {
            manifest = serde_json::from_slice::<Manifest>(&content).ok();
        }
        out.files
            .insert(rest, (object("blob", &content).ok()?, exec));
    }
    // npm makes the commands a manifest names executable.
    let bin = manifest.and_then(|m| m.bin);
    let commands: Vec<String> = match bin {
        Some(serde_json::Value::String(one)) => vec![one],
        Some(serde_json::Value::Object(map)) => map
            .into_iter()
            .filter_map(|(_, path)| path.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    for command in commands {
        let steps = command.split('/').filter(|step| !matches!(*step, "" | "."));
        if let Some((_, exec)) = out.files.get_mut(&steps.collect::<Vec<_>>().join("/")) {
            *exec = true;
        }
    }
    Some(out)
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
