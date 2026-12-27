// SPDX-License-Identifier: Apache-2.0
//! The trash: the stages of ended runs, until a process of its own deletes them after the answer.
//!
//! Nothing reads from it and no path in it is given to a run. Two locks keep it, each the one of an open directory, so that no file is made
//! for them: whoever puts a stage in holds the folder above the trash for as long as a look and a rename take, and who empties the trash holds
//! the trash itself.

use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::fs::{File, TryLockError};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{Sweep, clear_acl_at, empty_fd, list_names, open_dir, remove_children, remove_entry};
use super::{names_in, stat_at, step_dir, unfreeze_at};
use crate::data;
use crate::journal::tell;
use crate::policy::Refusal;
use crate::queue::open_queue_dir;

/// The hidden command that empties the trash.
pub(crate) const COMMAND: &str = "empty-trash";
/// The most stages there are in it. Runs side by side make them faster than one process deletes them.
const MOST: usize = 4;
/// How the name of a stage starts that could not be deleted. It is told to whoever runs next, and is no longer in the way.
const STUCK: &str = "stuck-";
/// How long a run waits for another that puts its own in.
const TURN: Duration = Duration::from_millis(250);

/// Moves the directory `name` of `work`, which is open as `run`, into `trash`, which is made when it is not there. `false` when it is still where
/// it was: another directory has its name by now, the trash is full, or anything failed.
pub(super) fn take(trash: &Path, work: &OwnedFd, name: &CStr, run: &OwnedFd) -> bool {
    moved(trash, work, name, run).unwrap_or(false)
}

fn moved(trash: &Path, work: &OwnedFd, name: &CStr, run: &OwnedFd) -> io::Result<bool> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(trash)?;
    let into = open_trash(trash)?;
    let above = File::from(open_dir(trash.parent().ok_or(io::ErrorKind::NotFound)?)?);
    let end = Instant::now() + TURN;
    while !is_locked(&above)? {
        if Instant::now() >= end {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // The workload can have renamed the directory and put another, or a link, in its place.
    let is_ours = { stat_at(work, name) }.is_some_and(|there| {
        let ours = stat_of(run);
        ours.is_some_and(|ours| (ours.st_dev, ours.st_ino) == (there.st_dev, there.st_ino))
    });
    let there = list_names(&into)?;
    if !is_ours || there.iter().filter(|name| !is_stuck(name)).count() >= MOST {
        return Ok(false);
    }
    // SAFETY: valid descriptors and C strings. A rename follows no link at either name.
    let done = unsafe {
        libc::renameat(
            work.as_raw_fd(),
            name.as_ptr(),
            into.as_raw_fd(),
            name.as_ptr(),
        )
    };
    match done {
        0 => Ok(true),
        _ => Err(io::Error::last_os_error()),
    }
}

fn is_stuck(name: &CStr) -> bool {
    name.to_bytes().starts_with(STUCK.as_bytes())
}

/// The trash, when it is the user's alone and no link.
fn open_trash(trash: &Path) -> io::Result<OwnedFd> {
    open_queue_dir(trash).map_err(io::Error::other)
}

/// Whether this took the lock of `dir`, which goes when `dir` is closed.
fn is_locked(dir: &File) -> io::Result<bool> {
    match dir.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn stat_of(fd: &OwnedFd) -> Option<libc::stat> {
    // SAFETY: a valid descriptor; `st` is fully written when the call returns 0.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        (libc::fstat(fd.as_raw_fd(), &mut st) == 0).then_some(st)
    }
}

/// Starts the process that empties the trash of the data directory `data`, when there is something in it, and says on standard error what no process
/// could delete. It is in a session of its own and keeps nothing of this one's open, so nobody waits for it. Never fails: what stays is there for the next run.
pub(crate) fn start_emptying(data: &Path) {
    let trash = data::trash_dir(data);
    let names = names_in(&trash).unwrap_or_default();
    let (stuck, left): (Vec<_>, Vec<_>) = names.iter().partition(|name| name.starts_with(STUCK));
    for name in &stuck {
        let path = trash.join(name);
        tell(format!(
            "what an ended run left at {} could not be deleted: remove it by hand",
            path.display()
        ));
    }
    if stuck.len() >= MOST && !left.is_empty() {
        tell(format!(
            "{} may have more that cannot be deleted, until those are removed",
            trash.display()
        ));
    }
    if left.is_empty() {
        return;
    }
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let mut command = Command::new(program);
    command
        // The name that makes the app's executable the command line.
        .arg0("explosive-sandbox")
        .arg("--data")
        .arg(data)
        .arg(COMMAND)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `setsid` is safe between fork and exec, and it is all that is called there.
    unsafe {
        command.pre_exec(|| match libc::setsid() {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        })
    };
    // It is never waited for: this process ends first, or soon after.
    let _ = command.spawn();
}

/// Closes every descriptor but the first three. A caller of the run can have given it others, and would wait for them.
pub(crate) fn close_inherited() {
    let Ok(open) = std::fs::read_dir("/dev/fd") else {
        return;
    };
    let open = open.filter_map(|fd| fd.ok()?.file_name().to_str()?.parse::<libc::c_int>().ok());
    // Taken whole first: the folder that is read has one too.
    for fd in open.collect::<Vec<_>>() {
        if fd > 2 {
            // SAFETY: called first in a process that opened nothing yet, so no descriptor here is anyone's.
            unsafe { libc::close(fd) };
        }
    }
}

/// Empties the trash of the data directory `data`, giving way to every other process. Refuses a data directory or a trash that others can
/// change.
pub(crate) fn empty_giving_way(data: &Path) -> Result<(), Refusal> {
    data::check_private(data)?;
    // SAFETY: no memory is involved. A failure leaves the priority as it was.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 20) };
    let trash = data::trash_dir(data);
    empty(&trash).map_err(|e| Refusal::unkeyed(format!("{}: {e}", trash.display())))
}

/// Deletes what is in `trash`, one after another, until there is nothing but what cannot be deleted. Returns at once while another process does.
fn empty(trash: &Path) -> io::Result<()> {
    let mut stuck: HashSet<CString> = HashSet::new();
    loop {
        let dir = open_trash(trash)?;
        // It shares the lock of `dir`, which goes when both are closed.
        let lock = File::from(dir.try_clone()?);
        if !is_locked(&lock)? {
            return Ok(());
        }
        let mut names = list_names(&dir)?;
        names.retain(|name| !stuck.contains(name) && !is_stuck(name));
        // Looked at again once the lock was let go: a run that puts one in after this look finds the lock taken, and starts nobody else.
        if names.is_empty() {
            drop((dir, lock));
            let left = list_names(&open_trash(trash)?)?;
            if { left.iter() }.all(|name| stuck.contains(name) || is_stuck(name)) {
                return Ok(());
            }
            continue;
        }
        for name in names {
            remove(&dir, &name);
            if !is_gone(&dir, &name) && !set_aside(&dir, &name) {
                stuck.insert(name);
            }
        }
    }
}

/// Whether the directory `dir` has no entry `name`. One that cannot be looked at is there.
fn is_gone(dir: &OwnedFd, name: &CStr) -> bool {
    stat_at(dir, name).is_none() && io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT)
}

/// Gives the entry `name` of the trash `dir` a name of [`STUCK`]. No more than [`MOST`] have one, so that what cannot be deleted does not fill the
/// disk one run after another: the ones past it stay in the way of the next runs.
fn set_aside(dir: &OwnedFd, name: &CStr) -> bool {
    let is_full = || {
        list_names(dir).map_or(true, |all| {
            all.iter().filter(|n| is_stuck(n)).count() >= MOST
        })
    };
    let Ok(aside) = CString::new([STUCK.as_bytes(), name.to_bytes()].concat()) else {
        return false;
    };
    // SAFETY: valid descriptors and C strings.
    !is_full()
        && unsafe {
            libc::renameat(
                dir.as_raw_fd(),
                name.as_ptr(),
                dir.as_raw_fd(),
                aside.as_ptr(),
            )
        } == 0
}

/// Removes the entry `name` of the trash `dir`, following no link.
fn remove(dir: &OwnedFd, name: &CStr) {
    // Emptied as a run empties its own, so that what is nested too deep is moved up in the stage and not in the trash, where it would count as
    // another stage.
    if let Ok(stage) = step_dir(dir, name, false) {
        let _ = empty_fd(&stage);
    }
    // A native run can leave what only a path unlocks. Its processes were seen to end, and may write only below `work/native/`.
    for sweep in [Sweep::new(dir), Sweep::unlocking(dir)] {
        let (Some(st), Ok(mut sweep)) = (stat_at(dir, name), sweep) else {
            return;
        };
        if sweep.by_path {
            clear_acl_at(dir, name);
            unfreeze_at(dir, name, &st);
            if let Ok(stage) = step_dir(dir, name, false)
                && let Ok(mut inside) = Sweep::unlocking(&stage)
            {
                remove_children(&stage, 0, &mut inside);
                inside.drain();
            }
        }
        remove_entry(dir, name, 0, &mut sweep);
        sweep.drain();
    }
}

#[cfg(test)]
mod tests;
