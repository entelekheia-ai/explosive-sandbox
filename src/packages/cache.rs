// SPDX-License-Identifier: Apache-2.0
//! The files of the user's caches, read within bounds. What a package manager keeps there is no proof of anything: what is read is hashed,
//! or has a signature.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::Place;
use crate::repo::{NoCommit, Repo, Repos};
use crate::stage::tree::Id;

/// The longest path that is followed.
const MAX_PATH: usize = 4096;

/// The caches of one package manager, in the order its adapter names them.
#[derive(Clone, Copy)]
pub(crate) struct Files<'a> {
    pub(super) caches: &'a [Option<PathBuf>],
    /// The repositories in them that are open.
    pub(super) repos: &'a Repos,
}

impl Files<'_> {
    /// What the file at `path` in the cache `nth` has; `None` when it is no regular file of at most `most` bytes, and when the path is not
    /// plain ([`is_plain`]).
    pub(crate) fn read(&self, nth: usize, path: &str, most: u64) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        open(&self.at(nth, path)?, most)?
            .take(most + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= most).then_some(bytes)
    }

    /// The file at `place`, of at most `most` bytes, as it is read; `None` for one that is in the stage.
    pub(crate) fn cached(&self, place: &Place, most: u64) -> Option<impl Read + use<>> {
        match place {
            Place::Stage(_) => None,
            Place::Cache(nth, path) => self.reader(*nth, path, most),
        }
    }

    /// The same as it is read, for what is not to be held whole. Never more than `most` bytes.
    pub(crate) fn reader(&self, nth: usize, path: &str, most: u64) -> Option<std::io::Take<File>> {
        Some(open(&self.at(nth, path)?, most)?.take(most))
    }

    /// The commit that the reference `name`, a full one, has in the bare repository at `path` in the cache `nth`, that of an annotated tag being the one it
    /// is of. `None` when there is none, when `name` does not start with `refs/`, and for what is no such repository.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "no adapter has repositories in its cache yet")
    )]
    pub(crate) fn reference(&self, nth: usize, path: &str, name: &str) -> Option<Id> {
        let resolve = |repo: &Repo| match name.starts_with("refs/") {
            true => repo.resolve(name),
            false => Err(NoCommit::NoSuchCommit),
        };
        self.in_repository(nth, path, resolve).ok()
    }

    /// What `of` reads in the bare repository whose folder is at `path` in the cache `nth` ([`Repos::read`]). An error when the path is not plain
    /// ([`is_plain`]), and when it or a folder on the way to it from the cache is a link.
    pub(super) fn in_repository<T>(
        &self,
        nth: usize,
        path: &str,
        of: impl FnOnce(&Repo) -> Result<T, NoCommit>,
    ) -> Result<T, NoCommit> {
        let folder = || {
            let mut at = self.caches.get(nth)?.as_ref()?.clone();
            for step in is_plain(path).then(|| path.split('/'))? {
                at.push(step);
                at.symlink_metadata().ok().filter(|m| m.is_dir())?;
            }
            Some(at)
        };
        self.repos
            .read(&folder().ok_or(NoCommit::NoRepository)?, of)
    }

    fn at(&self, nth: usize, path: &str) -> Option<PathBuf> {
        let cache = self.caches.get(nth)?.as_ref()?;
        is_plain(path).then(|| cache.join(path))
    }
}

/// Whether `path` stays below the folder it is from: no empty step, none that goes up or stays, and no slash at its start.
pub(super) fn is_plain(path: &str) -> bool {
    path.len() <= MAX_PATH
        && !path.contains('\0')
        && path.split('/').all(|step| !matches!(step, "" | "." | ".."))
}

/// Opens the regular file at `path`, when it has at most `most` bytes. No link is followed as its last step.
fn open(path: &Path, most: u64) -> Option<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.len() <= most).then_some(file)
}
