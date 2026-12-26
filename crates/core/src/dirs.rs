// SPDX-License-Identifier: Apache-2.0
//! Directories read, and their entries renamed and removed, through descriptors, following no symlink at the
//! last component.

use std::ffi::{CStr, CString};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

/// Takes ownership of the descriptor a call just returned, or gives that call's error.
pub fn own(fd: libc::c_int) -> std::io::Result<OwnedFd> {
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fd is a fresh descriptor the caller just got from open(2) or openat(2).
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Opens the directory at `path`, refusing a symlink as its last component.
pub fn open_dir(path: &Path) -> std::io::Result<OwnedFd> {
    let c = CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: a valid C string and flags; the returned fd is owned by `own`.
    own(unsafe {
        libc::open(
            c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    })
}

/// Renames `from` to `to`, both in `dir`, replacing a file or a link at `to`.
pub(crate) fn rename(dir: &OwnedFd, from: &str, to: &str) -> std::io::Result<()> {
    let (from, to) = (CString::new(from)?, CString::new(to)?);
    // SAFETY: a valid descriptor and two C strings that outlive the call.
    let done =
        unsafe { libc::renameat(dir.as_raw_fd(), from.as_ptr(), dir.as_raw_fd(), to.as_ptr()) };
    if done != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Removes `name` from `dir`, best effort: a file that is already gone, or cannot be removed, is left.
pub(crate) fn unlink(dir: &OwnedFd, name: &str) {
    if let Ok(c) = CString::new(name) {
        // SAFETY: valid descriptor and C string.
        unsafe { libc::unlinkat(dir.as_raw_fd(), c.as_ptr(), 0) };
    }
}

/// This thread's errno.
fn errno() -> *mut libc::c_int {
    // SAFETY: both give the calling thread's own errno, valid while it lives.
    #[cfg(target_vendor = "apple")]
    unsafe {
        libc::__error()
    }
    #[cfg(not(target_vendor = "apple"))]
    unsafe {
        libc::__errno_location()
    }
}

/// The names in the directory `dir`, without `.` and `..`; an error when they cannot all be read.
pub fn list_names(dir: &OwnedFd) -> std::io::Result<Vec<CString>> {
    // fdopendir takes ownership of the descriptor it is given, so it gets a duplicate.
    let dup = dir.try_clone()?;
    // SAFETY: the duplicate is valid; on success the DIR owns it and closedir releases it.
    let d = unsafe { libc::fdopendir(std::os::fd::IntoRawFd::into_raw_fd(dup)) };
    if d.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let mut names = Vec::new();
    // SAFETY: `d` is a live DIR; each entry's name is a NUL-terminated array valid until the next
    // readdir, and is copied out at once.
    unsafe {
        libc::rewinddir(d);
        loop {
            // The end and an error both give null; only an error sets errno.
            *errno() = 0;
            let e = libc::readdir(d);
            if e.is_null() {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(0) {
                    libc::closedir(d);
                    return Err(error);
                }
                break;
            }
            let n = CStr::from_ptr((*e).d_name.as_ptr());
            if n != c"." && n != c".." {
                names.push(n.to_owned());
            }
        }
        libc::closedir(d);
    }
    Ok(names)
}

/// The names in the directory `dir` (no `.`, no `..`), as strings; a name that is not UTF-8 is lossy.
pub fn names_in(dir: &Path) -> std::io::Result<Vec<String>> {
    Ok(list_names(&open_dir(dir)?)?
        .iter()
        .map(|n| n.to_string_lossy().into_owned())
        .collect())
}
