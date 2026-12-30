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

/// A file or folder, by its volume and its number there.
type Identity = (u64, u64);

/// The folder of a project, open.
#[derive(Debug)]
pub(super) struct Source {
    path: PathBuf,
    fd: OwnedFd,
    place: Vec<Step>,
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
        if place.first().map(|step| step.folder) != Some(own) {
            return Err(elsewhere(path));
        }
        Ok(Source {
            path: path.to_owned(),
            fd,
            place,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn fd(&self) -> &OwnedFd {
        &self.fd
    }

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

fn place_of(path: &Path) -> io::Result<Vec<Step>> {
    let identity = |path: &Path| {
        let found = path.symlink_metadata()?;
        io::Result::Ok((found.dev(), found.ino()))
    };
    let step = |folder: &Path| {
        let git = identity(&folder.join(".git")).ok();
        let folder = identity(folder)?;
        Ok(Step { folder, git })
    };
    path.ancestors().map(step).collect()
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
