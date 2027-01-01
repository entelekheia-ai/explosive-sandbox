// SPDX-License-Identifier: Apache-2.0
//! Emptying the containers of launchers that a team signed, which macOS opens to no program of another.
//!
//! macOS asks who answers for the process that opens the container, and that is whoever started it: Claude, a terminal, or anything else
//! that ran this program. So this program is started once more, for the few milliseconds it takes, as a process that answers for itself: it
//! has the team of the launchers, and macOS lets it in without asking. It is done from outside the sandbox because a run can leave its container
//! so that macOS starts no launcher in it.

use std::ffi::CString;
use std::fs::File;
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::launchers::is_team;
use super::{clean_containers, containers_of, lock_path, setup_refusal};
use crate::capture::{capped_reader, collect};
use crate::policy::Refusal;

/// The hidden command that empties them.
pub(crate) const COMMAND: &str = "empty-containers";
/// Said by the process to itself, once it answers for itself.
const AGAIN: &str = "--for-itself";
/// What it writes when all is emptied. A program that ends well and did something else does not say it.
const DONE: &str = "emptied";
/// How long one that was killed has to end. What the system holds does not end, and is not waited for.
const END: Duration = Duration::from_secs(2);
/// How long it has. It takes about 30 ms; the time is not the run's.
pub(super) const BUDGET: Duration = Duration::from_secs(60);

/// This program, or in a debug build the one that the tests signed with the team of their launchers.
fn program() -> std::io::Result<PathBuf> {
    let of_tests = cfg!(debug_assertions)
        .then(|| std::env::var_os("EXPLOSIVE_SANDBOX_TEST_PROGRAM"))
        .flatten();
    match of_tests {
        Some(program) => Ok(program.into()),
        None => std::env::current_exe(),
    }
}

/// Empties the containers of the launchers that `team` signed, in a process that has `lock`, the native lock, for as long as it is at work.
///
/// Errors: `refused` with key `setup` when it did not, with what it said.
pub(super) fn empty(team: &str, lock: &File) -> Result<(), Refusal> {
    let fail = |why: String| {
        setup_refusal(format!(
            "the containers of the native launchers cannot be emptied: {why}"
        ))
    };
    let program = program().map_err(|e| fail(format!("where this program is: {e}")))?;
    let lock = lock
        .try_clone()
        .map_err(|e| fail(format!("the native lock: {e}")))?;
    let mut command = Command::new(program);
    command
        // The name that makes the app's executable the command line.
        .arg0("explosive-sandbox")
        .args([COMMAND, team])
        .env_clear()
        .current_dir("/")
        .stdin(lock);
    wait(&mut command, BUDGET).map_err(fail)
}

/// Runs `command` to its end, for no longer than `budget`. The error is what it wrote on standard error, or why there is none.
fn wait(command: &mut Command, budget: Duration) -> Result<(), String> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("start the process that does it: {e}"))?;
    let said = capped_reader(child.stderr.take().expect("piped"), 4000);
    let word = capped_reader(child.stdout.take().expect("piped"), 100);
    let by = Instant::now() + budget;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return match String::from_utf8_lossy(&collect(&word).0).trim() {
                    DONE => Ok(()),
                    _ => Err(
                        "the process that does it ended and did not say that it was done"
                            .to_owned(),
                    ),
                };
            }
            Ok(Some(status)) => {
                let said = collect(&said).0;
                let said = String::from_utf8_lossy(&said);
                return Err(match said.trim() {
                    "" => format!("the process that does it ended with {status}"),
                    said => said.to_owned(),
                });
            }
            Ok(None) if Instant::now() < by => std::thread::sleep(Duration::from_millis(5)),
            waited => {
                let _ = child.kill();
                let ends_by = Instant::now() + END;
                while matches!(child.try_wait(), Ok(None)) && Instant::now() < ends_by {
                    std::thread::sleep(Duration::from_millis(5));
                }
                return Err(match waited {
                    Err(e) => format!("wait for the process that does it: {e}"),
                    _ => format!(
                        "it was not done within {} s. What was removed stays so: run it again, and if that ends the same, look with `mount` for a volume in one of them",
                        budget.as_secs()
                    ),
                });
            }
        }
    }
}

/// What the hidden command does, for the launchers that `team` signed. `is_again` says that this process already answers for itself.
///
/// Its standard input has to be the native lock, held: nothing is emptied beside a run.
pub(crate) fn run(team: &str, is_again: bool) -> Result<(), Refusal> {
    if !is_team(team) {
        return Err(Refusal::unkeyed("that is no team identifier".to_owned()));
    }
    // SAFETY: descriptor 0 is open for as long as the process is, or the duplication fails.
    let input = unsafe { BorrowedFd::borrow_raw(0) }.try_clone_to_owned();
    if !input.is_ok_and(|fd| is_native_lock(File::from(fd))) {
        return Err(Refusal::unkeyed(
            "this command is for the program itself, which holds the native lock".to_owned(),
        ));
    }
    // The one that waits for it can be killed, and the lock is held here too: it ends by itself then.
    // SAFETY: neither call takes a pointer; the default action of the signal ends the process.
    unsafe {
        libc::signal(libc::SIGALRM, libc::SIG_DFL);
        libc::alarm(BUDGET.as_secs() as libc::c_uint + 5);
    }
    if !is_again {
        answer_for_itself(team);
    }
    // It follows no link: this process may open what the one that started it may not.
    clean_containers(&containers_of(Some(team))?)?;
    println!("{DONE}");
    Ok(())
}

/// Whether `file` is the native lock and holds it, which keeps every run of this program away. It is no proof against who means to run beside it. The lock is of the open file, so one that was handed down can take it again, and any other
/// only while it is free.
fn is_native_lock(file: File) -> bool {
    let Ok(path) = lock_path() else { return false };
    let is_it = file.metadata().is_ok_and(|given| {
        path.symlink_metadata()
            .is_ok_and(|real| (real.dev(), real.ino()) == (given.dev(), given.ino()))
    });
    is_it && file.try_lock().is_ok()
}

/// Starts this program again in the place of this process, which then answers for itself to macOS. When macOS has no such call or refuses it, the
/// process goes on as it is, and the containers tell whether they open.
fn answer_for_itself(team: &str) {
    type Disclaim = unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int;
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let Ok(program) = CString::new(program.as_os_str().as_bytes()) else {
        return;
    };
    let args = ["explosive-sandbox", COMMAND, team, AGAIN]
        .map(|a| CString::new(a).expect("no NUL in a team or a literal"));
    let mut argv: Vec<*mut libc::c_char> = args.iter().map(|a| a.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());
    let environment = [std::ptr::null_mut::<libc::c_char>()];
    // SAFETY: the symbol, when there is one, has the signature above; the attributes are initialised before they are used; every string and
    // both arrays, which end in a null, outlive the calls. `POSIX_SPAWN_SETEXEC` replaces this process, so a return is a failure.
    unsafe {
        let symbol = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"responsibility_spawnattrs_setdisclaim".as_ptr(),
        );
        if symbol.is_null() {
            return;
        }
        let disclaim = std::mem::transmute::<*mut libc::c_void, Disclaim>(symbol);
        let mut attributes: libc::posix_spawnattr_t = std::mem::zeroed();
        if libc::posix_spawnattr_init(&mut attributes) != 0 {
            return;
        }
        let flags = libc::POSIX_SPAWN_SETEXEC as libc::c_short;
        if libc::posix_spawnattr_setflags(&mut attributes, flags) == 0
            && disclaim(&mut attributes, 1) == 0
        {
            libc::posix_spawn(
                std::ptr::null_mut(),
                program.as_ptr(),
                std::ptr::null(),
                &attributes,
                argv.as_ptr(),
                environment.as_ptr(),
            );
        }
        libc::posix_spawnattr_destroy(&mut attributes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Class: the process that empties them fails, says nothing or never ends. The run is refused with what is known.
    #[test]
    fn a_process_that_does_not_do_it_is_told() {
        let sh = |script: &str, budget| wait(Command::new("/bin/sh").args(["-c", script]), budget);
        let long = Duration::from_secs(20);
        sh("echo emptied", long).unwrap();
        assert!(
            sh("echo running 0 tests", long)
                .unwrap_err()
                .contains("did not say")
        );
        assert_eq!(sh("echo why >&2; exit 1", long).unwrap_err(), "why");
        assert!(sh("exit 3", long).unwrap_err().contains("exit status: 3"));
        let started = Instant::now();
        let slow = sh("exec /bin/sleep 30", Duration::from_millis(200)).unwrap_err();
        assert!(slow.contains("not done within"), "{slow}");
        assert!(started.elapsed() < Duration::from_secs(10));
        let none = wait(&mut Command::new("/no/such/program"), long).unwrap_err();
        assert!(none.contains("start the process"), "{none}");
    }

    /// Class: someone else starts the command, with no lock, with another file, or to name a folder.
    #[test]
    fn the_command_empties_nothing_for_who_has_no_lock() {
        assert!(!is_native_lock(tempfile::tempfile().unwrap()));
        assert!(!is_native_lock(File::open("/dev/null").unwrap()));
        for team in ["", "../../../x", "abcde12345", "ABCDE1234", "ABCDE/2345"] {
            assert!(run(team, true).is_err(), "{team}");
        }
    }
}
