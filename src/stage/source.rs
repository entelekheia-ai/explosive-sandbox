// SPDX-License-Identifier: Apache-2.0
//! The project's folder as it was opened for the copy, so that all that is read of it is of that folder, whatever has its path later.

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::io_refusal;
use crate::policy::Refusal;
use crate::project_name::checkout;

/// A file or folder, by its volume and its number there.
type Identity = (u64, u64);

/// The folder of a project, open.
pub(super) struct Source {
    pub(super) fd: OwnedFd,
    pub(super) origin: Origin,
}

/// Where a project's folder was when it was opened. It holds nothing open, so a disk is free once the copy is made.
#[derive(Debug)]
pub(super) struct Origin {
    pub(super) path: PathBuf,
    place: Place,
}

#[derive(Debug, PartialEq, Eq)]
struct Place {
    steps: Vec<Step>,
    /// The two folders of git's that the project's commit is read from. They can be elsewhere, as for a linked worktree.
    repository: Option<[Identity; 2]>,
}

/// A folder on the way up from the project, and its `.git`, which says what repository the project is in.
#[derive(Debug, PartialEq, Eq)]
struct Step {
    folder: Identity,
    git: Option<Identity>,
}

impl Source {
    /// Opens the folder at `path`, the canonical path that the policy was held against. A link anywhere in it is refused, and never followed: the path was
    /// resolved before the run waited, so it leads elsewhere by now.
    pub(super) fn open(path: &Path) -> Result<Source, Refusal> {
        let fd = open(path)?;
        let own = { fd.try_clone() }
            .and_then(|fd| File::from(fd).metadata())
            .map(|found| (found.dev(), found.ino()))
            .map_err(|e| io_refusal("read the project", path, &e))?;
        let place = place_of(path).map_err(|e| io_refusal("read the project", path, &e))?;
        if place.steps.first().map(|step| step.folder) != Some(own) {
            return Err(elsewhere(path));
        }
        let path = path.to_owned();
        let origin = Origin { path, place };
        Ok(Source { fd, origin })
    }
}

impl Origin {
    /// Whether the path still leads to this folder, in the folders and under the repository it was in. What was read by the path since it was
    /// opened counts only then.
    pub(super) fn is_in_place(&self) -> bool {
        place_of(&self.path).is_ok_and(|place| place == self.place)
    }
}

fn open(project: &Path) -> Result<OwnedFd, Refusal> {
    let path = CString::new(project.as_os_str().as_encoded_bytes())
        .map_err(|_| Refusal::unkeyed("the project path contains a NUL".to_owned()))?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY | libc::O_CLOEXEC;
    // SAFETY: a valid C string; the returned descriptor is owned here alone.
    let fd = unsafe { libc::open(path.as_ptr(), flags) };
    if fd >= 0 {
        // SAFETY: `open` just returned it.
        return Ok(unsafe { OwnedFd::from_raw_fd(fd) });
    }
    let e = std::io::Error::last_os_error();
    Err(match e.raw_os_error() {
        Some(libc::ELOOP) => elsewhere(project),
        Some(libc::ENOTDIR) => {
            Refusal::unkeyed(format!("project {} is not a directory", project.display()))
        }
        _ => io_refusal("open the project", project, &e),
    })
}

fn place_of(path: &Path) -> io::Result<Place> {
    let identity = |path: &Path| {
        let found = path.symlink_metadata()?;
        io::Result::Ok((found.dev(), found.ino()))
    };
    let step = |folder: &Path| {
        let git = identity(&folder.join(".git")).ok();
        let folder = identity(folder)?;
        Ok(Step { folder, git })
    };
    let steps = path.ancestors().map(step).collect::<io::Result<_>>()?;
    let repository = match checkout(path) {
        Some(at) => Some([identity(&at.own)?, identity(&at.common)?]),
        None => None,
    };
    Ok(Place { steps, repository })
}

fn elsewhere(project: &Path) -> Refusal {
    Refusal::keyed(
        "projectPaths",
        format!(
            "project {} leads to another folder than when it was checked",
            project.display()
        ),
    )
}
