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
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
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
/// How long it has. It takes about 30 ms; the time is not the run's.
const BUDGET: Duration = Duration::from_secs(60);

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
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("start the process that does it: {e}"))?;
    let said = capped_reader(child.stderr.take().expect("piped"), 4000);
    let by = Instant::now() + budget;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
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
                let _ = child.wait();
                return Err(match waited {
                    Err(e) => format!("wait for the process that does it: {e}"),
                    _ => format!("it was not done within {} s", budget.as_secs()),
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
    if !is_again {
        answer_for_itself(team);
    }
    let containers = containers_of(Some(team))?;
    for data in &containers {
        check_in_place(Path::new(std::ffi::OsStr::from_bytes(data)))?;
    }
    clean_containers(&containers)
}

/// Whether `file` is the native lock and holds it: the lock is of the open file, so one that was handed down can take it again, and any other
/// only while it is free.
fn is_native_lock(file: File) -> bool {
    let Ok(path) = lock_path() else { return false };
    let is_it = file.metadata().is_ok_and(|given| {
        path.symlink_metadata()
            .is_ok_and(|real| (real.dev(), real.ino()) == (given.dev(), given.ino()))
    });
    is_it && file.try_lock().is_ok()
}

/// Refuses a container that a link leads to. This process may open what the one that started it may not, and is not to empty another folder for it.
fn check_in_place(data: &Path) -> Result<(), Refusal> {
    let home = super::user_home().map(|h| (crate::data::canonical(&h), h));
    let real = home.and_then(|(real, home)| Some(real.join(data.strip_prefix(home).ok()?)));
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_EVTONLY | libc::O_NOFOLLOW_ANY)
        .open(real.as_deref().unwrap_or(data));
    match opened {
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => Err(setup_refusal(format!(
            "{} is reached by a link: remove the link",
            data.display()
        ))),
        // One that is not there, or that a run locked, is for the cleaning to tell.
        _ => Ok(()),
    }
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
        sh("exit 0", long).unwrap();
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

    /// Class: a link in the place of a container leads to a folder that is not one.
    #[test]
    fn a_container_that_a_link_leads_to_is_not_emptied() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("real/Data")).unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("linked")).unwrap();
        check_in_place(&root.join("real/Data")).unwrap();
        check_in_place(&root.join("none/Data")).unwrap();
        assert!(check_in_place(&root.join("linked/Data")).is_err());
    }
}
