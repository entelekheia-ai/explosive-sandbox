// SPDX-License-Identifier: Apache-2.0
//! The data directory: where the policy, the signed launchers, the run directories, the queue and the
//! journal live.
//!
//! Layout under the directory, all created mode 0700: `policy.json`, `launchers/`, `work/native/` (the
//! launchers' read-write exception), `work/container/`, `queue/` and `journal/`; `work/trash/`, `usage/` and `certificates/` are made when there is
//! the first of what they hold. The queue, what the runs use, the journal and the certificates are never under `work/`, which a native workload can write.

use std::ffi::CString;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use crate::dirs::{own, rename, unlink};
use crate::policy::{Refusal, bad_policy};

/// The data directory of a user who chose none, in their home.
pub const USUAL_IN_HOME: &str = "Library/Application Support/explosive-sandbox";

/// Where the data directory is, from the two environment values.
///
/// `data` (`EXPLOSIVE_SANDBOX_DATA`) wins; else `<home>/Library/Application Support/explosive-sandbox`.
/// Refuses with key `setup` when a value that is set is empty or not absolute, or when neither is
/// set, so the path is never relative to the working directory, where an attacker-planted policy could
/// sit. The path is returned as given: see [`canonical`].
pub fn data_dir_from(data: Option<OsString>, home: Option<OsString>) -> Result<PathBuf, Refusal> {
    let absolute = |name: &str, v: &OsStr| -> Result<PathBuf, Refusal> {
        let p = PathBuf::from(v);
        if p.is_absolute() {
            Ok(p)
        } else {
            Err(Refusal::keyed(
                "setup",
                format!("{name} must be an absolute path; pass --policy or fix it"),
            ))
        }
    };
    if let Some(dir) = data {
        return absolute("EXPLOSIVE_SANDBOX_DATA", &dir);
    }
    match home {
        Some(h) => Ok(absolute("HOME", &h)?.join(USUAL_IN_HOME)),
        None => Err(Refusal::keyed(
            "setup",
            "neither EXPLOSIVE_SANDBOX_DATA nor HOME is set; pass --policy",
        )),
    }
}

/// [`data_dir_from`] over this process's environment.
pub fn data_dir() -> Result<PathBuf, Refusal> {
    data_dir_from(
        std::env::var_os("EXPLOSIVE_SANDBOX_DATA"),
        std::env::var_os("HOME"),
    )
}

/// The policy file of the data directory this process's environment names; see [`data_dir_from`] for
/// the refusals.
pub fn policy_path_from_env() -> Result<PathBuf, Refusal> {
    data_dir().map(|d| policy_path(&d))
}

/// `dir` with symlinks resolved when it exists, else as given. The native sandbox matches its
/// read-write exception against real paths (`/private/var`, not `/var`), so the launchers are signed
/// for, and the native backend is given, the canonical path.
pub fn canonical(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned())
}

/// The policy file under `data`.
pub fn policy_path(data: &Path) -> PathBuf {
    data.join("policy.json")
}

/// The queue directory under `data`.
pub fn queue_dir(data: &Path) -> PathBuf {
    data.join("queue")
}

/// The journal directory under `data`.
pub fn journal_dir(data: &Path) -> PathBuf {
    data.join("journal")
}

/// The directory of the full records of the certificates under `data`, one directory for each, by its digest. It is
/// made by who writes the first one.
pub fn certificates_dir(data: &Path) -> PathBuf {
    data.join("certificates")
}

/// The root container runs work under, `<data>/work/container/`.
pub fn container_root(data: &Path) -> PathBuf {
    data.join("work").join("container")
}

/// The root native runs work under, `<data_dir>/work/native/`: the launchers' only read-write
/// exception, and emptied before every native stage. `data_dir` must be canonical (`/private/var`, not
/// `/var`), because the sandbox matches the exception against real paths.
pub fn native_root(data_dir: &Path) -> PathBuf {
    data_dir.join("work").join("native")
}

/// Where the stages of ended runs wait to be deleted, `<data>/work/trash/`: on the volume of the stages, since they are renamed into it, and
/// outside what a native run may write. Nothing reads from it, and no path in it is ever given to a run.
pub fn trash_dir(data: &Path) -> PathBuf {
    data.join("work").join("trash")
}

/// Creates `data` and the directories of the layout, mode 0700 (an existing directory keeps its
/// mode), and returns the canonical path of `data`.
pub fn create_layout(data: &Path) -> std::io::Result<PathBuf> {
    let dir = |p: &Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(p)
    };
    dir(data)?;
    let data = canonical(data);
    for sub in [
        data.join("launchers"),
        native_root(&data),
        container_root(&data),
        queue_dir(&data),
        journal_dir(&data),
    ] {
        dir(&sub)?;
    }
    Ok(data)
}

/// What `fstat` says of the open descriptor `fd`: its owner and mode.
fn owner_and_mode(fd: &OwnedFd) -> std::io::Result<(u32, u32)> {
    // SAFETY: a valid descriptor; `st` is fully written when the call returns 0.
    let st = unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        if libc::fstat(fd.as_raw_fd(), &mut st) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        st
    };
    Ok((st.st_uid, u32::from(st.st_mode)))
}

/// Why a file or directory of this `owner` and `mode` is not the private property of the user `me`;
/// `None` when it is.
fn not_private(owner: u32, mode: u32, me: u32) -> Option<String> {
    if owner != me {
        Some(format!("belongs to uid {owner}, not to you (uid {me})"))
    } else if mode & 0o022 != 0 {
        Some(format!(
            "is writable by group or others (mode {:04o})",
            mode & 0o7777
        ))
    } else {
        None
    }
}

/// Opens `name` under `dir` (or `dir` itself when `name` is `None`) without following a symlink as its
/// last component, and without waiting for the other end of a FIFO; `None` when it does not exist.
fn open_nofollow(
    dir: Option<&OwnedFd>,
    path: &Path,
    name: Option<&str>,
    directory: bool,
) -> std::io::Result<Option<OwnedFd>> {
    let flags = libc::O_RDONLY
        | libc::O_NOFOLLOW
        | libc::O_NONBLOCK
        | libc::O_CLOEXEC
        | if directory { libc::O_DIRECTORY } else { 0 };
    // SAFETY: valid descriptor and C strings; a non-negative result is a fresh descriptor owned below.
    let fd = unsafe {
        match (dir, name) {
            (Some(d), Some(n)) => libc::openat(d.as_raw_fd(), CString::new(n)?.as_ptr(), flags),
            _ => libc::open(
                CString::new(path.as_os_str().as_encoded_bytes())?.as_ptr(),
                flags,
            ),
        }
    };
    if fd < 0 {
        let e = std::io::Error::last_os_error();
        return if e.kind() == std::io::ErrorKind::NotFound {
            Ok(None)
        } else {
            Err(e)
        };
    }
    // SAFETY: `fd` is a fresh descriptor and nothing else owns it.
    Ok(Some(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// Requires the data directory `data`, its `policy.json` and its `launchers/` to belong to the current
/// user and to be writable by no one else: what they hold decides what a run may do, and what the
/// native launchers execute, so anyone who can write them owns every run.
///
/// Each is opened without following a symlink and judged by `fstat` on the descriptor, not by its
/// path. A part that does not exist is not an error here (a missing policy is refused elsewhere, and
/// launchers are optional). Refuses with key `setup`, naming the path, the owner and the mode; a
/// symlink in place of a part is refused the same way.
pub fn check_private(data: &Path) -> Result<(), Refusal> {
    open_private(data).map(drop)
}

/// [`check_private`], and the descriptor of the directory it judged; `None` when it does not exist.
fn open_private(data: &Path) -> Result<Option<OwnedFd>, Refusal> {
    let refuse = |path: &Path, why: String| {
        Refusal::keyed(
            "setup",
            format!(
                "{} {why}; fix its owner and mode (chmod go-w), or run setup on a directory of your own",
                path.display()
            ),
        )
    };
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    let judge = |path: &Path, fd: &OwnedFd| -> Result<(), Refusal> {
        let (uid, mode) =
            owner_and_mode(fd).map_err(|e| refuse(path, format!("cannot be read: {e}")))?;
        match not_private(uid, mode, me) {
            Some(why) => Err(refuse(path, why)),
            None => Ok(()),
        }
    };
    let open = |dir: Option<&OwnedFd>, path: &Path, name: Option<&str>, directory: bool| {
        open_nofollow(dir, path, name, directory).map_err(|e| {
            refuse(
                path,
                format!("cannot be opened without following a link: {e}"),
            )
        })
    };
    let Some(root) = open(None, data, None, true)? else {
        return Ok(None);
    };
    judge(data, &root)?;
    for (name, directory) in [("policy.json", false), ("launchers", true)] {
        let path = data.join(name);
        if let Some(fd) = open(Some(&root), &path, Some(name), directory)? {
            judge(&path, &fd)?;
        }
    }
    Ok(Some(root))
}

/// Replaces the file at `path` with one of mode 0600 that holds `bytes`, or creates it.
///
/// The bytes go to a new file beside it, which is synced and renamed over `path`, so a reader sees the
/// old content or the new and never a part. The directory, with links on the way to it resolved, must
/// pass [`check_private`].
///
/// # Errors
///
/// Key `setup` when `path` is not an absolute path to a file, or its directory does not exist or does
/// not pass, which covers a `policy.json` that is a link or that others can write; key `policy` when a
/// file of another name is one, or a step of the write fails. The file at `path` is then as it was, and the
/// new file is gone.
pub(crate) fn replace_private(path: &Path, bytes: &[u8]) -> Result<(), Refusal> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    replace_through(
        path,
        &format!(".policy.json.{}.{nanos}", std::process::id()),
        bytes,
    )
}

/// [`replace_private`] with the new file named `temp` until it is renamed.
fn replace_through(path: &Path, temp: &str, bytes: &[u8]) -> Result<(), Refusal> {
    let setup = |why: &str| Refusal::keyed("setup", format!("{} {why}", path.display()));
    let policy = |why: String| bad_policy(format!("{} {why}", path.display()));
    let failed = |e: std::io::Error| policy(format!("cannot be written: {e}"));
    let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(OsStr::to_str))
    else {
        return Err(setup("does not name a file"));
    };
    if !path.is_absolute() {
        return Err(setup("must be an absolute path"));
    }
    let Some(dir) = open_private(&canonical(parent))? else {
        return Err(setup("is in a directory that does not exist"));
    };
    // `check_private` judges the policy file by its name; this one may have another.
    if let Some(old) = open_nofollow(Some(&dir), path, Some(name), false)
        .map_err(|e| policy(format!("cannot be opened without following a link: {e}")))?
    {
        let (owner, mode) = owner_and_mode(&old).map_err(failed)?;
        // SAFETY: geteuid has no preconditions.
        if let Some(why) = not_private(owner, mode, unsafe { libc::geteuid() }) {
            return Err(policy(why));
        }
    }
    let created = CString::new(temp).expect("the name has no NUL");
    // `O_EXCL` refuses whatever is at that name, a link included. It is not ours, so it stays.
    // SAFETY: a valid descriptor and C string; the returned fd is owned by `own`.
    let file = own(unsafe {
        libc::openat(
            dir.as_raw_fd(),
            created.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_uint,
        )
    })
    .map_err(failed)?;
    let mut file = std::fs::File::from(file);
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| rename(&dir, temp, name))
        .map_err(|e| {
            unlink(&dir, temp);
            failed(e)
        })
}

/// The bytes of the file at `path`, a file from outside the data directory that is trusted only as
/// far as the checks on it go; `None` when it, or a directory on the way to it, does not exist.
///
/// The file is opened once, without following a symlink as the last component (links before it are
/// followed), and judged and read through that descriptor.
///
/// # Errors
///
/// Why the file is refused: it cannot be opened or read, is not a regular file, belongs to a user
/// other than `uid`, is writable by group or others, or holds more than `max` bytes.
pub fn read_private(path: &Path, uid: u32, max: u64) -> Result<Option<Vec<u8>>, String> {
    let fd = match open_nofollow(None, path, None, false) {
        Ok(Some(fd)) => fd,
        Ok(None) => return Ok(None),
        Err(e) => return Err(format!("cannot be opened without following a link: {e}")),
    };
    let cannot = |e: std::io::Error| format!("cannot be read: {e}");
    let (owner, mode) = owner_and_mode(&fd).map_err(cannot)?;
    if mode & u32::from(libc::S_IFMT) != u32::from(libc::S_IFREG) {
        return Err("is not a regular file".to_owned());
    }
    if let Some(why) = not_private(owner, mode, uid) {
        return Err(why);
    }
    let mut bytes = Vec::new();
    std::fs::File::from(fd)
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(cannot)?;
    if bytes.len() as u64 > max {
        return Err(format!("is larger than {max} bytes"));
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_wins_and_the_default_sits_under_home() {
        assert_eq!(
            data_dir_from(Some("/d".into()), Some("/h".into())).unwrap(),
            PathBuf::from("/d")
        );
        assert_eq!(
            data_dir_from(None, Some("/h".into())).unwrap(),
            PathBuf::from("/h/Library/Application Support/explosive-sandbox")
        );
    }

    #[test]
    fn a_relative_or_missing_environment_refuses_naming_setup() {
        for (d, h) in [
            (Some(""), Some("/h")),
            (Some("rel"), Some("/h")),
            (None, Some("")),
            (None, None),
        ] {
            let e = data_dir_from(d.map(Into::into), h.map(Into::into)).unwrap_err();
            assert_eq!(e.key.as_deref(), Some("setup"), "{d:?} {h:?}");
        }
    }

    #[test]
    fn the_layout_is_private_and_returned_canonical() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let data = create_layout(&t.path().join("d")).unwrap();
        assert_eq!(data, std::fs::canonicalize(t.path()).unwrap().join("d"));
        for sub in [
            "",
            "launchers",
            "work/native",
            "work/container",
            "queue",
            "journal",
        ] {
            let mode = std::fs::metadata(data.join(sub))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700, "{sub}");
        }
    }

    fn chmod(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_private_layout_passes_and_a_missing_one_is_left_to_others() {
        let t = tempfile::tempdir().unwrap();
        check_private(&t.path().join("absent")).unwrap();
        let data = create_layout(&t.path().join("d")).unwrap();
        std::fs::write(policy_path(&data), "{}").unwrap();
        check_private(&data).unwrap();
    }

    #[test]
    fn a_part_open_to_group_or_others_is_refused_naming_its_path() {
        let t = tempfile::tempdir().unwrap();
        let data = create_layout(&t.path().join("d")).unwrap();
        std::fs::write(policy_path(&data), "{}").unwrap();
        for (part, mode, bad) in [
            ("", 0o770, 0o700),
            ("", 0o707, 0o700),
            ("policy.json", 0o664, 0o600),
            ("policy.json", 0o602, 0o600),
            ("launchers", 0o720, 0o700),
        ] {
            let path = if part.is_empty() {
                data.clone()
            } else {
                data.join(part)
            };
            chmod(&path, mode);
            let e = check_private(&data).unwrap_err();
            assert_eq!(e.key.as_deref(), Some("setup"), "{part} {mode:o}");
            assert!(
                e.reason.contains(&path.display().to_string()),
                "{part} {mode:o}: {}",
                e.reason
            );
            chmod(&path, bad);
        }
        check_private(&data).unwrap();
    }

    #[test]
    fn a_link_in_place_of_the_policy_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let data = create_layout(&t.path().join("d")).unwrap();
        std::fs::write(t.path().join("elsewhere.json"), "{}").unwrap();
        std::os::unix::fs::symlink(t.path().join("elsewhere.json"), policy_path(&data)).unwrap();
        let e = check_private(&data).unwrap_err();
        assert!(e.reason.contains("policy.json"), "{}", e.reason);
    }

    #[test]
    fn a_file_of_another_user_is_not_read() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("f");
        std::fs::write(&path, "text").unwrap();
        chmod(&path, 0o600);
        // SAFETY: geteuid has no preconditions.
        let me = unsafe { libc::geteuid() };
        assert_eq!(read_private(&path, me, 4), Ok(Some(b"text".to_vec())));
        let why = read_private(&path, me + 1, 4).unwrap_err();
        assert!(why.contains(&format!("belongs to uid {me}")), "{why}");
        let why = read_private(&path, me, 3).unwrap_err();
        assert!(why.contains("larger than"), "{why}");
        assert_eq!(read_private(&t.path().join("absent"), me, 4), Ok(None));
    }

    #[test]
    fn a_link_planted_at_the_temporary_name_is_neither_followed_nor_removed() {
        let t = tempfile::tempdir().unwrap();
        let data = create_layout(&t.path().join("d")).unwrap();
        let path = policy_path(&data);
        std::fs::write(&path, "old").unwrap();
        let victim = t.path().join("victim");
        std::fs::write(&victim, "victim").unwrap();
        std::os::unix::fs::symlink(&victim, data.join(".temp")).unwrap();
        let e = replace_through(&path, ".temp", b"new").unwrap_err();
        assert_eq!(e.key.as_deref(), Some("policy"), "{}", e.reason);
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(std::fs::read(&victim).unwrap(), b"victim");
        assert_eq!(std::fs::read_link(data.join(".temp")).unwrap(), victim);
        replace_through(&path, ".other", b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn a_write_that_fails_after_the_new_file_exists_removes_it() {
        let t = tempfile::tempdir().unwrap();
        let data = create_layout(&t.path().join("d")).unwrap();
        // A directory passes the check of its owner and mode; only the rename refuses it.
        let path = policy_path(&data);
        std::fs::create_dir(&path).unwrap();
        let e = replace_through(&path, ".temp", b"new").unwrap_err();
        assert!(e.reason.contains("cannot be written"), "{}", e.reason);
        assert!(path.is_dir());
        assert!(!data.join(".temp").exists());
    }
}
