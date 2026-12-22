// SPDX-License-Identifier: Apache-2.0
//! The on-disk run queue.
//!
//! CLI invocations and the MCP server are separate processes, so the cap on concurrent runs and the
//! global memory budget live on disk: one lock file per slot under a queue directory. There is no
//! daemon, and a slot held by a process that died is released by the kernel with its descriptor.
//!
//! A held slot's file holds its run's [`QueueEntry`]; a run that waits has the same entry in
//! `waiting/<localName>.json`. Both describe a run; only a slot's lock says it is held.

use std::ffi::CString;
use std::fs::{File, TryLockError};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::context::Timestamp;
use crate::run::owner_alive;
use crate::state::{QueueEntry, StoredEntry};

const FIRST_SLEEP: Duration = Duration::from_millis(20);
const MAX_SLEEP: Duration = Duration::from_millis(250);
/// The most read of a slot or a waiting file; a longer one is no entry.
const MAX_ENTRY_BYTES: u64 = 64 * 1024;
const WAITING_DIR: &str = "waiting";

/// The queue: a directory of lock files shared by every process of this user.
pub struct Queue {
    dir: PathBuf,
    budget_mib: u64,
    max_concurrent: u32,
}

/// A held slot; its lock file records the entry of the run that holds it. Dropping it releases the lock.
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
/// `create` it is created mode 0600 and not truncated. "No such file" is then tried again, a bounded
/// number of times: macOS answers that to one of several processes creating one name at once.
pub(crate) fn open(dir: &OwnedFd, name: &str, create: bool) -> std::io::Result<File> {
    let c = CString::new(name)?;
    let flags = if create {
        libc::O_RDWR | libc::O_CREAT
    } else {
        libc::O_RDONLY
    };
    let mut tries = if create { 100 } else { 1 };
    let fd = loop {
        // SAFETY: valid descriptor and C string; the new descriptor is owned by the File below.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                c.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if fd >= 0 {
            break fd;
        }
        let e = std::io::Error::last_os_error();
        tries -= 1;
        if e.kind() != std::io::ErrorKind::NotFound || tries == 0 {
            return Err(e);
        }
        std::thread::sleep(std::time::Duration::from_micros(100));
    };
    // SAFETY: fd is a fresh descriptor; File takes ownership.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// Reads the entry in the file `name` of `dir`; `None` when it cannot be read, is longer than 64 KiB
/// or is not an entry.
fn read_entry(dir: &OwnedFd, name: &str) -> Option<StoredEntry> {
    serde_json::from_slice(&read_bounded(dir, name)?).ok()
}

/// The content of the file `name` of `dir`; `None` when it cannot be read or is longer than 64 KiB.
fn read_bounded(dir: &OwnedFd, name: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    open(dir, name, false)
        .ok()?
        .take(MAX_ENTRY_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_ENTRY_BYTES).then_some(bytes)
}

fn temporary_name(local_name: &str) -> String {
    format!("{local_name}.json.tmp")
}

fn waiting_name(local_name: &str) -> String {
    format!("{local_name}.json")
}

/// Removes `name` from `dir`, best effort: a file that is already gone, or cannot be removed, is left.
fn unlink(dir: &OwnedFd, name: &str) {
    if let Ok(c) = CString::new(name) {
        // SAFETY: valid descriptor and C string.
        unsafe { libc::unlinkat(dir.as_raw_fd(), c.as_ptr(), 0) };
    }
}

/// A run's file in the waiting directory; dropping it removes the file.
struct Waiting {
    dir: OwnedFd,
    local_name: String,
}

impl Waiting {
    /// Writes `entry` through a temporary file and a rename, so a reader sees all of it or none.
    /// `None` when it cannot: the file is a description, and the run waits without one. The mutex is
    /// not needed here, because the rename is atomic and no other run uses this name.
    fn write(queue: &Path, entry: &QueueEntry) -> Option<Waiting> {
        let local_name = &entry.data.local_name;
        // Only a local name is ever a file name here: it has no separator, and a sweep knows it.
        owner_alive(local_name)?;
        let path = queue.join(WAITING_DIR);
        if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(&path)
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return None;
        }
        let waiting = Waiting {
            dir: open_queue_dir(&path).ok()?,
            local_name: local_name.clone(),
        };
        let line = entry.to_line().ok()?;
        let temporary = temporary_name(local_name);
        let mut file = open(&waiting.dir, &temporary, true).ok()?;
        file.write_all(line.as_bytes()).ok()?;
        let from = CString::new(temporary).ok()?;
        let to = CString::new(waiting_name(local_name)).ok()?;
        let fd = waiting.dir.as_raw_fd();
        // SAFETY: a valid descriptor and two C strings.
        if unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) } != 0 {
            return None;
        }
        Some(waiting)
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        unlink(&self.dir, &temporary_name(&self.local_name));
        unlink(&self.dir, &waiting_name(&self.local_name));
    }
}

/// The local name a file of the waiting directory belongs to, temporary or not.
fn waiting_owner(file: &str) -> Option<&str> {
    file.strip_suffix(".json")
        .or_else(|| file.strip_suffix(".json.tmp"))
}

/// Removes the waiting and temporary files of processes that are gone; a file whose name is not a
/// local name's is never touched. Needs no mutex: a dead process writes nothing, no later run reuses
/// its name, and [`snapshot`] passes over dead pids by itself.
fn sweep(queue: &Path) {
    let path = queue.join(WAITING_DIR);
    let (Ok(dir), Ok(names)) = (open_queue_dir(&path), crate::stage::names_in(&path)) else {
        return;
    };
    for name in names {
        if waiting_owner(&name).and_then(owner_alive) == Some(false) {
            unlink(&dir, &name);
        }
    }
}

/// The queue as it is at one moment.
#[derive(Debug, Default)]
pub struct Snapshot {
    /// One per held slot, in slot order; `None` when the slot's content is not a readable entry.
    pub holders: Vec<Option<StoredEntry>>,
    /// The runs that wait and whose process is alive, ordered by local name, which is not the order
    /// they arrived in.
    pub waiters: Vec<StoredEntry>,
}

/// The holders and waiters of the queue at `dir`, read under its mutex, so no admission happens in
/// between. Every `slot-<n>` file present is looked at, whatever the policy says now, and every lock
/// taken is released before it returns. A queue directory that does not exist is an empty queue, and
/// nothing is created for it.
///
/// A held slot whose content does not parse is a holder with no entry. A waiting file that does not
/// parse, is not named as a local name, or belongs to a dead process is not a waiter.
///
/// Errors: `Io` when the queue directory or its waiting directory is a symlink, is not owned by the
/// user or is open to group or others, when a slot file is a symlink, or on any other I/O failure.
#[cfg_attr(not(test), expect(dead_code, reason = "Plan-004 reads it"))]
pub fn snapshot(dir: &Path) -> Result<Snapshot, QueueError> {
    let fd = match open_queue_dir(dir) {
        Err(QueueError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Snapshot::default());
        }
        other => other?,
    };
    let mutex = open(&fd, "queue.lock", true)?;
    mutex.lock()?;
    let mut snapshot = Snapshot::default();

    let mut slots: Vec<(u32, String)> = crate::stage::names_in(dir)?
        .into_iter()
        .filter_map(|n| Some((n.strip_prefix("slot-")?.parse().ok()?, n)))
        .collect();
    slots.sort();
    for (_, name) in slots {
        match open(&fd, &name, false)?.try_lock() {
            // Free: the lock just taken goes with the file at the end of the `match`.
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => snapshot.holders.push(read_entry(&fd, &name)),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }

    let path = dir.join(WAITING_DIR);
    let waiting = match open_queue_dir(&path) {
        Err(QueueError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Ok(snapshot),
        other => other?,
    };
    let mut names = crate::stage::names_in(&path)?;
    names.sort();
    snapshot.waiters = names
        .iter()
        .filter(|n| n.strip_suffix(".json").and_then(owner_alive) == Some(true))
        // A file removed since the listing is a run that stopped waiting.
        .filter_map(|n| read_entry(&waiting, n))
        .collect();
    Ok(snapshot)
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
    /// budget, then returns the slot and the milliseconds spent waiting. The slot's file then holds
    /// `entry` with `heldSince` set.
    ///
    /// Until it returns, the run has a waiting file, mode 0600 in a 0700 directory, that is removed on
    /// every exit; a waiting file that cannot be written does not refuse the run. An admission also
    /// removes the waiting files of dead processes.
    ///
    /// A ceiling above the whole budget returns `NeverFits` at once; a passed `deadline` returns
    /// `TimedOut`. A held slot counts its entry's `ceilingMiB`, whichever version wrote it; one whose
    /// content does not give it counts as the whole budget. A slot held
    /// by a process that died is free: the kernel dropped its lock. A queue directory that is a
    /// symlink, is not owned by the user, or is open to group or others, and a slot file that is a
    /// symlink, return `Io`, as does an `entry` whose `id` the `ref:` scheme refuses.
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
        // Removed on every return below, and by `attempt` on admission.
        let mut waiting = Waiting::write(&self.dir, entry);
        let start = Instant::now();
        let mut pause = FIRST_SLEEP;
        loop {
            if cancelled() {
                return Err(QueueError::Cancelled);
            }
            if let Some(slot) = self.attempt(&dir, entry, &mut waiting)? {
                sweep(&self.dir);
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
    fn attempt(
        &self,
        dir: &OwnedFd,
        entry: &QueueEntry,
        waiting: &mut Option<Waiting>,
    ) -> Result<Option<Slot>, QueueError> {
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
        if held_mib.saturating_add(entry.data.ceiling_mib) > self.budget_mib {
            return Ok(None);
        }
        let mut held = entry.clone();
        held.data.held_since = Some(Timestamp::now().rfc3339());
        let line = held
            .to_line()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        file.set_len(0)?;
        file.write_all(line.as_bytes())?;
        file.flush()?;
        // Removed while the mutex is held, so a snapshot never sees one run as holder and waiter.
        drop(waiting.take());
        // `mutex` is released on drop, after the entry is on disk, so a peer never reads it stale.
        Ok(Some(Slot { _file: file }))
    }

    /// The ceiling recorded in a held slot, as an entry or as the bare number 0.1.2 writes; the whole
    /// budget when it cannot be told, which blocks the budget instead of overcommitting it.
    fn held_ceiling(&self, dir: &OwnedFd, name: &str) -> u64 {
        let ceiling = || {
            let bytes = read_bounded(dir, name)?;
            match serde_json::from_slice::<StoredEntry>(&bytes) {
                Ok(entry) => entry.data.get("ceilingMiB")?.as_u64(),
                Err(_) => std::str::from_utf8(&bytes).ok()?.trim().parse().ok(),
            }
        };
        ceiling().unwrap_or(self.budget_mib)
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

    fn waiting_names(q: &std::path::Path) -> Vec<String> {
        let mut names = crate::stage::names_in(&q.join("waiting")).unwrap_or_default();
        names.sort();
        names
    }

    fn soon() -> Option<Instant> {
        Some(Instant::now() + Duration::from_millis(100))
    }

    fn slot_json(q: &std::path::Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(q.join("slot-0")).unwrap()).unwrap()
    }

    /// The pid of a process that has ended and been reaped.
    fn dead_pid() -> u32 {
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        child.wait().unwrap();
        child.id()
    }

    #[test]
    fn a_held_slot_holds_the_entry_with_held_since() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 1);
        let e = entry(10);
        let (_held, _) = q.acquire(&e, None).unwrap();
        let got = slot_json(&path);
        assert_eq!(got["id"], e.id.as_str());
        assert_eq!(got["data"]["localName"], e.data.local_name.as_str());
        assert_eq!(got["data"]["ceilingMiB"], 10);
        assert!(got["data"]["heldSince"].as_str().unwrap().ends_with('Z'));
    }

    #[test]
    fn a_later_versions_entry_counts_only_what_it_holds() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 2);
        let (_held, _) = q.acquire(&entry(10), None).unwrap();
        let later =
            r#"{"id":"x","data":{"formatVersion":9,"backend":"new","ceilingMiB":60,"more":1}}"#;
        std::fs::write(path.join("slot-0"), later).unwrap();
        assert!(matches!(
            q.acquire(&entry(41), soon()),
            Err(QueueError::TimedOut)
        ));
        q.acquire(&entry(40), soon()).unwrap();
    }

    /// An oversize file is not read to its end.
    #[test]
    fn a_slot_that_is_no_entry_counts_as_the_whole_budget() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 2);
        let (_held, _) = q.acquire(&entry(10), None).unwrap();
        let big = format!(
            r#"{{"id":"x","data":{{"ceilingMiB":1,"pad":"{}"}}}}"#,
            "a".repeat(70_000)
        );
        for text in [
            "",
            "ten",
            big.as_str(),
            r#"{"id":"x","data":{"ceilingMiB":-1}}"#,
        ] {
            std::fs::write(path.join("slot-0"), text).unwrap();
            assert!(matches!(
                q.acquire(&entry(1), soon()),
                Err(QueueError::TimedOut)
            ));
        }
    }

    /// 0.1.2 writes a bare number, and the two versions can share a queue during an update.
    #[test]
    fn a_bare_number_in_a_held_slot_is_its_ceiling() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 2);
        let (_held, _) = q.acquire(&entry(1), None).unwrap();
        std::fs::write(path.join("slot-0"), "60").unwrap();
        assert!(matches!(
            q.acquire(&entry(41), soon()),
            Err(QueueError::TimedOut)
        ));
        q.acquire(&entry(40), soon()).unwrap();
    }

    /// The file appears whole, by a rename: a reader of the name never sees part of an entry.
    #[test]
    fn a_waiting_file_replaces_its_name_and_is_not_written_in_place() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 1);
        let (_held, _) = q.acquire(&entry(100), None).unwrap();
        let e = entry(1);
        let waiting = path.join(WAITING_DIR);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&waiting)
            .unwrap();
        let name = waiting.join(waiting_name(&e.data.local_name));
        std::fs::write(&name, "before").unwrap();
        let mut before = File::open(&name).unwrap();
        assert!(matches!(q.acquire(&e, soon()), Err(QueueError::TimedOut)));
        let mut text = String::new();
        before.read_to_string(&mut text).unwrap();
        assert_eq!(text, "before");
    }

    #[test]
    fn a_snapshot_waits_for_an_admission_in_progress() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let (_held, _) = Queue::new(path.clone(), 100, 1)
            .acquire(&entry(1), None)
            .unwrap();
        let admission = File::open(path.join("queue.lock")).unwrap();
        admission.lock().unwrap();
        std::thread::scope(|s| {
            let reader = s.spawn(|| snapshot(&path).unwrap());
            std::thread::sleep(Duration::from_millis(300));
            assert!(!reader.is_finished(), "it read during the admission");
            drop(admission);
            assert_eq!(reader.join().unwrap().holders.len(), 1);
        });
    }

    #[test]
    fn a_waiting_file_exists_while_it_waits_and_goes_on_every_exit() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 1);
        let (held, _) = q.acquire(&entry(10), None).unwrap();
        assert!(waiting_names(&path).is_empty(), "admitted");

        let e = entry(10);
        let name = format!("{}.json", e.data.local_name);
        let seen = std::cell::RefCell::new(None);
        let look = || {
            let text = std::fs::read_to_string(path.join("waiting").join(&name)).ok();
            *seen.borrow_mut() = text;
        };
        let r = q.acquire_unless(&e, soon(), &|| {
            look();
            false
        });
        assert!(matches!(r, Err(QueueError::TimedOut)));
        let text = seen.borrow_mut().take().expect("a waiting file");
        assert_eq!(serde_json::from_str::<QueueEntry>(&text).unwrap(), e);
        assert!(waiting_names(&path).is_empty(), "timed out");

        let r = q.acquire_unless(&e, None, &|| {
            look();
            true
        });
        assert!(matches!(r, Err(QueueError::Cancelled)));
        assert!(seen.borrow().is_some());
        assert!(waiting_names(&path).is_empty(), "cancelled");
        drop(held);

        let r = q.acquire_unless(&e, None, &|| {
            look();
            std::fs::remove_file(path.join("slot-0")).unwrap();
            std::os::unix::fs::symlink(d.path().join("v"), path.join("slot-0")).unwrap();
            false
        });
        assert!(matches!(r, Err(QueueError::Io(_))));
        assert!(waiting_names(&path).is_empty(), "I/O error");
    }

    #[test]
    fn never_fits_leaves_no_file() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        assert!(
            Queue::new(path.clone(), 100, 1)
                .acquire(&entry(101), None)
                .is_err()
        );
        assert!(!path.exists());
    }

    #[test]
    fn a_waiting_file_that_cannot_be_written_does_not_refuse_the_run() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 1);
        drop(q.acquire(&entry(1), None).unwrap());

        // The final name is a directory: the rename fails and the temporary file is removed.
        let e = entry(1);
        let blocked = format!("{}.json", e.data.local_name);
        std::fs::create_dir(path.join("waiting").join(&blocked)).unwrap();
        drop(q.acquire(&e, None).unwrap());
        assert_eq!(waiting_names(&path), std::slice::from_ref(&blocked));

        // A directory open to others, and a link, are never written into.
        std::fs::remove_dir(path.join("waiting").join(&blocked)).unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(path.join("waiting"), mode).unwrap();
        drop(q.acquire(&entry(1), None).unwrap());
        std::fs::remove_dir(path.join("waiting")).unwrap();
        let elsewhere = d.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        let dead = format!("r{}-0-20261210T140311123456789Z.json", dead_pid());
        std::fs::write(elsewhere.join(&dead), "keep").unwrap();
        std::os::unix::fs::symlink(&elsewhere, path.join("waiting")).unwrap();
        drop(q.acquire(&entry(1), None).unwrap());
        assert_eq!(crate::stage::names_in(&elsewhere).unwrap(), [dead]);
    }

    #[test]
    fn an_admission_sweeps_the_files_of_dead_processes_only() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 1);
        drop(q.acquire(&entry(1), None).unwrap());
        let (dead, live) = (dead_pid(), std::process::id());
        let stamp = "20261210T140311123456789Z";
        let kept = [
            format!("r{live}-0-{stamp}.json"),
            format!("r{live}-1-{stamp}.json.tmp"),
            "notes.json".to_owned(),
            format!("r{dead}-0-{stamp}.txt"),
        ];
        let swept = [
            format!("r{dead}-0-{stamp}.json"),
            format!("r{dead}-1-{stamp}.json.tmp"),
        ];
        for name in kept.iter().chain(&swept) {
            std::fs::write(path.join("waiting").join(name), "{}").unwrap();
        }
        drop(q.acquire(&entry(1), None).unwrap());
        let mut want = kept.to_vec();
        want.sort();
        assert_eq!(waiting_names(&path), want);
    }

    #[test]
    fn a_snapshot_shows_holders_and_live_waiters() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 2);
        let holder = entry(100);
        let (held, _) = q.acquire(&holder, None).unwrap();
        let waiter = entry(5);
        let dead = format!("r{}-0-20261210T140311123456789Z.json", dead_pid());

        let seen = std::cell::RefCell::new(None);
        let r = q.acquire_unless(&waiter, None, &|| {
            std::fs::write(path.join("waiting").join(&dead), r#"{"id":"d","data":{}}"#).unwrap();
            *seen.borrow_mut() = Some(snapshot(&path).unwrap());
            true
        });
        assert!(matches!(r, Err(QueueError::Cancelled)));
        let got = seen.borrow_mut().take().unwrap();
        assert_eq!(got.holders.len(), 1, "slot-1 is free");
        let entry_held = got.holders[0].as_ref().unwrap();
        assert_eq!(entry_held.id, holder.id);
        assert!(entry_held.data["heldSince"].is_string());
        assert_eq!(got.waiters.len(), 1, "the dead one is not a waiter");
        assert_eq!(
            got.waiters[0].data,
            serde_json::to_value(&waiter.data).unwrap()
        );

        std::fs::write(path.join("slot-0"), "100").unwrap();
        let got = snapshot(&path).unwrap();
        assert!(matches!(got.holders.as_slice(), [None]), "held, no entry");

        // A released slot keeps its last content and is no holder; the lock is released too.
        drop(held);
        // A child another test forks can hold a copy of the descriptor until it execs.
        let end = Instant::now() + Duration::from_secs(5);
        while !snapshot(&path).unwrap().holders.is_empty() {
            assert!(Instant::now() < end, "the slot is still held");
            std::thread::sleep(Duration::from_millis(5));
        }
        q.acquire(&entry(100), soon()).unwrap();
    }

    /// The end state only: the order, the waiting file removed before the mutex is released, is what
    /// keeps a snapshot taken in between from seeing one run twice.
    #[test]
    fn an_admitted_run_is_a_holder_and_not_a_waiter() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let (_held, _) = Queue::new(path.clone(), 100, 1)
            .acquire(&entry(1), None)
            .unwrap();
        let got = snapshot(&path).unwrap();
        assert_eq!((got.holders.len(), got.waiters.len()), (1, 0));
    }

    #[test]
    fn a_snapshot_of_no_queue_is_empty_and_creates_nothing() {
        let d = tempfile::tempdir().unwrap();
        let got = snapshot(&d.path().join("q")).unwrap();
        assert!(got.holders.is_empty() && got.waiters.is_empty());
        assert!(!d.path().join("q").exists());
    }

    /// The first runs on a new data directory create its files at the same moment; none may fail.
    #[test]
    fn many_openers_that_create_one_name_at_once_all_get_it() {
        for _ in 0..100 {
            let d = tempfile::tempdir().unwrap();
            std::fs::set_permissions(
                d.path(),
                std::os::unix::fs::PermissionsExt::from_mode(0o700),
            )
            .unwrap();
            let start = std::sync::Barrier::new(8);
            std::thread::scope(|s| {
                for _ in 0..8 {
                    s.spawn(|| {
                        let dir = open_queue_dir(d.path()).unwrap();
                        start.wait();
                        open(&dir, "queue.lock", true).unwrap();
                    });
                }
            });
        }
    }
}
