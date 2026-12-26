// SPDX-License-Identifier: Apache-2.0
//! The on-disk run queue.
//!
//! CLI invocations and the MCP server are separate processes, so the cap on concurrent runs and the
//! global memory budget live on disk: one lock file per slot under a queue directory. There is no
//! daemon, and a slot held by a process that died is released by the kernel with its descriptor.
//!
//! A held slot's file holds its run's [`QueueEntry`]; a run that waits has the same entry in
//! `waiting/<localName>.json`. Both describe a run; only a slot's lock says it is held.
//!
//! An entry can hold the run's command, so it goes with the run: a [`Slot`] empties its file when it is
//! dropped. What a process that ended without that left there (killed, interrupted at the terminal, or an MCP
//! server whose client went away) stays until the next run takes a slot. Version 0.2.0 empties only the slot it
//! takes.
//!
//! A run that waits holds a lock on its waiting file, so the file of a process that is gone is known as such
//! even when its pid belongs to another process by then.

use std::ffi::CString;
use std::fs::{File, TryLockError};
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, FileExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::context::{Timestamp, owner_alive};
use crate::dirs::unlink;
use crate::state::{QueueEntry, StoredEntry};

const FIRST_SLEEP: Duration = Duration::from_millis(20);
const MAX_SLEEP: Duration = Duration::from_millis(250);
/// The most read of a slot or a waiting file; a longer one is no entry.
const MAX_ENTRY_BYTES: u64 = 64 * 1024;
const WAITING_DIR: &str = "waiting";
const MUTEX: &str = "queue.lock";
/// How long a run whose command just started waits for the mutex: nothing watches the command meanwhile.
const START_WAIT: Duration = Duration::from_millis(250);
/// How long a run that ended waits for the mutex, before it gives its verdict.
const END_WAIT: Duration = Duration::from_secs(1);
/// How long a reader of the queue waits for the mutex. Whoever holds it does so for some milliseconds, unless it is suspended.
const READ_WAIT: Duration = Duration::from_secs(5);

/// The queue: a directory of lock files shared by every process of this user.
pub struct Queue {
    dir: PathBuf,
    budget_mib: u64,
    max_concurrent: u32,
}

/// A locked file. Dropping it releases the lock itself and not only this descriptor, of which a child
/// process being started can hold a copy for a moment.
struct Locked(File);

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// A held slot; its lock file records the entry of the run that holds it.
///
/// Dropping it empties the file and releases the lock. When another process holds the queue's mutex for over
/// a second, or the file cannot be emptied, the lock is released all the same and the entry stays in the file
/// until the next run takes a slot, as it does when the process ends without dropping the slot.
pub struct Slot {
    file: Locked,
    dir: OwnedFd,
    entry: QueueEntry,
    /// What the file held when the slot was taken: `entry` as a line.
    line: String,
}

impl Slot {
    /// Writes to the slot's file that the command of its run started `at` a moment, and says whether there is nothing left to
    /// do. It is not done when the queue's mutex is not free, which is waited for 250 ms the `first` time and not at all after
    /// it; the entry then stays as it was. One that cannot be written is not tried again.
    pub fn started(&self, at: Timestamp, first: bool) -> bool {
        let mut entry = self.entry.clone();
        entry.data.started_at = Some(at.rfc3339());
        let Ok(line) = entry.to_line() else {
            return true;
        };
        let wait = if first { START_WAIT } else { Duration::ZERO };
        let Some(_mutex) = mutex_within(&self.dir, wait) else {
            return false;
        };
        let _ = rewrite(&self.file.0, self.line.as_bytes(), line.as_bytes());
        true
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mutex = mutex_within(&self.dir, END_WAIT);
        // Without the mutex a reader could see the slot held and empty, and count it as the whole budget.
        if mutex.is_some() {
            let _ = self.file.0.set_len(0);
        }
        // For the same reason the slot is released here, before the mutex: a field is dropped after it.
        let _ = self.file.0.unlock();
    }
}

/// The queue's mutex, or `None` when it cannot be had within `wait`.
fn mutex_within(dir: &OwnedFd, wait: Duration) -> Option<Locked> {
    let file = open(dir, MUTEX, true).ok()?;
    lock_within(&file, false, wait)
        .ok()?
        .then_some(Locked(file))
}

/// Takes the lock on `file`, shared or not, trying for `wait`; `false` when others held it for as long.
pub(crate) fn lock_within(file: &File, shared: bool, wait: Duration) -> std::io::Result<bool> {
    let end = Instant::now() + wait;
    loop {
        let tried = if shared {
            file.try_lock_shared()
        } else {
            file.try_lock()
        };
        match tried {
            Ok(()) => return Ok(true),
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) if Instant::now() < end => {
                sleep(Duration::from_millis(5))
            }
            Err(TryLockError::WouldBlock) => return Ok(false),
        }
    }
}

/// Makes `new` the content of `file`, which is `old`. What is past the end of `old` is written first, because
/// that is what a full disk refuses; on an error the file is made `old` again.
fn rewrite(file: &File, old: &[u8], new: &[u8]) -> std::io::Result<()> {
    let (head, tail) = new.split_at(old.len().min(new.len()));
    file.write_all_at(tail, head.len() as u64)
        .and_then(|()| file.write_all_at(head, 0))
        .and_then(|()| file.set_len(new.len() as u64))
        .inspect_err(|_| {
            let _ = file.write_all_at(old, 0);
            let _ = file.set_len(old.len() as u64);
        })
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
    /// Another process held the queue's mutex for as long as a reader waits.
    Busy,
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
            QueueError::Busy => write!(
                f,
                "another process holds the queue's lock and does not let go of it"
            ),
        }
    }
}

impl std::error::Error for QueueError {}

/// Where the runs that wait have their files, in the queue directory `queue`.
pub fn waiting_dir(queue: &Path) -> PathBuf {
    queue.join(WAITING_DIR)
}

/// Opens the queue directory without following a symlink and requires it to belong to this user
/// with no group or other access: a directory anyone else can write to would let them swap a slot
/// file for a link, and one they can read would let them watch the reservations.
pub fn open_queue_dir(dir: &std::path::Path) -> Result<OwnedFd, QueueError> {
    let fd = crate::dirs::open_dir(dir)?;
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
pub fn open(dir: &OwnedFd, name: &str, create: bool) -> std::io::Result<File> {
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

/// A run's file in the waiting directory; dropping it removes the file.
struct Waiting {
    dir: OwnedFd,
    local_name: String,
    /// Locked from before its content was written.
    file: Locked,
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
        let dir = open_queue_dir(&path).ok()?;
        let line = entry.to_line().ok()?;
        let temporary = temporary_name(local_name);
        let file = open(&dir, &temporary, true).ok()?;
        let locked = file.try_lock().is_ok();
        let waiting = Waiting {
            dir,
            local_name: local_name.clone(),
            file: Locked(file),
        };
        if !locked {
            return None;
        }
        waiting.file.0.write_all_at(line.as_bytes(), 0).ok()?;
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

/// Whether `file` of the waiting directory `dir` was left by a process that is gone; `false` for a file whose
/// name is not a local name's. A pid in use proves nothing when the content was written under the file's lock,
/// which [`Waiting`] holds for as long as the run waits: such a file with no lock on it is a dead one's.
fn abandoned(dir: &OwnedFd, file: &str) -> bool {
    match waiting_owner(file).and_then(owner_alive) {
        None => false,
        Some(false) => true,
        Some(true) => {
            read_bounded(dir, file).is_some_and(|content| written_under_lock(&content))
                && open(dir, file, false).is_ok_and(|f| {
                    let free = f.try_lock_shared().is_ok();
                    drop(Locked(f));
                    free
                })
        }
    }
}

/// Whether `content`, whole or cut short, is that of a version that locks its waiting file. An entry without
/// `timeoutMs`, as 0.2.0 writes it, may have no lock; it has no command either. The field comes before the
/// command, and inside a text its quotes would be escaped.
fn written_under_lock(content: &[u8]) -> bool {
    let field = b"\"timeoutMs\":";
    content.windows(field.len()).any(|w| w == field)
}

/// Removes the waiting and temporary files of processes that are gone; a file whose name is not a
/// local name's is never touched. Needs no mutex: a dead process writes nothing, no later run reuses
/// its name, and [`snapshot`] passes over such files by itself.
fn sweep(queue: &Path) {
    let path = queue.join(WAITING_DIR);
    let (Ok(dir), Ok(names)) = (open_queue_dir(&path), crate::dirs::names_in(&path)) else {
        return;
    };
    for name in names {
        if abandoned(&dir, &name) {
            unlink(&dir, &name);
        }
    }
}

/// The slot files present in the queue directory, in slot order, whatever the policy says now.
fn slot_files(dir: &OwnedFd) -> std::io::Result<Vec<String>> {
    let mut slots: Vec<(u32, String)> = crate::dirs::list_names(dir)?
        .into_iter()
        .filter_map(|n| n.into_string().ok())
        .filter_map(|n| Some((n.strip_prefix("slot-")?.parse().ok()?, n)))
        .collect();
    slots.sort();
    Ok(slots.into_iter().map(|(_, name)| name).collect())
}

/// Empties every slot nobody holds, best effort: what is there was left by a process that ended without
/// dropping its [`Slot`]. Called with the mutex held, so nobody sees the locks it takes.
fn empty_free_slots(dir: &OwnedFd) {
    for name in slot_files(dir).unwrap_or_default() {
        if let Ok(file) = open(dir, &name, true)
            && file.try_lock().is_ok()
        {
            let _ = Locked(file).0.set_len(0);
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

/// The queue's mutex for a reader.
fn lock_to_read(dir: &OwnedFd) -> Result<Locked, QueueError> {
    let end = Instant::now() + READ_WAIT;
    lock_in_turn(open(dir, MUTEX, true)?, &|| Instant::now() >= end)?.ok_or(QueueError::Busy)
}

/// Takes the lock on `file` in the order it was asked for, or gives up, with `None`, once `gives_up()` is true. Whoever tries
/// again and again instead can be passed over for as long as others come and go.
fn lock_in_turn(file: File, gives_up: &dyn Fn() -> bool) -> std::io::Result<Option<Locked>> {
    match file.try_lock() {
        Ok(()) => return Ok(Some(Locked(file))),
        Err(TryLockError::Error(e)) => return Err(e),
        Err(TryLockError::WouldBlock) => {}
    }
    // Whoever holds the lock has already kept a thread of this process waiting for as long as it was worth. No second one is left
    // behind, or a reader that asks again and again would gather them.
    if GIVEN_UP.load(Ordering::Acquire) > 0 {
        while !gives_up() {
            if lock_within(&file, false, FIRST_SLEEP)? {
                return Ok(Some(Locked(file)));
            }
        }
        return Ok(None);
    }
    // The system's own wait has no limit, so a thread waits. One given up on goes on until it has its turn, and lets go of it at
    // once.
    let wait = Arc::new(AtomicU8::new(WAITING));
    let (turn, taken) = std::sync::mpsc::channel();
    let its = Arc::clone(&wait);
    std::thread::Builder::new().spawn(move || {
        let locked = file.lock().map(|()| Locked(file));
        if its.swap(TAKEN, Ordering::AcqRel) == WAITING {
            let _ = turn.send(locked);
        } else {
            drop(locked);
            GIVEN_UP.fetch_sub(1, Ordering::AcqRel);
        }
    })?;
    loop {
        match taken.recv_timeout(FIRST_SLEEP) {
            Ok(locked) => return locked.map(Some),
            Err(_) if !gives_up() => {}
            Err(_) => {
                GIVEN_UP.fetch_add(1, Ordering::AcqRel);
                if wait.swap(LEFT_ALONE, Ordering::AcqRel) == WAITING {
                    return Ok(None);
                }
                // Its turn came just now, and what it has is on its way.
                GIVEN_UP.fetch_sub(1, Ordering::AcqRel);
                let locked = taken.recv().map_err(std::io::Error::other)?;
                return locked.map(Some);
            }
        }
    }
}

/// How many threads of this process wait for a lock that nobody here wants any more.
static GIVEN_UP: AtomicUsize = AtomicUsize::new(0);

/// A thread's wait for a lock: nobody has decided it yet, its turn came, or it was given up on.
const WAITING: u8 = 0;
const TAKEN: u8 = 1;
const LEFT_ALONE: u8 = 2;

/// What became of a request to signal the process of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signalled {
    /// It was sent.
    Yes,
    /// No run of that name holds a slot or waits.
    NotLive,
    /// The process does not say that it takes the signal: a version before `ownerStart`, which can own other runs.
    Unwilling,
    /// The pid is of another process than the entry's.
    OtherProcess,
}

/// Has `send` signal the process of the run `local_name` of the queue at `dir`, by its pid, and only when it is proven to be the
/// run's: the lock of its slot or of its waiting file is held, and `start_of` gives for the pid the start its entry has. The
/// queue's mutex is held from the reading to the signal, so the run cannot let go of its slot in between.
///
/// Errors as [`snapshot`], and with `Io` what `send` failed with.
pub fn signal_owner(
    dir: &Path,
    local_name: &str,
    start_of: &dyn Fn(u32) -> Option<String>,
    send: &dyn Fn(u32) -> std::io::Result<()>,
) -> Result<Signalled, QueueError> {
    let Some((fd, _mutex)) = open_to_read(dir)? else {
        return Ok(Signalled::NotLive);
    };
    let live = read_live(dir, &fd)?;
    let named =
        |e: &&StoredEntry| e.data.get("localName").and_then(|n| n.as_str()) == Some(local_name);
    let all = live.holders.iter().flatten().chain(&live.waiters);
    let Some(entry) = all.into_iter().find(named) else {
        return Ok(Signalled::NotLive);
    };
    let pid = entry.data.get("pid").and_then(|p| p.as_u64());
    let start = entry.data.get("ownerStart").and_then(|s| s.as_str());
    let (Some(pid), Some(start)) = (pid.and_then(|p| u32::try_from(p).ok()), start) else {
        return Ok(Signalled::Unwilling);
    };
    // 0 and 1 are never a run's, and a signal to 0 goes to this process's own group.
    if pid <= 1 || start_of(pid).as_deref() != Some(start) {
        return Ok(Signalled::OtherProcess);
    }
    send(pid)?;
    Ok(Signalled::Yes)
}

/// The holders and waiters of the queue at `dir`, read under its mutex, so no admission happens in
/// between. Every `slot-<n>` file present is looked at, whatever the policy says now, and every lock
/// taken is released before it returns. A queue directory that does not exist is an empty queue, and
/// nothing is created for it.
///
/// A held slot whose content does not parse is a holder with no entry. A waiting file that does not
/// parse, is not named as a local name, or was left by a process that is gone is not a waiter.
///
/// Errors: `Io` when the queue directory or its waiting directory is a symlink, is not owned by the
/// user or is open to group or others, when a slot file is a symlink, or on any other I/O failure; `Busy` when another process
/// holds the mutex for five seconds.
pub fn snapshot(dir: &Path) -> Result<Snapshot, QueueError> {
    match open_to_read(dir)? {
        Some((fd, _mutex)) => read_live(dir, &fd),
        None => Ok(Snapshot::default()),
    }
}

/// The queue directory `dir` and its mutex, held; `None` when there is no such directory.
fn open_to_read(dir: &Path) -> Result<Option<(OwnedFd, Locked)>, QueueError> {
    let fd = match open_queue_dir(dir) {
        Err(QueueError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let mutex = lock_to_read(&fd)?;
    Ok(Some((fd, mutex)))
}

/// [`snapshot`] of `dir`, open as `fd`, by one who holds its mutex.
fn read_live(dir: &Path, fd: &OwnedFd) -> Result<Snapshot, QueueError> {
    let mut snapshot = Snapshot::default();

    for name in slot_files(fd)? {
        let file = open(fd, &name, false)?;
        match file.try_lock() {
            Ok(()) => drop(Locked(file)),
            Err(TryLockError::WouldBlock) => snapshot.holders.push(read_entry(fd, &name)),
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
    }

    let path = dir.join(WAITING_DIR);
    let waiting = match open_queue_dir(&path) {
        Err(QueueError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Ok(snapshot),
        other => other?,
    };
    let mut names = crate::dirs::names_in(&path)?;
    names.sort();
    snapshot.waiters = names
        .iter()
        .filter(|n| n.strip_suffix(".json").and_then(owner_alive) == Some(true))
        .filter(|n| !abandoned(&waiting, n))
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
    /// removes the waiting files of dead processes and empties every slot that is free.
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
        let mut dir = open_queue_dir(&self.dir)?;
        // Removed on every return below, and by `attempt` on admission.
        let mut waiting = Waiting::write(&self.dir, entry);
        let start = Instant::now();
        let mut pause = FIRST_SLEEP;
        loop {
            if cancelled() {
                return Err(QueueError::Cancelled);
            }
            // The mutex is waited for as the slot is, with the same ends: a process suspended while it holds it stops nobody for good.
            // The mutex has the time a reader gives it even past the deadline, which is about the slot: it is held for moments, and
            // under load its turn can still take one.
            let patience = Instant::now() + READ_WAIT;
            let is_late = || deadline.is_some_and(|d| Instant::now() >= d.max(patience));
            let gives_up = || cancelled() || is_late();
            let Some(mutex) = lock_in_turn(open(&dir, MUTEX, true)?, &gives_up)? else {
                return Err(match cancelled() {
                    true => QueueError::Cancelled,
                    false => QueueError::TimedOut,
                });
            };
            match self.attempt(dir, mutex, entry, &mut waiting)? {
                Ok(slot) => {
                    sweep(&self.dir);
                    let waited = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                    return Ok((slot, waited));
                }
                Err(not_taken) => dir = not_taken,
            }
            pause = self.nap(pause, deadline)?;
        }
    }

    /// Sleeps for `pause`, at most until `deadline`, and gives the next pause; `TimedOut` past the deadline.
    fn nap(&self, pause: Duration, deadline: Option<Instant>) -> Result<Duration, QueueError> {
        let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        if left.is_some_and(|left| left.is_zero()) {
            return Err(QueueError::TimedOut);
        }
        sleep(left.map_or(pause, |left| pause.min(left)));
        Ok((pause * 2).min(MAX_SLEEP))
    }

    /// One attempt under the queue's `mutex`; `dir`, the queue directory, goes to the slot, and is given back
    /// when no slot is free or the budget does not fit.
    fn attempt(
        &self,
        dir: OwnedFd,
        mutex: Locked,
        entry: &QueueEntry,
        waiting: &mut Option<Waiting>,
    ) -> Result<Result<Slot, OwnedFd>, QueueError> {
        let mut chosen: Option<Locked> = None;
        let mut held_mib: u64 = 0;
        for i in 0..self.max_concurrent {
            let name = format!("slot-{i}");
            let file = open(&dir, &name, true)?;
            match file.try_lock() {
                Ok(()) if chosen.is_none() => chosen = Some(Locked(file)),
                Ok(()) => drop(Locked(file)),
                Err(TryLockError::WouldBlock) => {
                    held_mib = held_mib.saturating_add(self.held_ceiling(&dir, &name));
                }
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        let Some(file) = chosen else {
            return Ok(Err(dir));
        };
        if held_mib.saturating_add(entry.data.ceiling_mib) > self.budget_mib {
            return Ok(Err(dir));
        }
        let mut held = entry.clone();
        held.data.held_since = Some(Timestamp::now().rfc3339());
        let line = held
            .to_line()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        file.0
            .set_len(0)
            .and_then(|()| file.0.write_all_at(line.as_bytes(), 0))
            .inspect_err(|_| {
                // The run is refused; a part of its command does not stay.
                let _ = file.0.set_len(0);
            })?;
        empty_free_slots(&dir);
        // Removed while the mutex is held, so a snapshot never sees one run as holder and waiter.
        drop(waiting.take());
        // Released after the entry is on disk, so a peer never reads it stale.
        drop(mutex);
        Ok(Ok(Slot {
            file,
            dir,
            entry: held,
            line,
        }))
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
        let run = RunContext::mint(Entry::Cli, None, false);
        QueueEntry::waiting(&run, BackendId::AppleContainer, ceiling_mib)
    }

    /// A process suspended while it holds the mutex stops nobody for good, and what waited in vain leaves no lock behind.
    #[test]
    fn a_mutex_never_let_go_of_ends_every_wait_in_time() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 1);
        drop(q.acquire(&entry(1), None).unwrap());
        let suspended = File::open(path.join(MUTEX)).unwrap();
        suspended.lock().unwrap();
        let at = Instant::now();
        let late = Some(at + Duration::from_millis(200));
        std::thread::scope(|s| {
            // At once, because each takes the five seconds it gives the mutex.
            s.spawn(|| {
                let waited = q.acquire(&entry(1), late);
                assert!(matches!(waited, Err(QueueError::TimedOut)));
            });
            s.spawn(|| assert!(matches!(snapshot(&path), Err(QueueError::Busy))));
        });
        assert!(at.elapsed() < Duration::from_secs(8));
        // Who no longer wants the slot does not wait for the mutex either.
        let at = Instant::now();
        let unwanted = || at.elapsed() > Duration::from_millis(400);
        let gone = q.acquire_unless(&entry(1), None, &unwanted);
        assert!(matches!(gone, Err(QueueError::Cancelled)));
        assert!(at.elapsed() < Duration::from_secs(2));
        // One reader that comes back leaves no more threads than the first did.
        let left = GIVEN_UP.load(Ordering::Acquire);
        assert!(left > 0);
        assert!(matches!(snapshot(&path), Err(QueueError::Busy)));
        assert_eq!(GIVEN_UP.load(Ordering::Acquire), left);
        suspended.unlock().unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while GIVEN_UP.load(Ordering::Acquire) > 0 {
            assert!(Instant::now() < end, "a thread kept waiting");
            sleep(FIRST_SLEEP);
        }
        let (_slot, _) = q
            .acquire(&entry(1), Some(Instant::now() + Duration::from_secs(5)))
            .unwrap();
        assert_eq!(snapshot(&path).unwrap().holders.len(), 1);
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

    /// Class: a reader that takes the mutex while slots are taken, given their start and released. It never
    /// finds a held slot it cannot read, which would count as the whole budget.
    #[test]
    fn a_held_slot_is_readable_at_every_moment() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        drop(
            Queue::new(path.clone(), 1000, 3)
                .acquire(&entry(1), None)
                .unwrap(),
        );
        let stop = std::sync::atomic::AtomicBool::new(false);
        let relaxed = std::sync::atomic::Ordering::Relaxed;
        let (mut read, mut started) = (0, 0);
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    let q = Queue::new(path.clone(), 1000, 3);
                    let mut e = entry(10);
                    e.data.argv = Some(vec!["work".repeat(1000)]);
                    while !stop.load(relaxed) {
                        // Three runs, three slots and room for all: none ever waits for another's.
                        let (slot, _) = q.acquire(&e, soon()).expect("a slot is free");
                        slot.started(Timestamp::now(), true);
                        drop(slot);
                    }
                });
            }
            let end = Instant::now() + Duration::from_secs(2);
            let mut unreadable = 0;
            while Instant::now() < end {
                for held in snapshot(&path).unwrap().holders {
                    read += 1;
                    unreadable += u32::from(held.is_none());
                    let start = held.map(|h| h.data["startedAt"].is_string());
                    started += u32::from(start == Some(true));
                }
            }
            stop.store(true, relaxed);
            assert_eq!(unreadable, 0, "of {read}");
        });
        assert!(read > 100 && started > 10, "{started} of {read}");
    }

    #[test]
    fn a_released_slot_is_empty_and_free() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let (slot, _) = Queue::new(path.clone(), 100, 1)
            .acquire(&entry(1), None)
            .unwrap();
        slot.started(Timestamp::now(), true);
        assert!(slot_json(&path)["data"]["startedAt"].is_string());
        // What a child process being started has for a moment. Held and empty would be the whole budget.
        let _copy = slot.file.0.try_clone().unwrap();
        drop(slot);
        assert!(snapshot(&path).unwrap().holders.is_empty());
        assert_eq!(std::fs::read(path.join("slot-0")).unwrap(), b"");
        assert!(File::open(path.join("slot-0")).unwrap().try_lock().is_ok());
    }

    /// Slots a killed process left, one past a cap lowered since included. A held one is not touched.
    #[test]
    fn an_admission_empties_every_free_slot() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 2);
        let (_held, _) = q.acquire(&entry(10), None).unwrap();
        let held = std::fs::read(path.join("slot-0")).unwrap();
        for name in ["slot-1", "slot-2", "slot-7", "notes"] {
            std::fs::write(path.join(name), "left").unwrap();
        }
        // One that cannot be opened refuses nobody.
        std::os::unix::fs::symlink(path.join("notes"), path.join("slot-9")).unwrap();
        let (_other, _) = q.acquire(&entry(10), None).unwrap();
        let read = |name: &str| std::fs::read(path.join(name)).unwrap();
        assert_eq!(read("slot-0"), held);
        assert!(read("slot-1").starts_with(b"{"));
        assert!(read("slot-2").is_empty() && read("slot-7").is_empty());
        assert_eq!(read("notes"), b"left");
    }

    /// Class: the file cannot grow, as on a full disk; the limit is the process's, so the check runs in a
    /// process of its own, this test again.
    #[test]
    fn an_entry_that_cannot_be_rewritten_stays_as_it_was() {
        use std::os::unix::process::CommandExt;
        const FILE: &str = "ES_REWRITE_FILE";
        let old = [b'o'; 4000];
        let new = [b'n'; 4050];
        if let Some(path) = std::env::var_os(FILE) {
            let file = File::options().write(true).open(path).unwrap();
            assert!(rewrite(&file, &old, &new).is_err());
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("f");
        // Nothing of the new entry fits, some of its end does, and some of its start.
        for limit in [4000, 4020, 100] {
            std::fs::write(&path, old).unwrap();
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "queue::tests::an_entry_that_cannot_be_rewritten_stays_as_it_was",
                ])
                .env(FILE, &path)
                .stdout(std::process::Stdio::piped());
            // SAFETY: both calls are async-signal-safe and touch only the child.
            unsafe {
                command.pre_exec(move || {
                    let limit = libc::rlimit {
                        rlim_cur: limit,
                        rlim_max: limit,
                    };
                    libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
                    match libc::setrlimit(libc::RLIMIT_FSIZE, &limit) {
                        0 => Ok(()),
                        _ => Err(std::io::Error::last_os_error()),
                    }
                });
            }
            let out = command.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
            assert!(std::fs::read(&path).unwrap() == old, "limit {limit}");
        }
        let file = File::options().write(true).open(&path).unwrap();
        for (from, to) in [(&old[..], &new[..]), (&new[..], &old[..])] {
            rewrite(&file, from, to).unwrap();
            assert!(std::fs::read(&path).unwrap() == to);
        }
    }

    /// The entry 0.2.0 writes, which has none of the fields added since, and one with all of them.
    #[test]
    fn a_held_entry_counts_its_ceiling_with_and_without_the_later_fields() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/run-state");
        for name in ["queue-holder.json", "queue-holder-started.json"] {
            let d = tempfile::tempdir().unwrap();
            let path = d.path().join("q");
            let q = Queue::new(path.clone(), 600, 2);
            let (_held, _) = q.acquire(&entry(1), None).unwrap();
            std::fs::copy(dir.join(name), path.join("slot-0")).unwrap();
            let refused = q.acquire(&entry(600 - 512 + 1), soon());
            assert!(matches!(refused, Err(QueueError::TimedOut)), "{name}");
            q.acquire(&entry(600 - 512), soon()).unwrap();
        }
    }

    fn waiting_names(q: &std::path::Path) -> Vec<String> {
        let mut names = crate::dirs::names_in(&q.join("waiting")).unwrap_or_default();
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
        assert_eq!(crate::dirs::names_in(&elsewhere).unwrap(), [dead]);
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

    /// Class: the pid in a file's name is in use, and the run it names is or is not there. A file that was
    /// written under a lock is judged by the lock, whole or cut short; one 0.2.0 wrote, by the pid alone.
    #[test]
    fn a_file_left_by_a_dead_run_goes_even_when_its_pid_is_in_use() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 1);
        drop(q.acquire(&entry(1), None).unwrap());
        let write = |n: u32, end: &str, content: &str| {
            let name = format!(
                "r{}-{n}-20261210T140311123456789Z.json{end}",
                std::process::id()
            );
            std::fs::write(path.join("waiting").join(&name), content).unwrap();
            name
        };
        let mut new = entry(1);
        new.data.timeout_ms = Some(1000);
        new.data.argv = Some(vec!["SECRET".to_owned()]);
        let line = new.to_line().unwrap();
        let cut = &line[..line.find("SECRET").unwrap() + 6];
        write(1, "", &line);
        write(2, ".tmp", cut);
        let waits = write(3, "", &line);
        let old = write(4, "", &entry(1).to_line().unwrap());
        let lock = std::fs::File::open(path.join("waiting").join(&waits)).unwrap();
        lock.lock().unwrap();

        assert_eq!(snapshot(&path).unwrap().waiters.len(), 2);
        drop(q.acquire(&entry(1), None).unwrap());
        assert_eq!(waiting_names(&path), [waits, old]);
    }

    /// The lock is there for as long as the run waits, for another process to see.
    #[test]
    fn a_run_that_waits_is_seen_and_not_swept() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = Queue::new(path.clone(), 100, 1);
        let _held = q.acquire(&entry(1), None).unwrap();
        let mut waiter = entry(1);
        waiter.data.timeout_ms = Some(1000);
        let seen = std::cell::Cell::new(0);
        let r = q.acquire_unless(&waiter, None, &|| {
            sweep(&path);
            seen.set(snapshot(&path).unwrap().waiters.len());
            true
        });
        assert!(matches!(r, Err(QueueError::Cancelled)));
        assert_eq!(seen.get(), 1);
        assert!(waiting_names(&path).is_empty());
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

        // A released slot is no holder.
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
