// SPDX-License-Identifier: Apache-2.0
//! The process of one run, seen from outside: how it is asked to end the run, and how it is told from another with its pid.

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use libproc::bsd_info::BSDInfo;
use libproc::proc_pid::pidinfo;

use crate::backend::Stop;

/// The signal `stop` sends. The others come from whoever started the run.
pub const STOP_SIGNAL: libc::c_int = libc::SIGUSR1;

const CALLER: u8 = 1;
const USER: u8 = 2;

/// Who asked first, as [`CALLER`] or [`USER`]; 0 while nobody did.
static ASKED: AtomicU8 = AtomicU8::new(0);
/// The parent whose end ends the run; 0 when it does not.
static PARENT: AtomicU32 = AtomicU32::new(0);

extern "C" fn asked_by_signal(signal: libc::c_int) {
    let who = if signal == STOP_SIGNAL { USER } else { CALLER };
    // Nothing else is safe here; the run sees it on its next turn.
    let _ = ASKED.compare_exchange(0, who, Ordering::Relaxed, Ordering::Relaxed);
}

/// From here on a signal that would end this process, and is not ignored, asks it to end its run instead: [`asked`] says so. With `with_parent`, so
/// does the end of the process that started this one. Call it before the run is in the queue, whose entry says that its owner takes
/// the signal.
pub fn take_requests(with_parent: bool) {
    // SAFETY: a zeroed `sigaction` with a handler that only stores to an atomic, which is safe in a signal handler.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = asked_by_signal as *const () as usize;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGTERM, STOP_SIGNAL] {
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
        // Who started this can have asked that these do nothing, as `nohup` does: the run is to outlive its terminal.
        for signal in [libc::SIGINT, libc::SIGHUP] {
            let mut before: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut before);
            if before.sa_sigaction != libc::SIG_IGN {
                libc::sigaction(signal, &action, std::ptr::null_mut());
            }
        }
    }
    if with_parent {
        PARENT.store(std::os::unix::process::parent_id(), Ordering::Relaxed);
    }
}

/// Who asked that the run of this process end, if anyone did.
pub fn asked() -> Option<Stop> {
    let parent = PARENT.load(Ordering::Relaxed);
    match ASKED.load(Ordering::Relaxed) {
        CALLER => Some(Stop::Caller),
        USER => Some(Stop::User),
        // An orphan's parent is launchd, also when it was one from the start.
        _ if parent == 1 || parent != 0 && std::os::unix::process::parent_id() != parent => {
            Some(Stop::CallerGone)
        }
        _ => None,
    }
}

/// When the process `pid` started, as the kernel recorded it then; `None` when there is none, or it is another user's.
pub fn start_of(pid: u32) -> Option<String> {
    let info = pidinfo::<BSDInfo>(i32::try_from(pid).ok()?, 0).ok()?;
    Some(format!(
        "{}.{:06}",
        info.pbi_start_tvsec, info.pbi_start_tvusec
    ))
}

/// Sends [`STOP_SIGNAL`] to `pid`.
pub fn send_stop(pid: u32) -> std::io::Result<()> {
    let pid = libc::pid_t::try_from(pid).map_err(std::io::Error::other)?;
    // SAFETY: no memory is involved.
    match unsafe { libc::kill(pid, STOP_SIGNAL) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_has_one_start_and_another_process_another() {
        let mine = start_of(std::process::id()).unwrap();
        assert_eq!(start_of(std::process::id()), Some(mine.clone()));
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        assert_ne!(start_of(child.id()), Some(mine));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(start_of(child.id()), None);
    }
}
