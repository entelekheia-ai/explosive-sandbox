// SPDX-License-Identifier: Apache-2.0
//! The commit a package is a folder of, as its trees say. Every object is hashed again, so where they were kept does not matter.

use std::collections::{BTreeMap, HashSet};

use super::archive::MAX_DEPTH;
use super::{MAX_MAGIC, TOLERATED};
use crate::repo::{Mode, NoCommit, Repo};
use crate::stage::tree::{Id, Kind, split};

/// The most entries of the trees of one commit, the longest path in it, and the most bytes that its paths take together.
const MAX_ENTRIES: usize = 100_000;
const MAX_PATH: usize = 4096;
const MAX_NAMES: usize = 32 << 20;

/// A file or a link of a commit.
#[derive(Debug, Clone)]
pub(super) struct Tracked {
    pub kind: Kind,
    pub id: Id,
    /// The first bytes of one that has the name of a file that is let through wherever it is; empty for any other, and when they cannot be read.
    pub first: Vec<u8>,
}

/// What a commit has in its folder.
#[derive(Debug, Default)]
pub(super) struct Folder {
    pub files: BTreeMap<String, Tracked>,
    /// The folders that hold any of the others.
    pub folders: HashSet<String>,
    /// The paths at which another repository's files belong, each with the commit of that one.
    pub submodules: BTreeMap<String, Id>,
}

impl Folder {
    /// What the tree `tree` of `repo` has. [`NoCommit::OutOfTime`] when `late()`, and [`NoCommit::Unreadable`] when a tree is not there, is broken or is
    /// over the bounds, and when two of its paths are one as text.
    pub(super) fn read(repo: &Repo, tree: Id, late: &dyn Fn() -> bool) -> Result<Folder, NoCommit> {
        let mut folder = Folder::default();
        let mut left = (MAX_ENTRIES, MAX_NAMES);
        let mut open = vec![(String::new(), tree)];
        while let Some((above, tree)) = open.pop() {
            for entry in repo.tree(tree)? {
                if late() {
                    return Err(NoCommit::OutOfTime);
                }
                // No stage has a name that is no text, so the file is one that is missing.
                let name = String::from_utf8_lossy(&entry.name);
                let path = match &above[..] {
                    "" => name.into_owned(),
                    above => format!("{above}/{name}"),
                };
                let rest = left.0.checked_sub(1).zip(left.1.checked_sub(path.len()));
                let is_within = path.len() <= MAX_PATH && path.split('/').count() <= MAX_DEPTH;
                left = rest.filter(|_| is_within).ok_or(NoCommit::Unreadable)?;
                let kind = match entry.mode {
                    Mode::File { exec } => Kind::File { exec },
                    Mode::Link => Kind::Link,
                    Mode::Dir => {
                        if !folder.folders.insert(path.clone()) {
                            return Err(NoCommit::Unreadable);
                        }
                        open.push((path, entry.id));
                        continue;
                    }
                    Mode::Submodule => {
                        if folder.submodules.insert(path, entry.id).is_some() {
                            return Err(NoCommit::Unreadable);
                        }
                        continue;
                    }
                };
                let is_named = TOLERATED.iter().any(|(name, _)| *name == split(&path).1);
                let first = match is_named && kind != Kind::Link {
                    true => match repo.start_of(entry.id, MAX_MAGIC) {
                        Err(NoCommit::OutOfTime) => return Err(NoCommit::OutOfTime),
                        first => first.unwrap_or_default(),
                    },
                    false => Vec::new(),
                };
                let id = entry.id;
                if folder
                    .files
                    .insert(path, Tracked { kind, id, first })
                    .is_some()
                {
                    return Err(NoCommit::Unreadable);
                }
            }
        }
        Ok(folder)
    }
}
