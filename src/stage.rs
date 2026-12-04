// SPDX-License-Identifier: Apache-2.0
//! The run directory: an APFS clone of the project plus the inline files, a snapshot taken before the
//! run, the changed files read after it, and removal when the stage is dropped.
//!
//! Every path inside the run directory is opened component by component with `O_NOFOLLOW`, both when
//! writing the inline files and when reading the changed files back. The workload controls the
//! directory's contents, so a symlink it planted must never make this process — which runs outside
//! the sandbox — write or read a host file.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::policy::Refusal;
use crate::verdict::ChangedFile;

/// One run's directory.
#[derive(Debug)]
pub struct Stage {
    dir: PathBuf,
    before: BTreeMap<String, Entry>,
}

/// What a snapshot records about one path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    File([u8; 32]),
    Link,
}

impl Stage {
    /// Creates `<work_root>/<run_id>/`, clones `project` into it, writes `files`, and makes sure
    /// `cwd` exists as a real directory inside it.
    pub fn create(
        work_root: &Path,
        run_id: &str,
        project: Option<&Path>,
        files: &BTreeMap<String, String>,
        cwd: Option<&str>,
    ) -> Result<Stage, Refusal> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(work_root)
            .map_err(|e| io_refusal("create the work root", work_root, &e))?;
        let dir = work_root.join(run_id);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| io_refusal("create the run directory", &dir, &e))?;
        // From here on the directory exists; dropping the half-built stage removes it.
        let mut stage = Stage {
            dir,
            before: BTreeMap::new(),
        };
        if let Some(project) = project {
            stage.clone_project(project)?;
        }
        for (rel, content) in files {
            write_nofollow(&stage.dir, rel, content.as_bytes())?;
        }
        if let Some(cwd) = cwd {
            make_dirs_nofollow(&stage.dir, cwd)?;
        }
        stage.before = snapshot(&stage.dir);
        Ok(stage)
    }

    /// The run directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The working directory for the command: the run directory joined with `cwd`.
    pub fn cwd(&self, cwd: Option<&str>) -> PathBuf {
        match cwd {
            Some(c) => self.dir.join(c),
            None => self.dir.clone(),
        }
    }

    /// The files created or modified since the snapshot, their content capped at `cap` bytes in
    /// total. Returns the list and whether the cap cut anything.
    pub fn changed_files(&self, cap: u64) -> (Vec<ChangedFile>, bool) {
        let after = snapshot(&self.dir);
        let mut out = Vec::new();
        let mut left = cap;
        let mut any_truncated = false;
        for (path, entry) in &after {
            if self.before.get(path) == Some(entry) {
                continue;
            }
            let (content, truncated) = match entry {
                Entry::Link => (None, false),
                Entry::File(_) => match read_nofollow(&self.dir, path, left) {
                    Some((bytes, cut)) => {
                        left = left.saturating_sub(bytes.len() as u64);
                        (String::from_utf8(bytes).ok(), cut)
                    }
                    None => (None, false),
                },
            };
            any_truncated |= truncated;
            out.push(ChangedFile {
                path: path.clone(),
                content,
                truncated,
            });
        }
        (out, any_truncated)
    }

    fn clone_project(&self, project: &Path) -> Result<(), Refusal> {
        // `cp -c` asks for clonefile(2): on APFS the copy is instant and shares blocks; the original
        // is only read. The trailing `/.` copies the contents, not the folder itself.
        let mut src = project.as_os_str().to_owned();
        src.push("/.");
        let out = Command::new("/bin/cp")
            .arg("-c")
            .arg("-R")
            .arg(&src)
            .arg(&self.dir)
            .output()
            .map_err(|e| io_refusal("run cp", project, &e))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(Refusal::unkeyed(format!(
                "cloning {} failed: {}",
                project.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            )))
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // remove_dir_all does not follow symlinks (it unlinks them), so a planted link cannot point
        // the removal at a host directory.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn io_refusal(what: &str, path: &Path, e: &std::io::Error) -> Refusal {
    Refusal::unkeyed(format!("could not {what} at {}: {e}", path.display()))
}

/// The normal components of a relative path. `RunSpec::check()` already refused absolute paths and
/// `..`; anything else here is a bug, refused rather than trusted.
fn components(rel: &str) -> Result<Vec<CString>, Refusal> {
    let mut out = Vec::new();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(s) => out.push(
                CString::new(s.as_encoded_bytes())
                    .map_err(|_| Refusal::unkeyed(format!("path {rel:?} contains a NUL")))?,
            ),
            Component::CurDir => {}
            _ => return Err(Refusal::unkeyed(format!("path {rel:?} is not relative"))),
        }
    }
    if out.is_empty() {
        return Err(Refusal::unkeyed(format!("path {rel:?} is empty")));
    }
    Ok(out)
}

fn open_dir(path: &Path) -> std::io::Result<OwnedFd> {
    let c = CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: a valid C string and flags; the returned fd is owned below.
    let fd = unsafe {
        libc::open(
            c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fd is a fresh descriptor this function owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Opens (creating when `create` is set) the directory `name` under `parent`, refusing a symlink.
fn step_dir(parent: &OwnedFd, name: &CString, create: bool) -> std::io::Result<OwnedFd> {
    if create {
        // SAFETY: valid fd and C string.
        let r = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o755) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::EEXIST) {
                return Err(e);
            }
        }
    }
    // SAFETY: valid fd and C string.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fd is a fresh descriptor this function owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn symlink_refusal(rel: &str, e: &std::io::Error) -> Refusal {
    Refusal::unkeyed(format!(
        "path {rel:?} inside the run directory cannot be used ({e}); a symlink on the path is refused"
    ))
}

/// Writes `content` at `rel` under `root`, creating directories, following no symlink.
fn write_nofollow(root: &Path, rel: &str, content: &[u8]) -> Result<(), Refusal> {
    let parts = components(rel)?;
    let (last, dirs) = parts.split_last().expect("components() is never empty");
    let mut fd = open_dir(root).map_err(|e| symlink_refusal(rel, &e))?;
    for d in dirs {
        fd = step_dir(&fd, d, true).map_err(|e| symlink_refusal(rel, &e))?;
    }
    // SAFETY: valid fd and C string.
    let file_fd = unsafe {
        libc::openat(
            fd.as_raw_fd(),
            last.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o644 as libc::c_uint,
        )
    };
    if file_fd < 0 {
        return Err(symlink_refusal(rel, &std::io::Error::last_os_error()));
    }
    // SAFETY: file_fd is a fresh descriptor; File takes ownership.
    let mut f = unsafe { File::from_raw_fd(file_fd) };
    f.write_all(content)
        .map_err(|e| Refusal::unkeyed(format!("writing {rel:?} failed: {e}")))
}

/// Makes every directory of `rel` under `root`, following no symlink.
fn make_dirs_nofollow(root: &Path, rel: &str) -> Result<(), Refusal> {
    let mut fd = open_dir(root).map_err(|e| symlink_refusal(rel, &e))?;
    for d in components(rel)? {
        fd = step_dir(&fd, &d, true).map_err(|e| symlink_refusal(rel, &e))?;
    }
    Ok(())
}

/// Reads at most `cap` bytes of the regular file at `rel`, following no symlink. `None` when the
/// path is not a regular file any more. The flag says the cap cut the content.
fn read_nofollow(root: &Path, rel: &str, cap: u64) -> Option<(Vec<u8>, bool)> {
    let parts = components(rel).ok()?;
    let (last, dirs) = parts.split_last()?;
    let mut fd = open_dir(root).ok()?;
    for d in dirs {
        fd = step_dir(&fd, d, false).ok()?;
    }
    // O_NONBLOCK keeps a FIFO the workload left behind from blocking this read.
    // SAFETY: valid fd and C string.
    let file_fd = unsafe {
        libc::openat(
            fd.as_raw_fd(),
            last.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if file_fd < 0 {
        return None;
    }
    // SAFETY: file_fd is a fresh descriptor; File takes ownership.
    let f = unsafe { File::from_raw_fd(file_fd) };
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    f.take(cap.saturating_add(1)).read_to_end(&mut buf).ok()?;
    let cut = buf.len() as u64 > cap;
    buf.truncate(cap as usize);
    Some((buf, cut))
}

/// Every regular file and symlink under `root`, keyed by relative path. Directories are walked
/// without following links; anything unreadable is skipped.
fn snapshot(root: &Path) -> BTreeMap<String, Entry> {
    let mut out = BTreeMap::new();
    let root_dev = std::fs::symlink_metadata(root).map(|m| m.dev()).ok();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(root.join(&rel)) else {
            continue;
        };
        for entry in rd.flatten() {
            let rel_child = rel.join(entry.file_name());
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            let Some(key) = rel_child.to_str().map(str::to_owned) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                out.insert(key, Entry::Link);
            } else if meta.is_dir() {
                if root_dev == Some(meta.dev()) {
                    stack.push(rel_child);
                }
            } else if meta.is_file()
                && let Some(hash) = hash_nofollow(root, &key)
            {
                out.insert(key, Entry::File(hash));
            }
        }
    }
    out
}

fn hash_nofollow(root: &Path, rel: &str) -> Option<[u8; 32]> {
    let (bytes, _) = read_nofollow(root, rel, u64::MAX - 1)?;
    Some(Sha256::digest(&bytes).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn tree_digest(dir: &Path) -> BTreeMap<String, Entry> {
        snapshot(dir)
    }

    #[test]
    fn clone_leaves_the_original_unchanged_and_writes_inline_files() {
        let t = tempfile::tempdir().unwrap();
        let project = t.path().join("project");
        std::fs::create_dir_all(project.join("sub")).unwrap();
        std::fs::write(project.join("a.txt"), "original").unwrap();
        std::fs::write(project.join("sub/b.txt"), "b").unwrap();
        let before = tree_digest(&project);

        let work = t.path().join("work");
        let stage = Stage::create(
            &work,
            "run1",
            Some(&project),
            &files(&[("new/c.txt", "c")]),
            Some("sub"),
        )
        .unwrap();
        std::fs::write(stage.dir().join("a.txt"), "changed in the clone").unwrap();
        assert_eq!(
            std::fs::read_to_string(stage.dir().join("new/c.txt")).unwrap(),
            "c"
        );
        assert_eq!(tree_digest(&project), before, "the original changed");
        let dir = stage.dir().to_path_buf();
        drop(stage);
        assert!(!dir.exists(), "the run directory outlived the stage");
    }

    #[test]
    fn changed_files_lists_created_and_modified_only() {
        let t = tempfile::tempdir().unwrap();
        let project = t.path().join("p");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("same.txt"), "same").unwrap();
        std::fs::write(project.join("edit.txt"), "old").unwrap();
        let stage =
            Stage::create(&t.path().join("w"), "r", Some(&project), &files(&[]), None).unwrap();
        std::fs::write(stage.dir().join("edit.txt"), "new").unwrap();
        std::fs::write(stage.dir().join("made.txt"), "made").unwrap();
        let (changed, truncated) = stage.changed_files(1024);
        let paths: Vec<_> = changed.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["edit.txt", "made.txt"]);
        assert_eq!(changed[0].content.as_deref(), Some("new"));
        assert!(!truncated);
    }

    #[test]
    fn changed_file_content_respects_the_cap() {
        let t = tempfile::tempdir().unwrap();
        let stage =
            Stage::create(&t.path().join("w"), "r", None, &files(&[("x", "")]), None).unwrap();
        std::fs::write(stage.dir().join("big.txt"), "0123456789").unwrap();
        let (changed, truncated) = stage.changed_files(4);
        assert_eq!(changed[0].content.as_deref(), Some("0123"));
        assert!(changed[0].truncated && truncated);
    }

    #[test]
    fn a_symlink_planted_in_the_run_dir_is_not_followed_when_reading_back() {
        let t = tempfile::tempdir().unwrap();
        let secret = t.path().join("secret.txt");
        std::fs::write(&secret, "host secret").unwrap();
        let stage =
            Stage::create(&t.path().join("w"), "r", None, &files(&[("x", "")]), None).unwrap();
        std::os::unix::fs::symlink(&secret, stage.dir().join("leak")).unwrap();
        std::fs::create_dir(stage.dir().join("d")).unwrap();
        std::os::unix::fs::symlink(t.path(), stage.dir().join("d/up")).unwrap();
        let (changed, _) = stage.changed_files(1024);
        for c in &changed {
            assert_ne!(c.content.as_deref(), Some("host secret"), "{}", c.path);
        }
        assert!(
            changed
                .iter()
                .any(|c| c.path == "leak" && c.content.is_none())
        );
    }

    #[test]
    fn an_inline_file_through_a_project_symlink_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let outside = t.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let project = t.path().join("p");
        std::fs::create_dir_all(&project).unwrap();
        std::os::unix::fs::symlink(&outside, project.join("out")).unwrap();
        let err = Stage::create(
            &t.path().join("w"),
            "r",
            Some(&project),
            &files(&[("out/escaped.txt", "x")]),
            None,
        )
        .unwrap_err();
        assert!(err.reason.contains("symlink"), "{}", err.reason);
        assert!(
            !outside.join("escaped.txt").exists(),
            "wrote through the link"
        );
        assert!(
            !t.path().join("w/r").exists(),
            "a refused stage left its directory"
        );
    }

    #[test]
    fn a_cwd_through_a_project_symlink_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let project = t.path().join("p");
        std::fs::create_dir_all(&project).unwrap();
        std::os::unix::fs::symlink(t.path(), project.join("up")).unwrap();
        let err = Stage::create(
            &t.path().join("w"),
            "r",
            Some(&project),
            &files(&[]),
            Some("up/x"),
        )
        .unwrap_err();
        assert!(err.reason.contains("symlink"), "{}", err.reason);
        assert!(!t.path().join("x").exists());
    }
}
