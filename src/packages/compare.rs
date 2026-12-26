// SPDX-License-Identifier: Apache-2.0
//! Comparing a package with what it should be. [`Standing`] is made here alone: its field is private to this module, so no adapter can
//! give one.

use std::collections::{BTreeMap, HashSet};
use std::io::Read;

use super::archive::{self, Archive, MAX_ARCHIVE};
use super::cache::is_plain;
use super::commit::tree_of;
use super::{
    Adapter, Hash, Layout, Look, Package, Project, Reference, Swap, TOLERATED, is_tolerated,
};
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
    pub altered: Option<PackageAltered>,
    pub doubted: Option<PackageDoubted>,
}

/// Compares the package at `folder`, whose files are `files` by path in the stage and in the package.
pub(super) fn installed(
    look: &Look,
    project: &dyn Project,
    folder: &str,
    files: &[(&str, &str)],
) -> Result<Installed, Incomplete> {
    let adapter = look.manager.adapter;
    let claim = project.claim(folder);
    let is_short = |p: &Package| p.name.len() <= MAX_CLAIM && p.version.len() <= MAX_CLAIM;
    let is_package = |p: &Package| is_short(p) && adapter.is_package(p);
    let declared = claim.declared.filter(is_short);
    let by_lockfile = claim.lockfile.map(|package| package.to_string());
    let doubted = (!claim.doubts.is_empty()).then(|| PackageDoubted {
        path: folder.to_owned(),
        claims: declared.as_ref().map(Package::to_string),
        lockfile: by_lockfile.filter(|text| text.len() <= 2 * MAX_CLAIM),
        why: claim.doubts,
    });
    let ask = claim.ask.ok().filter(is_package);
    let of = |standing, package: Option<Package>, altered| Installed {
        standing: Standing(standing),
        may_be_asked: ask.is_some() && ask == package,
        package,
        altered,
        doubted: doubted.clone(),
    };
    let unknown = || match &ask {
        Some(package) => of(Compared::Claimed, Some(package.clone()), None),
        None => of(Compared::Unconfirmed, declared.clone(), None),
    };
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
            (package, integrity, by_file(look, folder, files, &published))
        }
        Some(Reference::Commit {
            package,
            object,
            name,
        }) if is_package(&package) => {
            let tree = look
                .at(&object, MAX_ARCHIVE)
                .and_then(|file| tree_of(file, &name));
            let Some(tree) = tree else {
                return Ok(unknown());
            };
            let integrity = format!("git:{}", crate::repo::hex(&name));
            (package, integrity, by_folder(look, files, &tree))
        }
        _ => return Ok(unknown()),
    };
    if differences.count == 0 {
        return Ok(of(Compared::Intact, Some(package), None));
    }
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
    // What differs is told all the same.
    Ok(match is_swap {
        true if ask.as_ref() == Some(&package) => {
            of(Compared::Claimed, Some(package), Some(altered))
        }
        // Nobody can tell.
        true => of(Compared::Unconfirmed, declared.clone(), Some(altered)),
        false => of(Compared::Altered, declared.clone(), Some(altered)),
    })
}

/// How `files` differ from the first layout of `published`.
fn by_file(
    look: &Look,
    folder: &str,
    files: &[(&str, &str)],
    published: &Published,
) -> Differences {
    let stage = look.stage;
    let wanted = published.layouts.first().map(|layout| &layout.0);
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
        if kind == Kind::Dir && (filled.contains(path) || published.folders.contains(*rest)) {
            continue;
        }
        seen.insert(*rest);
        if stage.tolerated.contains(*path) {
            continue;
        }
        let want = wanted.and_then(|files| files.get(*rest));
        let same = want.is_some_and(|want| {
            Some(&want.id()) == id
                && kind
                    == Kind::File {
                        exec: want.is_exec(),
                    }
        });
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
    for (rest, want) in wanted.into_iter().flatten() {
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
                original: Some(original(&want.id())),
            });
        }
    }
    differences
}

/// How `files` differ from the folder whose hash is `tree`: by one difference, at the package itself. git has no empty folder, so one is a
/// difference. The files that are let through are all the commit's, or none is.
fn by_folder(look: &Look, files: &[(&str, &str)], tree: &Id) -> Differences {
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
    let state = of(false);
    let mut differences = Differences::default();
    if state != Some(*tree) && of(true) != Some(*tree) {
        differences.add(PackageDifference {
            path: ".".to_owned(),
            kind: PathDifference::Modified,
            state: state.map(|id| swhid(Kind::Dir, &id)),
            original: Some(swhid(Kind::Dir, tree)),
        });
    }
    differences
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
}

pub(super) fn original(id: &Id) -> String {
    swhid(Kind::File { exec: false }, id)
}

/// What the tool makes of an archive.
pub(crate) struct Published {
    layouts: Vec<Layout>,
    /// The folders above the archive's files, and those that are entries of their own: the tools make them all.
    folders: HashSet<String>,
    contents: Vec<Id>,
}

/// A file one package takes from another.
pub(crate) struct Given(archive::File);

impl Published {
    /// What `adapter` says its tool makes of `archive`, when that has the hash `wanted`. `None` when it has another, when it cannot be read
    /// within the bounds, and when a layout has a path that is not plain.
    pub(crate) fn read(
        adapter: &dyn Adapter,
        archive: impl Read,
        wanted: &Hash,
        late: &dyn Fn() -> bool,
    ) -> Option<Published> {
        let archive = archive::read(archive, wanted, &adapter.wants(), late)?;
        Published::of(adapter, archive)
    }

    pub(super) fn of(adapter: &dyn Adapter, archive: Archive) -> Option<Published> {
        let layouts = adapter.layouts(&archive);
        let is_good = |layout: &Layout| layout.0.keys().all(|path| is_plain(path));
        if layouts.is_empty() || !layouts.iter().all(is_good) {
            return None;
        }
        let contents = layouts.iter().flat_map(|layout| contents_of(&layout.0));
        Some(Published {
            contents: contents.flatten().collect(),
            folders: archive.into_folders(),
            layouts,
        })
    }

    /// The hashes the package's folder can have as the composition gives them, when nothing was done to it since: two tools, or two versions
    /// of one, do not make the same of an archive.
    pub(crate) fn contents(&self) -> &[Id] {
        &self.contents
    }

    /// The file of `swap`, as another package has it to give.
    pub(crate) fn to_give(&self, swap: &Swap) -> Option<Given> {
        let mut file = self.layouts.first()?.0.get(swap.path)?.clone();
        // The install script makes it so.
        file.set_exec(true);
        Some(Given(file))
    }

    /// [`Published::contents`] with the file of `swap` that was given.
    pub(crate) fn swapped(&self, swap: &Swap, given: &Given) -> Vec<Id> {
        let of = |layout: &Layout| {
            let mut files = layout.0.clone();
            files.get_mut(swap.path)?.clone_from(&given.0);
            Some(contents_of(&files))
        };
        let all = self.layouts.iter().filter_map(of);
        all.flatten().flatten().collect()
    }

    #[cfg(test)]
    pub(super) fn layout(&self) -> (&BTreeMap<String, archive::File>, &HashSet<String>) {
        (&self.layouts[0].0, &self.folders)
    }
}

/// The hashes of a folder with `files`: without those let through wherever they are, and without any other of such a name,
/// which Finder writes over.
fn contents_of(files: &BTreeMap<String, archive::File>) -> [Option<Id>; 2] {
    let of = |any: bool| {
        let own = files.iter().filter(|(path, file)| {
            let kind = Kind::File {
                exec: file.is_exec(),
            };
            let first = || {
                let named = TOLERATED.iter().find(|(name, _)| *name == split(path).1);
                Some(match named.filter(|_| any) {
                    Some((_, magic)) => magic.to_vec(),
                    None => file.first().to_vec(),
                })
            };
            !is_tolerated(path, kind, first)
        });
        folder_of(own.map(|(path, f)| (path.clone(), Kind::File { exec: f.is_exec() }, f.id())))
    };
    [of(false), of(true)]
}
