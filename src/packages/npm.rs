// SPDX-License-Identifier: Apache-2.0
//! npm's packages and pnpm's: one adapter, since they share the layout, the registry and the evidence of where a package came from.
//!
//! The archive is the one with the hash that the lockfile has for the package, wherever it came from, when npm's cache of this user has it.
//! npm's own index says besides whether it came from the public registry under that name and version. That is as good as npm was when it
//! fetched it: a project's `.npmrc` can send npm through a proxy that answers for the registry.

pub(crate) mod pnpm;
pub(crate) mod signatures;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::archive::{Archive, File, Wants};
use super::cache::is_plain;
use super::compare::MAX_CLAIM;
use super::{
    Adapter, Beside, Claim, Host, Layout, Layouts, Lock as Named, Look, NotAsked, Package, Place,
    Project, Reference, Swap, above, folded, led_to,
};
use crate::spec::passes_tests;
use crate::stage::tree::{Kind, split};
use crate::state::{Incomplete, PackageDoubt, PackageLinked};
use pnpm::{Holder, Registries};
use signatures::{
    KEYS, REGISTRY, Registry, came_as, content, integrity_of, is_name, is_version, sha512_of,
    url_of,
};

/// The lockfile. The nearest one above a package's outermost `node_modules` speaks for it.
const LOCK: &str = "package-lock.json";
/// The one npm goes by where there are both, and the only one it reads in a package. It is not read here.
const SHRINKWRAP: &str = "npm-shrinkwrap.json";
/// The most bytes read of all of them, and of a package's manifest.
const MAX_LOCK: u64 = 32 << 20;
const MAX_MANIFEST: u64 = 1 << 20;
/// The most lockfiles read of npm, and of pnpm. A project with more above its packages, or with too large ones, is not read.
const MAX_LOCKS: usize = 64;
/// The most entries of one that are told apart. One with more vouches for nothing, whatever it says.
const MAX_ENTRIES: usize = 1 << 18;
const MODULES: &str = "node_modules";
const MANIFEST: &str = "package.json";
/// Where pnpm keeps the packages, in the `node_modules` at the root.
const PNPM: &str = ".pnpm";
/// The most bytes of a script pnpm makes of a command, and the most links followed to the file it runs.
const MAX_SCRIPT: u64 = 64 * 1024;
const MAX_LINKS: usize = 16;
/// The most bytes read of what pnpm keeps of the registry's word on a package, for all its versions.
const MAX_RECORD: u64 = 64 << 20;
/// The places of the two caches in [`Adapter::caches`].
const NPM_CACHE: usize = 0;
const PNPM_CACHE: usize = 1;

/// The adapter of the public registry's packages.
pub(crate) static NPM: Npm = Npm::signed_by(KEYS);

/// npm and pnpm, with a registry that signs with some keys.
pub(crate) struct Npm {
    registry: Registry,
}

impl Npm {
    /// With the registry whose keys are these.
    pub(crate) const fn signed_by(keys: &'static [(&'static str, &'static str)]) -> Npm {
        Npm {
            registry: Registry { keys },
        }
    }
}

impl Adapter for Npm {
    fn name(&self) -> &'static str {
        "npm"
    }

    fn manifest(&self) -> &'static str {
        MANIFEST
    }

    fn caches(&self) -> Vec<Option<PathBuf>> {
        vec![npm_cache(), pnpm::cache()]
    }

    fn is_package(&self, package: &Package) -> bool {
        is_name(&package.name) && is_version(&package.version)
    }

    fn tops(&self, look: &Look) -> Result<Vec<String>, Incomplete> {
        let folders = look.entries().filter(|(path, kind)| {
            *kind == Kind::Dir && split(path).1 == MODULES && outermost(path) == Some(path)
        });
        Ok(folders.map(|(path, _)| path.to_owned()).collect())
    }

    fn project<'a>(&'a self, look: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete> {
        Ok(Box::new(Tree::read(look)?))
    }

    fn wants(&self) -> Wants {
        Wants {
            without: Some(MODULES),
            texts: &[MANIFEST],
            apart: Some(".gitignore"),
            sha256: false,
            commands: true,
        }
    }

    /// As npm leaves it, then as pnpm does, with its commands executable and before they are.
    fn layouts<'a>(&'a self, archive: &'a Archive) -> Layouts<'a> {
        // npm installs a `.gitignore` under the other name, unless there is one of that name.
        let as_npm = || {
            let mut files = archive.files().clone();
            for (path, file) in archive.apart() {
                let other = format!("{}.npmignore", &path[..path.len() - ".gitignore".len()]);
                files.entry(other).or_insert_with(|| file.clone());
            }
            files
        };
        // pnpm keeps every name, and makes a command executable only where it is one of something.
        let as_pnpm = || {
            let mut files = archive.files().clone();
            files.extend(archive.apart().iter().cloned());
            for file in files.values_mut() {
                file.set_exec(file.is_exec_for_any());
            }
            files
        };
        let manifest = archive.text(MANIFEST);
        let manifest = manifest.and_then(|text| serde_json::from_slice::<Manifest>(text).ok());
        let with_commands = move |mut files: BTreeMap<String, File>| {
            let commands = manifest.as_ref().map(|manifest| commands(manifest, &files));
            for command in commands.into_iter().flatten() {
                if let Some(file) = files.get_mut(&command) {
                    file.make_command();
                }
            }
            files
        };
        let nth = move |n| match n {
            0 => with_commands(as_npm()),
            1 => with_commands(as_pnpm()),
            _ => as_pnpm(),
        };
        Box::new((0..3).map(nth).map(Layout))
    }

    /// What npm or pnpm keeps for itself of what it installed. What it holds is not looked at.
    fn is_own_list(&self, path: &str, kind: Kind) -> bool {
        is_own_list(path, kind)
    }

    fn is_commands(&self, folder: &str) -> bool {
        folder.ends_with("/.bin")
    }

    /// npm goes by one of two names, and pnpm can be set to have a lockfile for each branch.
    fn lockfile(&self, name: &str) -> Option<&'static str> {
        // Asked of every entry of a project.
        if !name.starts_with(['n', 'N', 'p', 'P']) {
            return None;
        }
        let name = folded(name);
        match &name[..] {
            LOCK | SHRINKWRAP => Some(LOCK),
            _ => (name.starts_with("pnpm-lock.") && name.ends_with(".yaml")).then_some(pnpm::LOCK),
        }
    }

    fn swap(&self) -> Option<&'static Swap> {
        Some(&Swap {
            name: "esbuild",
            path: "bin/esbuild",
            from: "@esbuild/",
        })
    }

    /// Of what npm installed. What pnpm did is told by what it keeps of that itself.
    fn unasked_since(&self, settings: &[String], folder: &str) -> Option<&'static str> {
        let is_set = settings.iter().any(|word| word == Setting::Registry.word());
        (is_set && in_store(folder).is_none()).then_some("the project's .npmrc sets another")
    }

    fn host(&self) -> Option<&dyn Host> {
        Some(&self.registry)
    }
}

/// What is known of the packages of a project.
struct Tree<'a> {
    look: &'a Look<'a>,
    /// The lockfiles, by their folder.
    npm: BTreeMap<String, Lock>,
    pnpm: pnpm::Locks,
    /// Those that have the name of one in other letters. A disk that ignores case opens them as the tool's, so a package that no other has is compared by them.
    /// They vouch for none: the engine finds no lockfile under the path that is given for one.
    npm_in_other_letters: BTreeMap<String, Lock>,
    pnpm_in_other_letters: pnpm::Locks,
    /// Where pnpm installed from, by the `node_modules` it installed in.
    registries: BTreeMap<String, Registries>,
    /// The settings in the project's `.npmrc` files by which npm can have been given another archive than the registry's.
    settings: Vec<Setting>,
    /// Whether the project sends npm to another registry, or can: the lockfile can then have the public address for a package of that one.
    npm_elsewhere: bool,
    /// The links to each folder of a package. Made when the first package is asked about.
    links: OnceLock<HashMap<String, Vec<&'a str>>>,
}

impl<'a> Tree<'a> {
    fn read(look: &'a Look<'a>) -> Result<Tree<'a>, Incomplete> {
        // By whether the name is in other letters.
        let (mut npm, mut pnpm) = (
            <[BTreeMap<_, _>; 2]>::default(),
            <[BTreeMap<_, _>; 2]>::default(),
        );
        // The folders of packages, as a disk that ignores case has them.
        let folders = look.entries().map(|(path, _)| path);
        let folders = folders.filter(|path| owner(path) == Some(path));
        let folders: HashSet<String> = folders.map(folded).collect();
        let mut bytes = MAX_LOCK;
        let (mut npms, mut pnpms) = (MAX_LOCKS, MAX_LOCKS);
        let mut needs = MAX_ENTRIES;
        let governing = governing(look);
        let [of_npm, of_pnpm] = [LOCK, pnpm::LOCK].map(|name| lockfiles(look, name));
        // First those that govern a package: without one of these nothing can be said. Another says at most what a link leads to.
        for governs in [true, false] {
            let is_next = |(path, _): &&(&str, bool)| governing.contains(split(path).0) == governs;
            let mut read = |path: &str, files: &mut usize| {
                if look.is_late() {
                    return Err(Incomplete::OutOfTime);
                }
                match look.lockfile(path, &mut bytes, files) {
                    Err(_) if !governs => Ok(None),
                    text => text,
                }
            };
            for (path, is_other) in of_npm.iter().filter(is_next) {
                let Some(text) = read(path, &mut npms)? else {
                    continue;
                };
                let above = split(path).0;
                let is_there = |folder: &str| {
                    let path = join(above, folder);
                    owner(&path) == Some(&path) && look.kind(&path).is_some()
                };
                let is_known = |folder: &str| folders.contains(&folded(&join(above, folder)));
                if let Some(lock) = Lock::read(&text, &is_there, &is_known) {
                    npm[usize::from(*is_other)].insert(above.to_owned(), lock);
                }
            }
            for (path, is_other) in of_pnpm.iter().filter(is_next) {
                if let Some(lock) =
                    read(path, &mut pnpms)?.and_then(|text| pnpm::locked(&text, &mut needs))
                {
                    pnpm[usize::from(*is_other)].insert(split(path).0.to_owned(), lock);
                }
            }
        }
        let [npm, npm_in_other_letters] = npm;
        let [pnpm, pnpm_in_other_letters] = pnpm;
        let settings = npm_settings(look);
        // What is not read could name one.
        let is_elsewhere =
            |s: &Setting| matches!(s, Setting::Registry | Setting::OtherFile | Setting::Unread);
        Ok(Tree {
            look,
            npm,
            pnpm,
            npm_in_other_letters,
            pnpm_in_other_letters,
            registries: registries(look),
            npm_elsewhere: settings.iter().any(is_elsewhere),
            settings,
            links: OnceLock::new(),
        })
    }

    /// The links in the folders of packages to the folder of one, by that folder.
    fn links(&self) -> &HashMap<String, Vec<&'a str>> {
        self.links.get_or_init(|| {
            let mut links: HashMap<String, Vec<&str>> = HashMap::new();
            let all = self
                .look
                .entries()
                .filter(|(path, kind)| *kind == Kind::Link && owner(path) == Some(path));
            for (path, _) in all {
                // What was not looked at then is in no record: one that is late has none.
                if self.look.is_late() {
                    break;
                }
                let to = self
                    .look
                    .target(path)
                    .and_then(|target| led_to(path, &target));
                if let Some(to) = to.filter(|to| owner(to) == Some(to)) {
                    links.entry(to).or_default().push(path);
                }
            }
            links
        })
    }

    /// What does not agree when the link at `link` leads to `package`: the lockfile has another there. `None` when it has this one, and when
    /// it has none there or one that has no version.
    fn astray(&self, link: &str, package: &Package) -> Option<PackageDoubt> {
        let by_npms = || {
            let locks = [&self.npm, &self.npm_in_other_letters];
            let mut locks = locks.iter().filter_map(|locks| lock_of(locks, link));
            let own = locks.find_map(|(at, lock)| lock.packages.get(key_in(at, link)))?;
            Some(BTreeSet::from([own.package(link)?.to_string()]))
        };
        let by_npms = by_npms();
        let wanted = by_npms.as_ref().or_else(|| self.needed_by_pnpms(link))?;
        if wanted.contains("") || wanted.contains(&package.to_string()) {
            return None;
        }
        let of_name = format!("{}@", package.name);
        let has_name = |first: &String| first.starts_with(&of_name);
        if wanted.range(of_name.clone()..).next().is_some_and(has_name) {
            return Some(PackageDoubt::OtherVersion);
        }
        // Under a name that is not its own, a link to it is told as what it is.
        (named_by(link) == Some(&package.name)).then_some(PackageDoubt::OtherName)
    }

    /// What pnpm's lockfile has at `link`: for a folder of the project, or for the package whose folder in pnpm's store it is in.
    fn needed_by_pnpms(&self, link: &str) -> Option<&BTreeSet<String>> {
        let locks = [&self.pnpm, &self.pnpm_in_other_letters];
        let (at, lock) = locks.iter().find_map(|locks| lock_of(locks, link))?;
        let (holder, name) = match in_store(link) {
            Some(rest) => {
                let (step, name) = rest.split_once("/node_modules/")?;
                (Holder::Package(pnpm::holder_in(step).to_owned()), name)
            }
            None => {
                let top = outermost(link)?;
                let folder = split(top).0;
                let folder = if folder == at {
                    "."
                } else {
                    key_in(at, folder)
                };
                (Holder::Folder(folder.to_owned()), key_in(top, link))
            }
        };
        lock.needs.get(&holder)?.get(name)
    }

    /// Whether pnpm's lockfile has `package`, which is at `folder`, from the public registry.
    fn is_pnpms(&self, folder: &str, package: &Package) -> bool {
        let lock = lock_of(&self.pnpm, folder);
        let Some(hash) = lock.and_then(|(_, lock)| lock.packages.get(&package.to_string())) else {
            return false;
        };
        let from = outermost(folder).and_then(|top| self.registries.get(top));
        // Without the name of the registry, the public one's own word on this archive.
        let is_told = || {
            let files = self.look.files();
            is_name(&package.name)
                && pnpm::records(&package.name).any(|file| {
                    let text = files.read(PNPM_CACHE, &file, MAX_RECORD);
                    holds(&text.unwrap_or_default(), format!("\"{hash}\"").as_bytes())
                })
        };
        from.is_some_and(|from| from.has_public(&package.name)) || is_told()
    }

    /// What pnpm's lockfile says of `package`, which the manifest at `folder` says it is, and whether it can vouch for it. The lockfile has no
    /// folders, so only where the name of the folder in pnpm's store says that this very version belongs there: a package anywhere else can be in
    /// the place of another.
    fn named_by_pnpms(&self, folder: &str, package: &Package) -> Option<(Named, bool)> {
        let (step, name) = in_store(folder)?.split_once("/node_modules/")?;
        (name == package.name && pnpm::is_kept_in(step, package)).then_some(())?;
        let package_at = package.to_string();
        let has = |(_, lock): &(&str, &pnpm::Lock)| lock.packages.contains_key(&package_at);
        let own = lock_of(&self.pnpm, folder).filter(has);
        let other = || lock_of(&self.pnpm_in_other_letters, folder);
        let (at, lock) = own.or_else(other)?;
        let hash = lock.packages.get(&package_at)?;
        let vouches = |lock: &pnpm::Lock, has_to: bool| match &lock.archives {
            Some(all) => match all.get(&package_at) {
                Some(own) => own.as_ref() == Some(hash),
                None => !has_to,
            },
            None => false,
        };
        let named = Named {
            path: join(at, pnpm::LOCK),
            package: package.clone(),
            hash: sha512_of(hash)?,
        };
        // One above that has this folder as a workspace governs it, whatever it has.
        let agrees = |up: &str, lock: &pnpm::Lock| {
            let is_ours = lock.importers.contains_key(&folded(key_in(up, at)));
            vouches(lock, is_ours)
        };
        let holder = split(outermost(key_in(at, folder))?).0;
        let is_sure = lock.is_of(holder)
            && vouches(lock, true)
            && self.is_alone(&self.pnpm, pnpm::LOCK, at, agrees);
        Some((named, is_sure))
    }

    /// What npm's lockfile in `at` says in `locked`, its entry for `folder`, and whether it can vouch for the package there.
    fn named_by_npms(
        &self,
        folder: &str,
        at: &str,
        lock: &Lock,
        locked: &Locked,
    ) -> Option<(Named, bool)> {
        let named = |locked: &Locked, path| {
            Some(Named {
                path,
                package: locked.package(folder)?,
                hash: sha512_of(locked.integrity.as_deref()?)?,
            })
        };
        let own = named(locked, join(at, LOCK))?;
        // One that has the folder says the same of it. One that does not is of another project, but when it has the folder of this lockfile as a
        // workspace: it then governs that folder too, and has no such package.
        let agrees = |up: &str, lock: &Lock| {
            let other = lock.packages.get(key_in(up, folder));
            let is_same = |other| {
                let is_own = !self.is_by_another(folder, up, lock, other);
                is_own
                    && named(other, String::new())
                        .is_some_and(|other| other.package == own.package && other.hash == own.hash)
            };
            let is_ours = || lock.workspaces.contains(&folded(key_in(up, at)));
            lock.is_sure && other.map_or_else(|| !is_ours(), is_same)
        };
        let is_sure = lock.is_sure
            // What is in pnpm's store is not npm's work.
            && in_store(folder).is_none()
            && !self.is_by_another(folder, at, lock, locked)
            && self.is_alone(&self.npm, LOCK, at, agrees);
        Some((own, is_sure))
    }

    /// Whether `locked`, the entry for `folder` of `lock`, the lockfile in `at`, is not of an archive of the package's own: by its address it is of
    /// none, or the package comes in the archive of one that it is in, or by the lockfile in that one.
    fn is_by_another(&self, folder: &str, at: &str, lock: &Lock, locked: &Locked) -> bool {
        let gives = |outer: &str| {
            let entry = lock.packages.get(key_in(at, outer));
            let mut inside = self.look.lockfiles_in(outer, LOCK);
            entry.is_some_and(|e| e.bundle_dependencies.0 || e.has_shrinkwrap.0)
                || inside.any(|path| folded(split(path).1) == SHRINKWRAP)
        };
        let outer = above(folder).filter(|up| owner(up) == Some(up));
        let is_archives = locked.resolved.as_deref().is_none_or(is_archives);
        !is_archives || locked.in_bundle.0 || { outer }.any(gives)
    }

    /// Whether no lockfile of `kind` above the folder `at` says that the one in `at` does not govern its folder: each of them is read, and
    /// `agrees`. What cannot be read could say anything.
    fn is_alone<L>(
        &self,
        locks: &BTreeMap<String, L>,
        kind: &str,
        at: &str,
        agrees: impl Fn(&str, &L) -> bool,
    ) -> bool {
        let ups = above(at).chain((!at.is_empty()).then_some(""));
        { ups }.all(|up| {
            let mut all = self.look.lockfiles_in(up, kind);
            let is_good =
                |path| path == join(up, kind) && locks.get(up).is_some_and(|lock| agrees(up, lock));
            all.all(is_good)
        })
    }
}

impl Project for Tree<'_> {
    fn packages(&self) -> Vec<String> {
        let entries = self.look.entries();
        let folders =
            entries.filter(|(path, kind)| *kind == Kind::Dir && owner(path) == Some(path));
        folders.map(|(path, _)| path.to_owned()).collect()
    }

    /// A `node_modules`, a scope in one, the folder of commands, pnpm's store and each folder in it.
    fn holds(&self, path: &str) -> bool {
        let (above, name) = split(path);
        let in_modules = split(above).1 == MODULES;
        let in_store = split(above).1 == PNPM && split(split(above).0).1 == MODULES;
        let is_open = name.starts_with('@') || matches!(name, PNPM | ".bin");
        name == MODULES || in_modules && is_open || in_store
    }

    fn nested(&self) -> Option<&'static str> {
        Some(MODULES)
    }

    fn named<'b>(&self, folder: &'b str) -> Option<&'b str> {
        named_by(folder)
    }

    /// Links to the folder of a package under its name, and in a `.bin` the links and the scripts for the commands of packages, are npm's or
    /// pnpm's own work. A file or a link in a `node_modules`, a folder whose name starts with a dot, or Yarn's table of packages kept
    /// elsewhere is what Node can load. A link that the lockfile has as one to a folder of the project, whose manifest has the link's
    /// name, is one to a workspace.
    fn beside(
        &self,
        packages: &BTreeSet<String>,
        late: &dyn Fn() -> bool,
    ) -> Result<Beside, Incomplete> {
        beside(self, packages, late)
    }

    fn settings(&self) -> Vec<&'static str> {
        self.settings.iter().map(|setting| setting.word()).collect()
    }

    fn claim(&self, folder: &str) -> Claim {
        let text = self
            .look
            .text(&format!("{folder}/{MANIFEST}"), MAX_MANIFEST);
        let manifest: Option<Manifest> = text.and_then(|text| serde_json::from_str(&text).ok());
        let short = |text: &String| text.len() <= MAX_CLAIM;
        let declared = manifest.and_then(|m| {
            Some(Package {
                name: m.name.filter(short)?,
                version: m.version.filter(short)?,
            })
        });
        let has = |(at, lock): &(&str, &Lock)| lock.packages.contains_key(key_in(at, folder));
        let own = lock_of(&self.npm, folder);
        // One in other letters is read to compare a package by, and gives nobody leave to ask about it.
        let is_own = own.is_some_and(|own| has(&own));
        let other = || lock_of(&self.npm_in_other_letters, folder).filter(has);
        let lock = own.filter(has).or_else(other).or(own);
        let locked = lock.and_then(|(at, lock)| lock.packages.get(key_in(at, folder)));
        let source = locked.and_then(|locked| Source::of(folder, locked));
        let mut doubts = doubts(
            folder,
            declared.as_ref(),
            lock.is_some(),
            locked,
            source.as_ref(),
        );
        // A link is no package, so what it leads to has the doubt.
        let links = self.links().get(folder).into_iter().flatten();
        let astray = |link: &&str| self.astray(link, declared.as_ref()?);
        for why in links.filter_map(astray) {
            if !doubts.contains(&why) {
                doubts.push(why);
            }
        }
        let is_elsewhere = source.as_ref().is_some_and(|s| !s.from_registry) || self.npm_elsewhere;
        let from_registry = source.as_ref().filter(|s| s.from_registry);
        let public = from_registry
            .filter(|_| is_own && !self.npm_elsewhere)
            .map(|s| &s.package);
        let by_npms = || {
            let ((at, lock), locked) = lock.zip(locked)?;
            self.named_by_npms(folder, at, lock, locked)
        };
        let by_pnpms = || self.named_by_pnpms(folder, declared.as_ref()?);
        let (named, is_sure) = by_npms().or_else(by_pnpms).unzip();
        let archive = named.as_ref().and_then(|named| {
            let at = Place::Cache(NPM_CACHE, content(&named.hash)?);
            Some((named, at))
        });
        let is_at_host = from_registry.is_some();
        // npm's own index says that this archive came from the public registry under this name.
        let from_host = from_registry.is_some_and(|source| {
            let hash = sha512_of(&source.integrity);
            hash.is_some() && came_as(&self.look.files(), &source.url) == hash
        });
        let by_pnpm = || declared.as_ref().filter(|p| self.is_pnpms(folder, p));
        let is_good = |p: &&Package| is_name(&p.name) && is_version(&p.version);
        // Then it was asked before, whatever the settings say now. An archive that is there for its hash alone says nothing of who can be asked.
        let by_npm = archive.as_ref().filter(|_| from_host);
        let ask_as_reference = by_npm.map(|(named, _)| &named.package);
        let ask_as_reference = ask_as_reference.filter(is_good).cloned();
        let ask = match public.or_else(by_pnpm) {
            Some(p) if is_good(&p) => Ok(p.clone()),
            Some(_) => Err(NotAsked::NoName),
            None if is_elsewhere => Err(NotAsked::Elsewhere),
            None => Err(NotAsked::NoEvidence),
        };
        let reference = archive.map(|(named, at)| Reference::Archive {
            package: named.package.clone(),
            at,
            hash: named.hash,
            integrity: integrity_of(&named.hash),
        });
        Claim {
            declared,
            lockfile: source.map(|source| source.package),
            ask,
            ask_as_reference,
            at_host: is_at_host,
            doubts,
            reference,
            from_host,
            lock: named.filter(|_| is_sure == Some(true)),
        }
    }
}

/// What a lockfile says, by the package's folder, of the folders the stage has. Only one of version 2 or later says so.
#[derive(Default)]
struct Lock {
    packages: HashMap<String, Locked>,
    /// Whether npm reads the same in it: it has its packages by folder, all of them in one place, and each folder in one way alone, once. Else
    /// it vouches for no package.
    is_sure: bool,
    /// The folders of the project it has, or has a link to, [`folded`].
    workspaces: HashSet<String>,
}

impl Lock {
    /// Reads `text`, keeping only what is of a folder or link that `is_there`: a lockfile can have any number more. One of these that `is_known` is
    /// there in other letters.
    fn read(
        text: &str,
        is_there: &dyn Fn(&str) -> bool,
        is_known: &dyn Fn(&str) -> bool,
    ) -> Option<Lock> {
        let mut lock = Lock::default();
        let mut json = serde_json::Deserializer::from_str(text);
        let whole = Whole {
            is_there,
            is_known,
            lock: &mut lock,
        };
        whole.deserialize(&mut json).ok()?;
        json.end().ok()?;
        Some(lock)
    }
}

struct Whole<'a> {
    is_there: &'a dyn Fn(&str) -> bool,
    is_known: &'a dyn Fn(&str) -> bool,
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
        let mut is_met = false;
        while let Some(key) = map.next_key::<String>()? {
            if key == "packages" {
                // As `JSON.parse` has it, the last one counts.
                let is_second = std::mem::replace(&mut is_met, true);
                self.lock.packages.clear();
                let packages = Packages {
                    is_there: self.is_there,
                    is_known: self.is_known,
                    lock: self.lock,
                };
                self.lock.is_sure = map.next_value_seed(packages)? && !is_second;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

struct Packages<'a> {
    is_there: &'a dyn Fn(&str) -> bool,
    is_known: &'a dyn Fn(&str) -> bool,
    lock: &'a mut Lock,
}

/// Gives whether each folder is written in the one way npm writes it, and once. npm takes `./node_modules/a` for `node_modules/a`, and a disk
/// that ignores case has one folder for `a` and `A`.
impl<'de> DeserializeSeed<'de> for Packages<'_> {
    type Value = bool;
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<bool, D::Error> {
        from.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Packages<'_> {
    type Value = bool;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the packages of a lockfile")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
        let mut met = HashSet::new();
        let mut is_sure = true;
        while let Some(folder) = map.next_key::<String>()? {
            // The one of the project itself has no name.
            let is_one = folder.is_empty() || is_plain(&folder) && !folder.contains('\\');
            // What is met after the first doubt is not kept.
            is_sure = is_sure && is_one && met.len() < MAX_ENTRIES && met.insert(folded(&folder));
            if is_sure && !in_modules(&folder) {
                self.lock.workspaces.insert(folded(&folder));
            }
            if (self.is_there)(&folder) {
                let locked: Locked = map.next_value()?;
                let to = locked.resolved.as_deref().filter(|_| locked.link);
                self.lock.workspaces.extend(to.map(|to| folded(&plain(to))));
                self.lock.packages.insert(folder, locked);
            } else {
                is_sure &= !(self.is_known)(&folder);
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(is_sure)
    }
}

/// What the lockfile says of one folder.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Locked {
    /// Only when it is not the folder's.
    name: Option<String>,
    version: Option<String>,
    resolved: Option<String>,
    integrity: Option<String>,
    #[serde(default)]
    link: bool,
    /// Whether it comes in the archive of the package it is in, what comes in its own, and whether it has a lockfile of its own. Of any kind, so
    /// that a lockfile is read whatever is there.
    #[serde(default)]
    in_bundle: Flag,
    #[serde(default)]
    bundle_dependencies: Flag,
    #[serde(default)]
    has_shrinkwrap: Flag,
}

impl Locked {
    /// The package the entry of `folder` is of; `None` for a link, and for one with no version.
    fn package(&self, folder: &str) -> Option<Package> {
        let name = self.name.as_deref().or_else(|| named_by(folder))?;
        (!self.link).then_some(Package {
            name: name.to_owned(),
            version: self.version.clone()?,
        })
    }
}

/// Whether a field is set, whatever it is set to: `false`, `null` and an empty list are not. Of what is there nothing is kept, since a project can write
/// there as much as a lockfile can have.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Flag(bool);

impl<'de> Deserialize<'de> for Flag {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Flag, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Flag;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("any value")
            }
            fn visit_bool<E>(self, is: bool) -> Result<Flag, E> {
                Ok(Flag(is))
            }
            fn visit_unit<E>(self) -> Result<Flag, E> {
                Ok(Flag(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Flag, E> {
                Ok(Flag(true))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Flag, E> {
                Ok(Flag(true))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Flag, E> {
                Ok(Flag(true))
            }
            fn visit_str<E>(self, _: &str) -> Result<Flag, E> {
                Ok(Flag(true))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<Flag, A::Error> {
                let mut is = false;
                while all.next_element::<IgnoredAny>()?.is_some() {
                    is = true;
                }
                Ok(Flag(is))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> Result<Flag, A::Error> {
                while all.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Flag(true))
            }
        }
        from.deserialize_any(Any)
    }
}

/// The parts of a manifest that are read.
#[derive(Deserialize)]
struct Manifest {
    name: Option<String>,
    version: Option<String>,
    bin: Option<serde_json::Value>,
    directories: Option<serde_json::Value>,
}

/// The package folder `path` is or is in, the innermost one. A name that starts with a dot, `.bin` for one, is npm's own
/// and no package's. Packages are installed in the `node_modules` of the project's folders and in the one at the root of a
/// package: any deeper in a package came with it, and is a folder of its own files.
fn owner(path: &str) -> Option<&str> {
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

/// The path of `folder` in pnpm's store, when it is in the one of its outermost `node_modules`.
fn in_store(folder: &str) -> Option<&str> {
    let rest = folder.strip_prefix(outermost(folder)?)?;
    rest.strip_prefix('/')?
        .strip_prefix(PNPM)?
        .strip_prefix('/')
}

/// Whether `rest`, a path in a package, is of what is installed in it.
fn is_nested(rest: &str) -> bool {
    rest.split('/').next() == Some(MODULES)
}

/// Whether `path` is in a `node_modules`, or is one.
fn in_modules(path: &str) -> bool {
    path.split('/').any(|step| step == MODULES)
}

/// npm's cache of this user, by the variable npm reads, else in the home directory.
fn npm_cache() -> Option<PathBuf> {
    let set = ["npm_config_cache", "NPM_CONFIG_CACHE"]
        .iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from);
    set.or_else(|| Some(std::env::home_dir()?.join(".npm")))
        .filter(|path| path.is_absolute())
}

/// The folders above a `node_modules` with a package in it: a lockfile in one of them governs that, or an outer one that can say otherwise.
fn governing<'a>(look: &Look<'a>) -> HashSet<&'a str> {
    let folders = look.entries().filter(|(_, kind)| *kind == Kind::Dir);
    let packages = folders.filter(|(path, _)| owner(path) == Some(path));
    let tops: HashSet<&str> = packages.filter_map(|(path, _)| outermost(path)).collect();
    tops.into_iter()
        .flat_map(|top| above(top).chain([""]))
        .collect()
}

/// The lockfiles with this name in the project's own folders, those nearest the root first, and whether each has it in other letters. Only one that is alone
/// so is taken.
fn lockfiles<'a>(look: &Look<'a>, name: &str) -> Vec<(&'a str, bool)> {
    // Asked of every entry of a project.
    let first = name.as_bytes()[0];
    let is_so = |path: &str| {
        let own = split(path).1;
        let starts = { own.bytes().next() }.is_some_and(|b| b.to_ascii_lowercase() == first);
        starts && folded(own) == name
    };
    let files = look
        .entries()
        .filter(|(path, kind)| *kind != Kind::Dir && is_so(path) && !in_modules(path));
    let mut by_folder: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (path, _) in files {
        by_folder.entry(split(path).0).or_default().push(path);
    }
    let one = |all: Vec<&'a str>| {
        let own = all.iter().find(|path| split(path).1 == name);
        let own = own.map(|path| (*path, false));
        own.or_else(|| Some((*all.first()?, true)).filter(|_| all.len() == 1))
    };
    let mut files: Vec<_> = by_folder.into_values().filter_map(one).collect();
    files.sort_by_key(|(path, _)| (path.matches('/').count(), *path));
    files
}

/// What pnpm keeps of each installation in the project's own folders.
fn registries(look: &Look) -> BTreeMap<String, Registries> {
    let files = look.entries().map(|(path, _)| path).filter(|path| {
        let (folder, name) = split(path);
        name == pnpm::MODULES_FILE && outermost(folder) == Some(folder)
    });
    let read = |path: &str| {
        let text = look.text(path, MAX_LOCK)?;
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

/// What is beside `packages`. npm's own list in a `node_modules` is nothing that can be loaded, nor are its links in `.bin` to a command that
/// a package declares by that name. An entry of the stage is never reached through a link, so what a link leads to is looked up as it is.
fn beside(
    tree: &Tree,
    packages: &BTreeSet<String>,
    late: &dyn Fn() -> bool,
) -> Result<Beside, Incomplete> {
    let look = tree.look;
    // Of the packages, each read once.
    let mut manifests: HashMap<String, Option<Manifest>> = HashMap::new();
    let mut in_manifest = |folder: &str, is: &dyn Fn(&Manifest) -> bool| {
        let manifest = manifests.entry(folder.to_owned()).or_insert_with(|| {
            let text = look.text(&format!("{folder}/{MANIFEST}"), MAX_MANIFEST)?;
            serde_json::from_str(&text).ok()
        });
        manifest.as_ref().is_some_and(is)
    };
    // The names the manifests of the project's folders declare, each read once.
    let mut names: HashMap<String, Option<String>> = HashMap::new();
    let mut to_project = |path: &str| {
        let target = look.target(path)?;
        let to = led_to(path, &target)?;
        let is_locked = lock_of(&tree.pnpm, path).is_some()
            || lock_of(&tree.npm, path).is_some_and(|(above, lock)| {
                let locked = lock.packages.get(key_in(above, path)).filter(|l| l.link);
                let to_there = |l: &Locked| Some(join(above, l.resolved.as_deref()?));
                locked.and_then(to_there).as_ref() == Some(&to)
            });
        let is_own = look.kind(&to)? == Kind::Dir && !in_modules(&to) && !to.is_empty();
        if !is_locked || !is_own {
            return None;
        }
        let name = names.entry(to).or_insert_with_key(|to| {
            let text = look.text(&format!("{to}/{MANIFEST}"), MAX_MANIFEST)?;
            serde_json::from_str::<Manifest>(&text).ok()?.name
        });
        (name.as_deref() == named_by(path)).then(|| PackageLinked {
            path: path.to_owned(),
            target,
        })
    };
    let mut found = Beside::default();
    for (n, (path, kind)) in look.entries().enumerate() {
        // What a package came with is compared with it.
        let own = owner(path).is_some_and(|package| {
            let rest = path.get(package.len() + 1..);
            packages.contains(package) && rest.is_some_and(|rest| !is_nested(rest))
        });
        if own {
            continue;
        }
        let (folder, name) = split(path);
        let is_folder = kind == Kind::Dir;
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
            let to = match kind {
                Kind::Link => look.target(path).and_then(|target| led_to(path, &target)),
                Kind::File { exec: true } => look.text(path, MAX_SCRIPT).and_then(|text| {
                    let script = pnpm::script(&text)?;
                    let in_place = |folder: &String| is_in_place(path, folder);
                    let target = script.folders.iter().all(in_place).then_some(script.target);
                    followed(look, led_to(path, target?)?)
                }),
                _ => None,
            };
            // The file is one a package has for a command of that name.
            let is_file = |to: &String| matches!(look.kind(to), Some(Kind::File { .. }));
            let is_command = to.filter(is_file).is_some_and(|to| {
                let folder = owner(&to).filter(|folder| packages.contains(*folder));
                folder.is_some_and(|folder| {
                    in_manifest(folder, &|m| declares(m, name, &to[folder.len() + 1..]))
                })
            });
            if is_command {
                found.placed.insert(path.to_owned());
            }
            !is_command
        } else if split(folder).1 == PNPM && split(split(folder).0).1 == MODULES {
            !is_folder && !is_own_list(path, kind)
        } else if modules {
            let own_list = is_own_list(path, kind);
            let scope = is_folder && name.starts_with('@');
            let store = is_folder && name == PNPM;
            !(own_list || store || scope || is_folder && packages.contains(path))
        } else {
            scoped && !packages.contains(path)
        };
        // Beside links to commands a file is let through on no ground: what looks there runs what it finds.
        if !counts || look.is_tolerated(path) && !in_bin {
            continue;
        }
        let is_link = kind == Kind::Link && (modules || scoped);
        if (is_link || n % 1024 == 0) && late() {
            return Err(Incomplete::OutOfTime);
        }
        let to = is_link.then(|| led_to(path, &look.target(path)?)).flatten();
        let to = to.filter(|to| packages.contains(to.as_str()));
        let lock = lock_of(&tree.pnpm, path).map(|(_, lock)| lock);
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
            found.placed.insert(path.to_owned());
            continue;
        }
        match is_link.then(|| to_project(path)).flatten() {
            Some(link) => found.linked.push(link),
            None => found.loose.push(path.to_owned()),
        }
    }
    Ok(found)
}

/// Where `path` leads when each link on the way is followed; `None` when one leaves the project, or there are too many.
fn followed(look: &Look, mut path: String) -> Option<String> {
    for _ in 0..MAX_LINKS {
        let mut ends = path.match_indices('/').map(|(end, _)| end);
        let is_link = |at: &str| look.kind(at) == Some(Kind::Link);
        let Some(end) = ends.find(|end| is_link(&path[..*end])) else {
            return Some(path);
        };
        let to = led_to(&path[..end], &look.target(&path[..end])?)?;
        path = format!("{to}{}", &path[end..]);
    }
    None
}

/// A setting of npm by which it can be given another archive than the public registry's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Setting {
    /// Another registry.
    Registry,
    /// A proxy, for either protocol.
    Proxy,
    /// Certificates are not checked.
    StrictSsl,
    /// Certificates are checked against others than the system's.
    Ca,
    /// Another file with settings, or another folder with one.
    OtherFile,
    /// Something in them could not be read: a file over 1 MiB, one of too many, one that a mask took away, or a key npm makes of something else.
    Unread,
}

impl Setting {
    /// Its word in the record.
    fn word(self) -> &'static str {
        match self {
            Setting::Registry => "registry",
            Setting::Proxy => "proxy",
            Setting::StrictSsl => "strict-ssl",
            Setting::Ca => "ca",
            Setting::OtherFile => "other-file",
            Setting::Unread => "unread",
        }
    }

    /// The one that `line` of a `.npmrc` can be. npm cuts a comment out of a key too, takes `[]` from its end, and reads one between quotes as
    /// JSON, where a list of one word is that word. So all of these signs are left out, wherever they are: a line that npm goes by is never passed
    /// over, and one that it does not go by can count.
    fn of(line: &str) -> Option<Setting> {
        // One with no value is `true`.
        let (key, value) = line.split_once('=').unwrap_or((line, "true"));
        let is_blank = |c: char| c.is_whitespace() || c == '\u{feff}';
        let is_sign = |c: char| is_blank(c) || "\"'[]".contains(c);
        let key = key.split([';', '#']).next().unwrap_or_default();
        let key = key.replace(is_sign, "").to_ascii_lowercase();
        let key = key.replace('_', "-");
        // npm cuts a comment out of a value with no quotes and no escape. Nothing else is left out of one but around it: with a sign in it, it is
        // another.
        let value = match value.contains(['"', '\'', '\\']) {
            true => value,
            false => value.split([';', '#']).next().unwrap_or_default(),
        };
        let value = value.trim_matches(is_blank).trim_matches(['"', '\'']);
        let value = value.to_ascii_lowercase();
        match &key[..] {
            "registry" => (value.trim_end_matches('/') != REGISTRY).then_some(Setting::Registry),
            "proxy" | "http-proxy" | "https-proxy" => Some(Setting::Proxy),
            "strict-ssl" => (value != "true").then_some(Setting::StrictSsl),
            "ca" | "cafile" => Some(Setting::Ca),
            // Below the last is a file with the settings of all projects.
            "userconfig" | "globalconfig" | "prefix" => Some(Setting::OtherFile),
            // A key that npm makes of a variable or of an escape could be any of them.
            key => key.contains(['$', '\\']).then_some(Setting::Unread),
        }
    }
}

/// The settings of [`Tree::settings`], by name alone: a value can hold a password.
fn npm_settings(look: &Look) -> Vec<Setting> {
    let is_npmrc = |path: &str| split(path).1.eq_ignore_ascii_case(".npmrc");
    let mut files = look
        .entries()
        .filter(|(path, kind)| is_npmrc(path) && *kind != Kind::Dir && !in_modules(path));
    let mut found = HashSet::new();
    if look.masked().iter().any(|path| is_npmrc(path)) {
        found.insert(Setting::Unread);
    }
    for (path, _) in files.by_ref().take(MAX_LOCKS) {
        let Some(text) = look.text(path, MAX_MANIFEST) else {
            found.insert(Setting::Unread);
            continue;
        };
        // npm ends a line at a lone CR too.
        found.extend(text.split(['\n', '\r']).filter_map(Setting::of));
    }
    if files.next().is_some() {
        found.insert(Setting::Unread);
    }
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_unstable();
    found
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

/// Whether `address`, as a lockfile has it for a package, is one that npm fetches an archive from, and holds to the hash beside it. It passes over that
/// hash for what is git's, and a folder has none. What could be read in two ways is not taken for one:
///
/// - `file:` and a path that ends as an archive does;
/// - `http://` or `https://`, a plain host in lowercase, with a port or without, and the path of a file, which needs no such end. At the five hosts that npm
///   knows as git's, only the paths that it does not take for a repository.
fn is_archives(address: &str) -> bool {
    if let Some(path) = address.strip_prefix("file:") {
        let path = path.to_ascii_lowercase();
        return [".tgz", ".tar.gz", ".tar"]
            .iter()
            .any(|end| path.ends_with(end));
    }
    let rest = address.strip_prefix("https://");
    let rest = rest.or_else(|| address.strip_prefix("http://"));
    let Some((at, path)) = rest.and_then(|rest| rest.split_once('/')) else {
        return false;
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let (host, port) = at.split_once(':').unwrap_or((at, "443"));
    let is_plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b);
    let is_port = port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok();
    // One that goes up can lead to another path than it seems to.
    let is_dots = |step: &str| {
        matches!(
            &step.to_ascii_lowercase().replace("%2e", ".")[..],
            "." | ".."
        )
    };
    if !address.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        || !is_port
        || host.is_empty()
        || !host.bytes().all(is_plain)
        || path.is_empty()
        || path.ends_with('/')
        || path.split('/').any(is_dots)
    {
        return false;
    }
    let third = path.split('/').nth(2).unwrap_or_default();
    match host.strip_prefix("www.").unwrap_or(host) {
        "github.com" => !matches!(third, "" | "tree"),
        "bitbucket.org" => third == "get",
        "gitlab.com" => path.contains("/-/") || path.contains("/archive.tar.gz"),
        "gist.github.com" => third == "raw",
        "git.sr.ht" => third == "archive",
        _ => true,
    }
}

/// The name a package folder has by its path.
fn named_by(folder: &str) -> Option<&str> {
    folder.rsplit_once("node_modules/").map(|(_, name)| name)
}

/// What does not agree about who a package is.
fn doubts(
    folder: &str,
    declared: Option<&Package>,
    has_lock: bool,
    locked: Option<&Locked>,
    source: Option<&Source>,
) -> Vec<PackageDoubt> {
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
    why
}

/// The paths of the files npm makes commands of: those `bin` names, else all in the folder `directories.bin` names.
fn commands(manifest: &Manifest, files: &BTreeMap<String, File>) -> Vec<String> {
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
fn is_own_list(path: &str, kind: Kind) -> bool {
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

/// Whether `folder`, from the script at `path`, is one the packages are in: Node then loads nothing by the script that is not compared. The
/// test files are left out of what is looked at, and what is among them is not known.
fn is_in_place(path: &str, folder: &str) -> bool {
    let to = led_to(path, folder);
    to.is_some_and(|to| split(&to).1 == MODULES && !passes_tests(&to))
}

#[cfg(test)]
pub(crate) mod tests;
