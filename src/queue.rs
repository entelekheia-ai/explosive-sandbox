// SPDX-License-Identifier: Apache-2.0
//! The on-disk run queue.
//!
//! CLI invocations and the MCP server are separate processes, so the cap on concurrent runs and the
//! global memory budget live on disk: one lock file per slot under a queue directory. There is no
//! daemon, and a slot held by a process that died is released by the kernel with its descriptor.

use std::ffi::CString;
use std::fs::{File, TryLockError};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::state::QueueEntry;

const FIRST_SLEEP: Duration = Duration::from_millis(20);
const MAX_SLEEP: Duration = Duration::from_millis(250);

/// The queue: a directory of lock files shared by every process of this user.
pub struct Queue {
    dir: PathBuf,
    budget_mib: u64,
    max_concurrent: u32,
}

/// A held slot; its lock file records the ceiling it reserved. Dropping it releases the lock.
pub struct Slot {
    _file: File,
}

/// Why `Queue::acquire` failed.
#[derive(Debug)]
pub enum QueueError {
    /// The queue directory or one of its files could not be used.
    Io(std::io::Error),
    /// The ceiling alone exceeds the whole budget, so waiting could never succeed.
    NeverFits { ceiling_mib: u64, budget_mib: u64 },
    /// The caller's deadline passed before a slot and budget were available.
    TimedOut,
    /// The caller's `cancelled` check returned true while it waited.
    Cancelled,
}

impl From<std::io::Error> for QueueError {
    fn from(e: std::io::Error) -> Self {
        QueueError::Io(e)
    }
}

impl std::fmt::Display for QueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            QueueError::Io(e) => write!(f, "queue I/O error: {e}"),
            QueueError::NeverFits {
                ceiling_mib,
                budget_mib,
            } => write!(
                f,
                "a ceiling of {ceiling_mib} MiB can never fit the {budget_mib} MiB queue budget"
            ),
            QueueError::TimedOut => write!(f, "timed out waiting for a queue slot"),
            QueueError::Cancelled => write!(f, "cancelled while waiting for a queue slot"),
        }
    }
}

impl std::error::Error for QueueError {}

/// Opens the queue directory without following a symlink and requires it to belong to this user
/// with no group or other access: a directory anyone else can write to would let them swap a slot
/// file for a link, and one they can read would let them watch the reservations.
pub(crate) fn open_queue_dir(dir: &std::path::Path) -> Result<OwnedFd, QueueError> {
    let fd = crate::stage::open_dir(dir)?;
    // SAFETY: a valid descriptor; `st` is fully written when the call returns 0.
    let st = unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        if libc::fstat(fd.as_raw_fd(), &mut st) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        st
    };
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    if st.st_uid != me || st.st_mode & 0o077 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "queue directory {} must be owned by the current user with mode 0700 (it is uid {}, mode {:04o})",
                dir.display(),
                st.st_uid,
                st.st_mode & 0o7777
            ),
        )
        .into());
    }
    Ok(fd)
}

/// Opens one file of the queue through its directory descriptor, following no symlink; with
/// `create` it is created mode 0600 and not truncated.
pub(crate) fn open(dir: &OwnedFd, name: &str, create: bool) -> std::io::Result<File> {
    let c = CString::new(name)?;
    let flags = if create {
        libc::O_RDWR | libc::O_CREAT
    } else {
        libc::O_RDONLY
    };
    // SAFETY: valid descriptor and C string; the new descriptor is owned by the File below.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            c.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fd is a fresh descriptor; File takes ownership.
    Ok(unsafe { File::from_raw_fd(fd) })
}

impl Queue {
    /// A queue over `dir` (created, mode 0700, on first acquire) with a memory budget in MiB and a
    /// cap on concurrent slots. Takes the values of `QueuePolicy`.
    pub fn new(dir: PathBuf, budget_mib: u64, max_concurrent: u32) -> Queue {
        Queue {
            dir,
            budget_mib,
            max_concurrent,
        }
    }

    /// Blocks until a slot is free and the ceilings of all held slots plus that of `entry` fit the
    /// budget, then returns the slot and the milliseconds spent waiting.
    ///
    /// A ceiling above the whole budget returns `NeverFits` at once; a passed `deadline` returns
    /// `TimedOut`. A held slot whose content does not parse counts as the whole budget. A slot held
    /// by a process that died is free: the kernel dropped its lock. A queue directory that is a
    /// symlink, is not owned by the user, or is open to group or others, and a slot file that is a
    /// symlink, return `Io`.
    pub fn acquire(
        &self,
        entry: &QueueEntry,
        deadline: Option<Instant>,
    ) -> Result<(Slot, u64), QueueError> {
        self.acquire_unless(entry, deadline, &|| false)
    }

    /// [`Queue::acquire`] that also gives up with `Cancelled` when `cancelled()` is true, checked
    /// before every attempt, so a caller that no longer wants the slot never takes it.
    pub fn acquire_unless(
        &self,
        entry: &QueueEntry,
        deadline: Option<Instant>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Slot, u64), QueueError> {
        let ceiling_mib = entry.data.ceiling_mib;
        if ceiling_mib > self.budget_mib {
            return Err(QueueError::NeverFits {
                ceiling_mib,
                budget_mib: self.budget_mib,
            });
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let dir = open_queue_dir(&self.dir)?;
        let start = Instant::now();
        let mut pause = FIRST_SLEEP;
        loop {
            if cancelled() {
                return Err(QueueError::Cancelled);
            }
            if let Some(slot) = self.attempt(&dir, ceiling_mib)? {
                let waited = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                return Ok((slot, waited));
            }
            let mut nap = pause;
            if let Some(d) = deadline {
                let left = d.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(QueueError::TimedOut);
                }
                nap = nap.min(left);
            }
            sleep(nap);
            pause = (pause * 2).min(MAX_SLEEP);
        }
    }

    /// One attempt under the selection mutex; `None` when no slot is free or the budget does not fit.
    fn attempt(&self, dir: &OwnedFd, ceiling_mib: u64) -> Result<Option<Slot>, QueueError> {
        let mutex = open(dir, "queue.lock", true)?;
        mutex.lock()?;
        let mut chosen: Option<File> = None;
        let mut held_mib: u64 = 0;
        for i in 0..self.max_concurrent {
            let name = format!("slot-{i}");
            let file = open(dir, &name, true)?;
            match file.try_lock() {
                Ok(()) if chosen.is_none() => chosen = Some(file),
                Ok(()) => drop(file),
                Err(TryLockError::WouldBlock) => {
                    held_mib = held_mib.saturating_add(self.held_ceiling(dir, &name));
                }
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        let Some(mut file) = chosen else {
            return Ok(None);
        };
        if held_mib.saturating_add(ceiling_mib) > self.budget_mib {
            return Ok(None);
        }
        file.set_len(0)?;
        file.write_all(ceiling_mib.to_string().as_bytes())?;
        file.flush()?;
        // `mutex` is released on drop, after the ceiling is on disk, so a peer never reads it stale.
        Ok(Some(Slot { _file: file }))
    }

    /// The ceiling recorded in a held slot; the whole budget when it does not parse, which blocks
    /// the budget instead of overcommitting it.
    fn held_ceiling(&self, dir: &OwnedFd, name: &str) -> u64 {
        let mut text = String::new();
        open(dir, name, false)
            .and_then(|mut f| f.read_to_string(&mut text))
            .ok()
            .and_then(|_| text.trim().parse().ok())
            .unwrap_or(self.budget_mib)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::RunContext;
    use crate::spec::BackendId;
    use crate::state::Entry;
    use std::time::Duration;

    fn entry(ceiling_mib: u64) -> QueueEntry {
        let run = RunContext::mint(Entry::Cli, None);
        QueueEntry::waiting(&run, BackendId::AppleContainer, ceiling_mib)
    }

    #[test]
    fn never_fits_returns_at_once() {
        let d = tempfile::tempdir().unwrap();
        let q = Queue::new(d.path().join("q"), 100, 1);
        match q.acquire(&entry(101), None) {
            Err(QueueError::NeverFits {
                ceiling_mib: 101,
                budget_mib: 100,
            }) => {}
            other => panic!("got {:?}", other.map(|_| ())),
        }
    }

    #[test]
    fn times_out_at_the_deadline_while_a_slot_is_held() {
        let d = tempfile::tempdir().unwrap();
        let q = Queue::new(d.path().join("q"), 100, 1);
        let (_held, _) = q.acquire(&entry(10), None).unwrap();
        let start = Instant::now();
        let r = q.acquire(
            &entry(10),
            Some(Instant::now() + Duration::from_millis(150)),
        );
        assert!(matches!(r, Err(QueueError::TimedOut)));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_unparsable_held_slot_counts_as_the_whole_budget() {
        let d = tempfile::tempdir().unwrap();
        let q = Queue::new(d.path().join("q"), 100, 2);
        let (held, _) = q.acquire(&entry(10), None).unwrap();
        // Corrupt the held slot's content: the other slot must now be blocked by the budget.
        std::fs::write(d.path().join("q/slot-0"), "garbage").unwrap();
        let r = q.acquire(&entry(1), Some(Instant::now() + Duration::from_millis(150)));
        assert!(matches!(r, Err(QueueError::TimedOut)));
        drop(held);
    }

    #[test]
    fn a_free_queue_acquires_without_waiting() {
        let d = tempfile::tempdir().unwrap();
        let q = Queue::new(d.path().join("q"), 100, 2);
        let (_a, queued) = q.acquire(&entry(60), None).unwrap();
        assert!(queued < 100);
        let (_b, _) = q.acquire(&entry(40), None).unwrap();
    }

    /// Class: the host follows a path the workload controls. A slot file swapped for a link, a queue
    /// directory others can read, and a queue directory that is a link all fail instead of working.
    #[test]
    fn a_path_someone_else_controls_is_refused() {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let d = tempfile::tempdir().unwrap();
        let victim = d.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();

        let q = Queue::new(d.path().join("q"), 100, 1);
        drop(q.acquire(&entry(10), None).unwrap());
        std::fs::remove_file(d.path().join("q/slot-0")).unwrap();
        std::os::unix::fs::symlink(&victim, d.path().join("q/slot-0")).unwrap();
        assert!(matches!(
            q.acquire(&entry(10), None),
            Err(QueueError::Io(_))
        ));
        assert_eq!(
            std::fs::read_to_string(&victim).unwrap(),
            "keep",
            "wrote through the link"
        );

        std::fs::remove_file(d.path().join("q/slot-0")).unwrap();
        std::fs::set_permissions(d.path().join("q"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        assert!(matches!(
            q.acquire(&entry(10), None),
            Err(QueueError::Io(_))
        ));

        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(d.path().join("real"))
            .unwrap();
        std::os::unix::fs::symlink(d.path().join("real"), d.path().join("link")).unwrap();
        let q = Queue::new(d.path().join("link"), 100, 1);
        assert!(matches!(
            q.acquire(&entry(10), None),
            Err(QueueError::Io(_))
        ));
    }
}
