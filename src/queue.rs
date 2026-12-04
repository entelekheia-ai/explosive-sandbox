// SPDX-License-Identifier: Apache-2.0
//! The on-disk run queue.
//!
//! CLI invocations and the MCP server are separate processes, so the cap on concurrent runs and the
//! global memory budget live on disk: one lock file per slot under a queue directory. There is no
//! daemon, and a slot held by a process that died is released by the kernel with its descriptor.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

const FIRST_SLEEP: Duration = Duration::from_millis(20);
const MAX_SLEEP: Duration = Duration::from_millis(250);

/// The queue: a directory of lock files shared by every process of this user.
pub struct Queue {
    dir: PathBuf,
    budget_mib: u64,
    max_concurrent: u32,
}

/// A held slot, carrying the ceiling it reserved. Dropping it releases the lock.
pub struct Slot {
    _file: File,
    index: u32,
    ceiling_mib: u64,
}

impl Slot {
    /// The slot's index, `0..max_concurrent`.
    pub fn index(&self) -> u32 {
        self.index
    }

    /// The memory ceiling, in MiB, this slot reserves against the budget.
    pub fn ceiling_mib(&self) -> u64 {
        self.ceiling_mib
    }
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
        }
    }
}

impl std::error::Error for QueueError {}

/// Opens (creating, mode 0600) one file of the queue without truncating it.
fn open(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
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

    /// Blocks until a slot is free and the ceilings of all held slots plus `ceiling_mib` fit the
    /// budget, then returns the slot and the milliseconds spent waiting.
    ///
    /// A ceiling above the whole budget returns `NeverFits` at once; a passed `deadline` returns
    /// `TimedOut`. A held slot whose content does not parse counts as the whole budget. A slot held
    /// by a process that died is free: the kernel dropped its lock.
    pub fn acquire(
        &self,
        ceiling_mib: u64,
        deadline: Option<Instant>,
    ) -> Result<(Slot, u64), QueueError> {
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
        let start = Instant::now();
        let mut pause = FIRST_SLEEP;
        loop {
            if let Some(slot) = self.attempt(ceiling_mib)? {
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
    fn attempt(&self, ceiling_mib: u64) -> Result<Option<Slot>, QueueError> {
        let mutex = open(&self.dir.join("queue.lock"))?;
        mutex.lock()?;
        let mut chosen: Option<(u32, File)> = None;
        let mut held_mib: u64 = 0;
        for i in 0..self.max_concurrent {
            let path = self.dir.join(format!("slot-{i}"));
            let file = open(&path)?;
            match file.try_lock() {
                Ok(()) if chosen.is_none() => chosen = Some((i, file)),
                Ok(()) => drop(file),
                Err(TryLockError::WouldBlock) => {
                    held_mib = held_mib.saturating_add(self.held_ceiling(&path));
                }
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        let Some((index, mut file)) = chosen else {
            return Ok(None);
        };
        if held_mib.saturating_add(ceiling_mib) > self.budget_mib {
            return Ok(None);
        }
        file.set_len(0)?;
        file.write_all(ceiling_mib.to_string().as_bytes())?;
        file.flush()?;
        // `mutex` is released on drop, after the ceiling is on disk, so a peer never reads it stale.
        Ok(Some(Slot {
            _file: file,
            index,
            ceiling_mib,
        }))
    }

    /// The ceiling recorded in a held slot; the whole budget when it does not parse, which blocks
    /// the budget instead of overcommitting it.
    fn held_ceiling(&self, path: &Path) -> u64 {
        let mut text = String::new();
        File::open(path)
            .and_then(|mut f| f.read_to_string(&mut text))
            .ok()
            .and_then(|_| text.trim().parse().ok())
            .unwrap_or(self.budget_mib)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn never_fits_returns_at_once() {
        let d = tempfile::tempdir().unwrap();
        let q = Queue::new(d.path().to_path_buf(), 100, 1);
        match q.acquire(101, None) {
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
        let q = Queue::new(d.path().to_path_buf(), 100, 1);
        let (_held, _) = q.acquire(10, None).unwrap();
        let start = Instant::now();
        let r = q.acquire(10, Some(Instant::now() + Duration::from_millis(150)));
        assert!(matches!(r, Err(QueueError::TimedOut)));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn an_unparsable_held_slot_counts_as_the_whole_budget() {
        let d = tempfile::tempdir().unwrap();
        let q = Queue::new(d.path().to_path_buf(), 100, 2);
        let (held, _) = q.acquire(10, None).unwrap();
        // Corrupt the held slot's content: the other slot must now be blocked by the budget.
        std::fs::write(d.path().join("slot-0"), "garbage").unwrap();
        let r = q.acquire(1, Some(Instant::now() + Duration::from_millis(150)));
        assert!(matches!(r, Err(QueueError::TimedOut)));
        drop(held);
    }

    #[test]
    fn a_free_queue_acquires_without_waiting() {
        let d = tempfile::tempdir().unwrap();
        let q = Queue::new(d.path().to_path_buf(), 100, 2);
        let (_a, queued) = q.acquire(60, None).unwrap();
        assert!(queued < 100);
        let (_b, _) = q.acquire(40, None).unwrap();
    }
}
