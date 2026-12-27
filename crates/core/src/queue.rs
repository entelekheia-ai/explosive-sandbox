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
//! A run at work has what it uses in `usage/<localName>.json`, beside the queue directory, written again every few seconds and removed
//! with its slot. The next run that takes a slot removes what others left there. It is not in the queue directory, where every
//! change tells the app to read the queue again.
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

use crate::admission::{Claim, Machine, Rule, Usage, WaitsFor};
use crate::backend::Used;
use crate::context::{Timestamp, is_local_name, owner_alive};
use crate::dirs::{rename, unlink};
use crate::policy::QueuePolicy;
use crate::spec::BackendId;
use crate::state::{QueueEntry, StoredEntry};

const FIRST_SLEEP: Duration = Duration::from_millis(20);
const MAX_SLEEP: Duration = Duration::from_millis(250);
/// The most read of a slot or a waiting file; a longer one is no entry.
const MAX_ENTRY_BYTES: u64 = 64 * 1024;
const WAITING_DIR: &str = "waiting";
/// The age from which what a run used says nothing of what it uses.
const USAGE_LIFE: Duration = Duration::from_secs(10);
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
    max_concurrent: Option<u32>,
    machine: fn() -> Option<Machine>,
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
    /// Where what its run uses is written.
    usage: PathBuf,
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

    /// Writes what the run uses now, for whoever reads the queue, in place of what it used before. Best effort: without it the run
    /// counts for all that it may take.
    pub fn uses(&self, used: Used) {
        let mib = |bytes: u64| bytes.div_ceil(1 << 20);
        let usage = Usage {
            memory_mib: used.memory.map(mib),
            host_mib: mib(used.host),
            at: Timestamp::now().rfc3339(),
        };
        let _ = self.write_usage(&usage);
    }

    fn write_usage(&self, usage: &Usage) -> Result<(), QueueError> {
        let made = std::fs::DirBuilder::new().mode(0o700).create(&self.usage);
        if let Err(e) = made
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        let dir = open_queue_dir(&self.usage)?;
        let name = &self.entry.data.local_name;
        let temporary = temporary_name(name);
        let file = open(&dir, &temporary, true)?;
        let text = serde_json::to_vec(usage).map_err(std::io::Error::from)?;
        file.write_all_at(&text, 0)?;
        file.set_len(text.len() as u64)?;
        Ok(rename(&dir, &temporary, &json_name(name))?)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(usage) = open_queue_dir(&self.usage) {
            unlink(&usage, &temporary_name(&self.entry.data.local_name));
            unlink(&usage, &json_name(&self.entry.data.local_name));
        }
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
    /// The caller's deadline passed before the run could enter; what it waited for last, when it knew.
    TimedOut(Option<WaitsFor>),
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
            QueueError::TimedOut(_) => write!(f, "timed out waiting for a queue slot"),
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

/// Where the runs at work have what they use, for the queue directory `queue`.
fn usage_dir(queue: &Path) -> PathBuf {
    queue.with_file_name("usage")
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

fn json_name(local_name: &str) -> String {
    format!("{local_name}.json")
}

/// A run's file in the waiting directory; dropping it removes the file.
struct Waiting {
    dir: OwnedFd,
    local_name: String,
    /// Locked from before its content was written.
    file: Locked,
    entry: QueueEntry,
    /// What the file holds: `entry` as a line.
    line: String,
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
            entry: entry.clone(),
            line,
        };
        if !locked {
            return None;
        }
        let line = waiting.line.as_bytes();
        waiting.file.0.write_all_at(line, 0).ok()?;
        let from = CString::new(temporary).ok()?;
        let to = CString::new(json_name(local_name)).ok()?;
        let fd = waiting.dir.as_raw_fd();
        // SAFETY: a valid descriptor and two C strings.
        if unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) } != 0 {
            return None;
        }
        Some(waiting)
    }

    /// Writes that the run waits for `what`, when that is not what the file says. For a caller that holds the queue's mutex, so that no
    /// reader sees a part of it. In place, since the lock that says that the run lives is on this file.
    fn waits_for(&mut self, what: WaitsFor) {
        if self.entry.data.waits_for.replace(what) == Some(what) {
            return;
        }
        if let Ok(line) = self.entry.to_line()
            && rewrite(&self.file.0, self.line.as_bytes(), line.as_bytes()).is_ok()
        {
            self.line = line;
        }
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        unlink(&self.dir, &temporary_name(&self.local_name));
        unlink(&self.dir, &json_name(&self.local_name));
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

/// Removes what runs used, but for those that hold a slot, the names in `held`. A file whose name is not a local name's is never touched.
/// Called with the mutex held, so no run of another name writes meanwhile.
fn sweep_usage(path: &Path, held: &[String]) {
    let (Ok(dir), Ok(names)) = (open_queue_dir(path), crate::dirs::names_in(path)) else {
        return;
    };
    for name in names {
        let of = waiting_owner(&name).filter(|of| is_local_name(of));
        if of.is_some_and(|of| !held.iter().any(|held| held == of)) {
            unlink(&dir, &name);
        }
    }
}

/// What the run of `entry`, a holder of the queue at `queue`, uses; `None` when it did not say so in the ten seconds before `now`.
pub fn usage(queue: &Path, entry: &StoredEntry, now: &Timestamp) -> Option<Usage> {
    // The name is what an entry says of itself, and only a local name is ever a file name here.
    let name = entry.data.get("localName")?.as_str()?;
    let name = is_local_name(name).then(|| json_name(name))?;
    let dir = open_queue_dir(&usage_dir(queue)).ok()?;
    let usage: Usage = serde_json::from_slice(&read_bounded(&dir, &name)?).ok()?;
    let at = Timestamp::parse(&usage.at)?;
    let is_past = at.millis_since(now) == 0;
    let is_recent = Duration::from_millis(now.millis_since(&at)) <= USAGE_LIFE;
    (is_past && is_recent).then(|| Usage {
        at: at.rfc3339(),
        ..usage
    })
}

/// What the holder of a slot can take, given its `entry` and what it uses. One whose content cannot be told takes the whole budget, which
/// blocks it instead of overcommitting it, and one that names no backend counts as a virtual machine and as a native run, since it can be
/// either.
pub fn claim(entry: Option<&StoredEntry>, usage: Option<&Usage>, budget_mib: u64) -> Claim {
    let of = |name: &str| entry.and_then(|e| e.data.get(name));
    let backend = of("backend").and_then(|b| b.as_str());
    Claim {
        ceiling_mib: of("ceilingMiB")
            .and_then(|c| c.as_u64())
            .unwrap_or(budget_mib),
        is_vm: backend != Some(BackendId::MacosNative.as_str()),
        goes_alone: backend.is_none_or(|b| b == BackendId::MacosNative.as_str()),
        host_mib: usage.map(|u| u.host_mib),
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
    /// A queue over `dir` (created, mode 0700, on first acquire) with the budget and the limit of `policy`. `machine` reads the machine, and
    /// is asked at every attempt to enter; while it gives `None` runs go one at a time.
    pub fn new(dir: PathBuf, policy: &QueuePolicy, machine: fn() -> Option<Machine>) -> Queue {
        Queue {
            dir,
            budget_mib: policy.memory_budget_mib,
            max_concurrent: policy.max_concurrent,
            machine,
        }
    }

    /// Blocks until the [`Rule`] lets the run of `entry` in beside those that hold a slot, then returns the slot and the milliseconds spent
    /// waiting. The slot's file then holds `entry` with `heldSince` set.
    ///
    /// Until it returns, the run has a waiting file, mode 0600 in a 0700 directory, that says what it waits for and is removed on
    /// every exit; a waiting file that cannot be written does not refuse the run. An admission also
    /// removes the waiting files of dead processes, what runs that are gone used, and empties every slot that is free.
    ///
    /// A ceiling above the whole budget returns `NeverFits` at once; a passed `deadline` returns
    /// `TimedOut`. A held slot counts as [`claim`] says, whichever version wrote its entry, and also when it is past the limit of
    /// this queue. A slot held by a process that died is free: the kernel dropped its lock. A queue directory that is a
    /// symlink, is not owned by the user, or is open to group or others, and a slot file that is a
    /// symlink, return `Io`, as does an `entry` whose `id` the `ref:` scheme refuses.
    pub fn acquire(
        &self,
        entry: &QueueEntry,
        deadline: Option<Instant>,
    ) -> Result<(Slot, u64), QueueError> {
        self.acquire_unless(entry, None, deadline, &|| false)
    }

    /// [`Queue::acquire`] that also gives up with `Cancelled` when `cancelled()` is true, checked
    /// before every attempt, so a caller that no longer wants the slot never takes it.
    ///
    /// With `first` it takes the lock of that file before the slot, within the same limits, and holds no slot while it waits for it; the
    /// lock is held when this returns a slot, and may be when it fails, until the file is closed. Runs with a `first` go one at a time.
    /// Versions up to 0.2.0 take the two in the other order: while one of theirs holds a slot, this lets go of the lock it needs.
    pub fn acquire_unless(
        &self,
        entry: &QueueEntry,
        first: Option<&File>,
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
        let mut waits_for = first.map(|_| WaitsFor::Native);
        let mut waiter = entry.clone();
        waiter.data.waits_for = waits_for;
        // Removed on every return below, and by `attempt` on admission.
        let mut waiting = Waiting::write(&self.dir, &waiter);
        let start = Instant::now();
        let mut pause = FIRST_SLEEP;
        let mut has_first = false;
        loop {
            if cancelled() {
                return Err(QueueError::Cancelled);
            }
            if let Some(first) = first.filter(|_| !has_first) {
                match first.try_lock() {
                    Ok(()) => (has_first, waits_for) = (true, None),
                    Err(TryLockError::Error(e)) => return Err(e.into()),
                    Err(TryLockError::WouldBlock) => {
                        waits_for = Some(WaitsFor::Native);
                        nap(FIRST_SLEEP, deadline, waits_for)?;
                        continue;
                    }
                }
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
                    false => QueueError::TimedOut(waits_for),
                });
            };
            match self.attempt(dir, mutex, entry, &mut waiting)? {
                Ok(slot) => {
                    sweep(&self.dir);
                    let waited = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                    return Ok((slot, waited));
                }
                Err((not_taken, what)) => {
                    dir = not_taken;
                    waits_for = Some(what);
                }
            }
            if let Some(first) = first.filter(|_| waits_for == Some(WaitsFor::Native)) {
                first.unlock()?;
                has_first = false;
            }
            pause = nap(pause, deadline, waits_for)?;
        }
    }

    /// One attempt under the queue's `mutex`; `dir`, the queue directory, goes to the slot, and is given back with what the run waits for
    /// when it does not enter.
    fn attempt(
        &self,
        dir: OwnedFd,
        mutex: Locked,
        entry: &QueueEntry,
        waiting: &mut Option<Waiting>,
    ) -> Result<Result<Slot, (OwnedFd, WaitsFor)>, QueueError> {
        // Every slot there is, also one past the limit of this queue: a limit can be lowered, and another session can have its own.
        let mut held = Vec::new();
        for name in slot_files(&dir)? {
            let file = match open(&dir, &name, false) {
                // A link holds no run.
                Err(e) if e.raw_os_error() == Some(libc::ELOOP) => continue,
                file => file?,
            };
            match file.try_lock() {
                Ok(()) => drop(Locked(file)),
                Err(TryLockError::WouldBlock) => held.push(read_holder(&dir, &name)),
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        let now = Timestamp::now();
        let claims: Vec<Claim> = held
            .iter()
            .map(|holder| {
                let usage = holder.as_ref().and_then(|h| usage(&self.dir, h, &now));
                claim(holder.as_ref(), usage.as_ref(), self.budget_mib)
            })
            .collect();
        let new = Claim {
            ceiling_mib: entry.data.ceiling_mib,
            is_vm: entry.data.backend != BackendId::MacosNative,
            goes_alone: entry.data.backend == BackendId::MacosNative,
            host_mib: None,
        };
        let rule = Rule {
            budget_mib: self.budget_mib,
            max_concurrent: self.max_concurrent,
            // After what the runs use: what one takes between the two is asked for twice, and the other way it would be given twice.
            machine: (self.machine)(),
        };
        let what = rule.refuses(&claims, &new);
        let mut chosen = None;
        for i in 0..rule.most_at_once() {
            if what.is_some() || chosen.is_some() {
                break;
            }
            let file = open(&dir, &format!("slot-{i}"), true)?;
            match file.try_lock() {
                Ok(()) => chosen = Some(Locked(file)),
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        let Some(file) = chosen else {
            let what = what.unwrap_or(WaitsFor::Slot);
            if let Some(waiting) = waiting {
                waiting.waits_for(what);
            }
            return Ok(Err((dir, what)));
        };
        let mut taken = entry.clone();
        taken.data.held_since = Some(Timestamp::now().rfc3339());
        let line = taken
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
        let usage = usage_dir(&self.dir);
        let name = |h: &StoredEntry| Some(h.data.get("localName")?.as_str()?.to_owned());
        let held: Vec<String> = held.iter().flatten().filter_map(name).collect();
        sweep_usage(&usage, &held);
        // Removed while the mutex is held, so a snapshot never sees one run as holder and waiter.
        drop(waiting.take());
        // Released after the entry is on disk, so a peer never reads it stale.
        drop(mutex);
        Ok(Ok(Slot {
            file,
            dir,
            entry: taken,
            line,
            usage,
        }))
    }
}

/// Sleeps for `pause`, at most until `deadline`, and gives the next pause; past the deadline, `TimedOut` with `waits_for`.
fn nap(
    pause: Duration,
    deadline: Option<Instant>,
    waits_for: Option<WaitsFor>,
) -> Result<Duration, QueueError> {
    let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
    if left.is_some_and(|left| left.is_zero()) {
        return Err(QueueError::TimedOut(waits_for));
    }
    sleep(left.map_or(pause, |left| pause.min(left)));
    Ok((pause * 2).min(MAX_SLEEP))
}

/// The entry in a held slot. The bare number 0.1.2 writes is an entry with that ceiling alone.
fn read_holder(dir: &OwnedFd, name: &str) -> Option<StoredEntry> {
    let bytes = read_bounded(dir, name)?;
    serde_json::from_slice(&bytes).ok().or_else(|| {
        let ceiling: u64 = std::str::from_utf8(&bytes).ok()?.trim().parse().ok()?;
        Some(StoredEntry {
            id: String::new(),
            sets: None,
            data: serde_json::json!({ "ceilingMiB": ceiling }),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::RunContext;
    use crate::spec::BackendId;
    use crate::state::Entry;
    use std::time::Duration;

    /// A machine with room for all that a test starts.
    fn roomy() -> Option<Machine> {
        Some(Machine {
            memory_mib: 65536,
            available_mib: 60000,
            pressure: crate::admission::Pressure::Normal,
            processors: 16,
        })
    }

    /// What two virtual machines count in the budget beside their ceilings.
    const TWO: u64 = 2 * crate::admission::HEADROOM_MIB;

    fn queue(dir: PathBuf, budget_mib: u64, max_concurrent: u32) -> Queue {
        let policy = QueuePolicy {
            memory_budget_mib: budget_mib,
            max_concurrent: Some(max_concurrent),
        };
        Queue::new(dir, &policy, roomy)
    }

    fn entry(ceiling_mib: u64) -> QueueEntry {
        let run = RunContext::mint(Entry::Cli, None, false);
        QueueEntry::waiting(&run, BackendId::AppleContainer, ceiling_mib)
    }

    /// A process suspended while it holds the mutex stops nobody for good, and what waited in vain leaves no lock behind.
    #[test]
    fn a_mutex_never_let_go_of_ends_every_wait_in_time() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = queue(path.clone(), 100, 1);
        drop(q.acquire(&entry(1), None).unwrap());
        let suspended = File::open(path.join(MUTEX)).unwrap();
        suspended.lock().unwrap();
        let at = Instant::now();
        let late = Some(at + Duration::from_millis(200));
        std::thread::scope(|s| {
            // At once, because each takes the five seconds it gives the mutex.
            s.spawn(|| {
                let waited = q.acquire(&entry(1), late);
                assert!(matches!(waited, Err(QueueError::TimedOut(_))));
            });
            s.spawn(|| assert!(matches!(snapshot(&path), Err(QueueError::Busy))));
        });
        assert!(at.elapsed() < Duration::from_secs(8));
        // Who no longer wants the slot does not wait for the mutex either.
        let at = Instant::now();
        let unwanted = || at.elapsed() > Duration::from_millis(400);
        let gone = q.acquire_unless(&entry(1), None, None, &unwanted);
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
        let q = queue(d.path().join("q"), 100, 1);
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
        let q = queue(d.path().join("q"), 100, 1);
        let (_held, _) = q.acquire(&entry(10), None).unwrap();
        let start = Instant::now();
        let r = q.acquire(
            &entry(10),
            Some(Instant::now() + Duration::from_millis(150)),
        );
        assert!(matches!(r, Err(QueueError::TimedOut(_))));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_unparsable_held_slot_counts_as_the_whole_budget() {
        let d = tempfile::tempdir().unwrap();
        let q = queue(d.path().join("q"), 100, 2);
        let (held, _) = q.acquire(&entry(10), None).unwrap();
        // Corrupt the held slot's content: the other slot must now be blocked by the budget.
        std::fs::write(d.path().join("q/slot-0"), "garbage").unwrap();
        let r = q.acquire(&entry(1), Some(Instant::now() + Duration::from_millis(150)));
        assert!(matches!(r, Err(QueueError::TimedOut(_))));
        drop(held);
    }

    #[test]
    fn a_free_queue_acquires_without_waiting() {
        let d = tempfile::tempdir().unwrap();
        let q = queue(d.path().join("q"), 100 + TWO, 2);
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

        let q = queue(d.path().join("q"), 100, 1);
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
        let q = queue(d.path().join("link"), 100, 1);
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
            queue(path.clone(), 1000, 3)
                .acquire(&entry(1), None)
                .unwrap(),
        );
        let stop = std::sync::atomic::AtomicBool::new(false);
        let relaxed = std::sync::atomic::Ordering::Relaxed;
        let (mut read, mut started) = (0, 0);
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    let q = queue(path.clone(), 1000, 3);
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
        let (slot, _) = queue(path.clone(), 100, 1)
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
        let q = queue(path.clone(), 100 + TWO, 2);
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
            let q = queue(path.clone(), 600 + TWO, 2);
            let (_held, _) = q.acquire(&entry(1), None).unwrap();
            std::fs::copy(dir.join(name), path.join("slot-0")).unwrap();
            let refused = q.acquire(&entry(600 - 512 + 1), soon());
            assert!(matches!(refused, Err(QueueError::TimedOut(_))), "{name}");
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
        let q = queue(path.clone(), 100, 1);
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
        let q = queue(path.clone(), 100 + TWO, 2);
        let (_held, _) = q.acquire(&entry(10), None).unwrap();
        let later =
            r#"{"id":"x","data":{"formatVersion":9,"backend":"new","ceilingMiB":60,"more":1}}"#;
        std::fs::write(path.join("slot-0"), later).unwrap();
        assert!(matches!(
            q.acquire(&entry(41), soon()),
            Err(QueueError::TimedOut(_))
        ));
        q.acquire(&entry(40), soon()).unwrap();
    }

    /// An oversize file is not read to its end.
    #[test]
    fn a_slot_that_is_no_entry_counts_as_the_whole_budget() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = queue(path.clone(), 100, 2);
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
                Err(QueueError::TimedOut(_))
            ));
        }
    }

    /// 0.1.2 writes a bare number, and the two versions can share a queue during an update.
    #[test]
    fn a_bare_number_in_a_held_slot_is_its_ceiling() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = queue(path.clone(), 100 + TWO, 2);
        let (_held, _) = q.acquire(&entry(1), None).unwrap();
        std::fs::write(path.join("slot-0"), "60").unwrap();
        assert!(matches!(
            q.acquire(&entry(41), soon()),
            Err(QueueError::TimedOut(_))
        ));
        q.acquire(&entry(40), soon()).unwrap();
    }

    /// The file appears whole, by a rename: a reader of the name never sees part of an entry.
    #[test]
    fn a_waiting_file_replaces_its_name_and_is_not_written_in_place() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = queue(path.clone(), 100, 1);
        let (_held, _) = q.acquire(&entry(100), None).unwrap();
        let e = entry(1);
        let waiting = path.join(WAITING_DIR);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&waiting)
            .unwrap();
        let name = waiting.join(json_name(&e.data.local_name));
        std::fs::write(&name, "before").unwrap();
        let mut before = File::open(&name).unwrap();
        assert!(matches!(
            q.acquire(&e, soon()),
            Err(QueueError::TimedOut(_))
        ));
        let mut text = String::new();
        before.read_to_string(&mut text).unwrap();
        assert_eq!(text, "before");
    }

    #[test]
    fn a_snapshot_waits_for_an_admission_in_progress() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let (_held, _) = queue(path.clone(), 100, 1)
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
        let q = queue(path.clone(), 100, 1);
        let (held, _) = q.acquire(&entry(10), None).unwrap();
        assert!(waiting_names(&path).is_empty(), "admitted");

        let e = entry(10);
        let name = format!("{}.json", e.data.local_name);
        let seen = std::cell::RefCell::new(None);
        let look = || {
            let text = std::fs::read_to_string(path.join("waiting").join(&name)).ok();
            *seen.borrow_mut() = text;
        };
        let r = q.acquire_unless(&e, None, soon(), &|| {
            look();
            false
        });
        assert!(matches!(r, Err(QueueError::TimedOut(_))));
        let text = seen.borrow_mut().take().expect("a waiting file");
        let mut waiter: QueueEntry = serde_json::from_str(&text).unwrap();
        assert_eq!(waiter.data.waits_for.take(), Some(WaitsFor::Slot));
        assert_eq!(waiter, e);
        assert!(waiting_names(&path).is_empty(), "timed out");

        let r = q.acquire_unless(&e, None, None, &|| {
            look();
            true
        });
        assert!(matches!(r, Err(QueueError::Cancelled)));
        assert!(seen.borrow().is_some());
        assert!(waiting_names(&path).is_empty(), "cancelled");
        drop(held);

        let r = q.acquire_unless(&e, None, None, &|| {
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
            queue(path.clone(), 100, 1)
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
        let q = queue(path.clone(), 100, 1);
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
        let q = queue(path.clone(), 100, 1);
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
        let q = queue(path.clone(), 100, 1);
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
        let q = queue(path.clone(), 100, 1);
        let _held = q.acquire(&entry(1), None).unwrap();
        let mut waiter = entry(1);
        waiter.data.timeout_ms = Some(1000);
        let seen = std::cell::Cell::new(0);
        let r = q.acquire_unless(&waiter, None, None, &|| {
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
        let q = queue(path.clone(), 100, 2);
        let holder = entry(100);
        let (held, _) = q.acquire(&holder, None).unwrap();
        let waiter = entry(5);
        let dead = format!("r{}-0-20261210T140311123456789Z.json", dead_pid());

        let seen = std::cell::RefCell::new(None);
        let r = q.acquire_unless(&waiter, None, None, &|| {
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
        let (_held, _) = queue(path.clone(), 100, 1)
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

    fn native_entry() -> QueueEntry {
        let run = RunContext::mint(Entry::Cli, None, false);
        QueueEntry::waiting(&run, BackendId::MacosNative, 10)
    }

    /// The lock of all native runs, as another process has it open.
    fn open_lock(d: &Path) -> File {
        let path = d.join("native.lock");
        let options = || {
            File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
        };
        options().unwrap()
    }

    fn waits_for(q: &Path) -> Option<serde_json::Value> {
        let waiters = snapshot(q).unwrap().waiters;
        waiters.first()?.data.get("waitsFor").cloned()
    }

    #[test]
    fn a_native_run_waits_for_the_lock_with_no_slot_and_within_the_limits_of_the_queue() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = queue(path.clone(), 4096, 1);
        let other = open_lock(d.path());
        other.lock().unwrap();
        let first = open_lock(d.path());
        let late = q.acquire_unless(&native_entry(), Some(&first), soon(), &|| false);
        assert!(matches!(
            late,
            Err(QueueError::TimedOut(Some(WaitsFor::Native)))
        ));
        let asked = std::cell::Cell::new(0);
        let gone = q.acquire_unless(&native_entry(), Some(&first), None, &|| {
            asked.set(asked.get() + 1);
            if asked.get() == 2 {
                assert_eq!(waits_for(&path), Some("native".into()));
                // The only slot is there for a run that does not need the lock.
                drop(q.acquire(&entry(10), soon()).unwrap());
            }
            asked.get() > 3
        });
        assert!(matches!(gone, Err(QueueError::Cancelled)));
        assert!(waiting_names(&path).is_empty());
        other.unlock().unwrap();
        let slot = q.acquire_unless(&native_entry(), Some(&first), soon(), &|| false);
        assert!(slot.is_ok());
        assert!(other.try_lock().is_err(), "the run has the lock");
    }

    /// Versions up to 0.2.0 take a slot and then wait for the lock. Each of the two would have what the other waits for.
    #[test]
    fn a_native_run_lets_go_of_the_lock_that_the_holder_of_a_slot_waits_for() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        for (slots, names_itself) in [(1, true), (4, true), (1, false)] {
            let q = queue(path.clone(), 4096, slots);
            let (older, _) = q.acquire(&native_entry(), None).unwrap();
            if !names_itself {
                // All that 0.1.2 writes.
                std::fs::write(path.join("slot-0"), "512").unwrap();
            }
            let first = open_lock(d.path());
            std::thread::scope(|s| {
                let end = Instant::now() + Duration::from_secs(20);
                let q = &q;
                let first = &first;
                let new = s.spawn(move || {
                    let entered =
                        q.acquire_unless(&native_entry(), Some(first), Some(end), &|| false);
                    entered.unwrap().0
                });
                sleep(Duration::from_millis(100));
                let its = open_lock(d.path());
                // As they ask for it.
                while its.try_lock().is_err() {
                    assert!(Instant::now() < end, "it never let go");
                    sleep(FIRST_SLEEP);
                }
                assert!(!new.is_finished());
                its.unlock().unwrap();
                drop(older);
                let slot = new.join().unwrap();
                assert!(its.try_lock().is_err(), "it has a slot and not the lock");
                drop(slot);
            });
        }
    }

    /// What a run waits for is in its file while it does, and in the error of one that waited too long.
    #[test]
    fn a_run_says_what_it_waits_for() {
        static MACHINE: std::sync::Mutex<Option<Machine>> = std::sync::Mutex::new(None);
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let mut policy = crate::policy::Policy::default().queue;
        let q =
            |policy: &QueuePolicy| Queue::new(path.clone(), policy, || *MACHINE.lock().unwrap());
        let make = |available_mib, pressure| {
            *MACHINE.lock().unwrap() = Some(Machine {
                memory_mib: 24576,
                available_mib,
                pressure,
                processors: 12,
            });
        };
        use crate::admission::Pressure::*;
        make(20000, Normal);
        let (held, _) = q(&policy).acquire(&entry(1024), None).unwrap();
        let expect = |q: Queue, ceiling, what: WaitsFor| {
            let seen = std::cell::Cell::new(None);
            let look = || {
                seen.set(waits_for(&path));
                false
            };
            let end = Some(Instant::now() + Duration::from_millis(100));
            let late = q.acquire_unless(&entry(ceiling), None, end, &look);
            let Err(QueueError::TimedOut(said)) = late else {
                panic!("{what:?}: it entered");
            };
            assert_eq!(said, Some(what));
            assert_eq!(seen.take(), Some(serde_json::to_value(what).unwrap()));
        };
        expect(q(&policy), 3000, WaitsFor::Budget);
        make(3000, Normal);
        expect(q(&policy), 512, WaitsFor::Memory);
        make(20000, Warning);
        expect(q(&policy), 512, WaitsFor::Pressure);
        make(20000, Normal);
        policy.max_concurrent = Some(1);
        expect(q(&policy), 512, WaitsFor::Slot);
        policy.max_concurrent = None;
        let (second, _) = q(&policy).acquire(&entry(512), soon()).unwrap();
        assert!(second.entry.data.waits_for.is_none());
        drop((held, second));
        make(20000, Critical);
        expect(q(&policy), 512, WaitsFor::Pressure);
    }

    /// Under a limit lowered since, or one that another session has.
    #[test]
    fn a_slot_past_the_limit_counts_while_it_is_held() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = queue(path.clone(), 4096, 3);
        let held: Vec<_> = (0..3)
            .map(|_| q.acquire(&entry(10), None).unwrap().0)
            .collect();
        let [first, _, third] = held.try_into().ok().unwrap();
        drop(first);
        let refused = queue(path.clone(), 4096, 1).acquire(&entry(10), soon());
        assert!(matches!(
            refused,
            Err(QueueError::TimedOut(Some(WaitsFor::Slot)))
        ));
        drop(third);
    }

    const MIB: u64 = 1 << 20;

    #[test]
    fn what_a_run_uses_is_read_while_it_is_fresh_and_goes_with_its_slot() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let q = queue(path.clone(), 4096, 2);
        let (slot, _) = q.acquire(&entry(512), None).unwrap();
        let holder = || snapshot(&path).unwrap().holders.remove(0).unwrap();
        let now = || usage(&path, &holder(), &Timestamp::now());
        assert_eq!(now(), None);
        assert!(!usage_dir(&path).exists(), "a reader makes nothing");
        slot.uses(Used {
            memory: Some(5 * MIB),
            host: 200 * MIB,
        });
        slot.uses(Used {
            memory: None,
            host: 300 * MIB,
        });
        let used = now().unwrap();
        assert_eq!((used.memory_mib, used.host_mib), (None, 300));

        let names = || crate::dirs::names_in(&usage_dir(&path)).unwrap();
        let file = usage_dir(&path).join(&names()[0]);
        let at = |second: u32| format!("2026-12-10T14:03:{second:02}Z");
        std::fs::write(&file, format!(r#"{{"hostMiB":7,"at":"{}"}}"#, at(20))).unwrap();
        for (second, is_read) in [(19, false), (20, true), (30, true), (31, false)] {
            let then = Timestamp::parse(&at(second)).unwrap();
            assert_eq!(
                usage(&path, &holder(), &then).is_some(),
                is_read,
                "{second}"
            );
        }
        for text in ["", "{}", r#"{"hostMiB":7,"at":"now"}"#, r#"{"hostMiB":-7}"#] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(now(), None, "{text}");
        }
        // A slot can say any name.
        for name in ["../q/slot-0", "/etc/hosts", "notes"] {
            let mut entry = holder();
            entry.data["localName"] = name.into();
            assert_eq!(usage(&path, &entry, &Timestamp::now()), None);
        }

        // Of a run that is gone, and of nobody.
        let gone = "r1-0-20261210T140311123456789Z";
        for name in [
            format!("{gone}.json"),
            format!("{gone}.json.tmp"),
            "notes".into(),
        ] {
            std::fs::write(usage_dir(&path).join(name), "{}").unwrap();
        }
        let (other, _) = q.acquire(&entry(1), None).unwrap();
        let mut want = vec![json_name(&slot.entry.data.local_name), "notes".to_owned()];
        let mut have = names();
        have.sort();
        want.sort();
        assert_eq!(have, want);
        drop((slot, other));
        assert_eq!(names(), ["notes"]);
    }

    /// The memory a run at work has taken is no longer available, and is not asked for again.
    #[test]
    fn a_run_enters_beside_one_whose_use_is_known() {
        fn machine() -> Option<Machine> {
            roomy().map(|m| Machine {
                memory_mib: 10_000,
                available_mib: 1000 + 640 + 100,
                ..m
            })
        }
        let d = tempfile::tempdir().unwrap();
        let policy = crate::policy::Policy::default().queue;
        let q = Queue::new(d.path().join("q"), &policy, machine);
        let (slot, _) = q.acquire(&entry(512), None).unwrap();
        let short = q.acquire(&entry(512), soon());
        assert!(matches!(
            short,
            Err(QueueError::TimedOut(Some(WaitsFor::Memory)))
        ));
        slot.uses(Used {
            memory: Some(0),
            host: 540 * MIB,
        });
        assert!(q.acquire(&entry(512), soon()).is_ok());
    }

    /// Class: memory that a run takes between the two readings. Read in the other order it would be given twice.
    #[test]
    fn what_the_runs_use_is_read_before_the_machine() {
        static SAMPLE: std::sync::OnceLock<(PathBuf, String)> = std::sync::OnceLock::new();
        fn machine() -> Option<Machine> {
            // Written as the machine is read: the run at work took all of its memory just then, and it is still counted as available.
            if let Some((file, text)) = SAMPLE.get() {
                std::fs::write(file, text).unwrap();
            }
            roomy().map(|m| Machine {
                memory_mib: 10_000,
                available_mib: 1000 + 640 + 100,
                ..m
            })
        }
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("q");
        let policy = crate::policy::Policy::default().queue;
        let q = Queue::new(path.clone(), &policy, machine);
        let (slot, _) = q.acquire(&entry(512), None).unwrap();
        slot.uses(Used {
            memory: None,
            host: 640 * MIB,
        });
        let file = usage_dir(&path).join(json_name(&slot.entry.data.local_name));
        let text = std::fs::read_to_string(&file).unwrap();
        SAMPLE.set((file.clone(), text)).unwrap();
        let second = q.acquire_unless(&entry(512), None, soon(), &|| {
            let _ = std::fs::remove_file(&file);
            false
        });
        assert!(matches!(
            second,
            Err(QueueError::TimedOut(Some(WaitsFor::Memory)))
        ));
    }
}
