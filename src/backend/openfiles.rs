// SPDX-License-Identifier: Apache-2.0
//! The files the container's VM process holds open under a run's clone.
//!
//! A guest can open a file in `/work`, unlink it and keep writing: no name is left for the directory
//! walk, but the host process that serves the share (`com.apple.Virtualization.VirtualMachine`, run
//! by the user) keeps the file open under the clone's path with its growing allocation, and the space
//! returns only when the container stops. This module finds that process and sums those files through
//! `libproc`, so the ceiling does not rest on anything the guest reports.

use std::collections::HashSet;
use std::ffi::CStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Basename of the executable that serves a container's share, in the user's session.
const VM_EXECUTABLE: &str = "com.apple.Virtualization.VirtualMachine";

/// How long a VM process whose descriptors cannot be listed gets to turn out to be exiting.
const EXIT_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// How long a VM process gets to be gone after its SIGKILL.
const KILL_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// `PROC_PIDFDVNODEPATHINFO` of `<sys/proc_info.h>`.
const PROC_PIDFDVNODEPATHINFO: libc::c_int = 2;
/// `MAXPATHLEN`.
const PATH_LEN: usize = 1024;

/// The shortest path the kernel may have cut. `vip_path` holds at most `PATH_LEN` bytes, and a longer
/// path comes back as its tail, which no longer starts with the clone. Any reported path this long is
/// counted as if it lay under the clone: a VM's own files never sit this deep, and a guest that nests
/// an open, unlinked file past the limit must not escape the ceiling.
const MAYBE_TRUNCATED: usize = PATH_LEN - 256;

/// `struct proc_fileinfo` of `<sys/proc_info.h>`; the `libc` crate does not declare it.
#[repr(C)]
#[derive(Clone, Copy)]
struct ProcFileInfo {
    fi_openflags: u32,
    fi_status: u32,
    fi_offset: i64,
    fi_type: i32,
    fi_guardflags: u32,
}

/// `struct vnode_fdinfowithpath` of `<sys/proc_info.h>`; the `libc` crate does not declare it.
#[repr(C)]
#[derive(Clone, Copy)]
struct VnodeFdInfoWithPath {
    pfi: ProcFileInfo,
    pvip: libc::vnode_info_path,
}

/// Why the VM's files could not be listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcError {
    /// The process is gone (or is no longer the VM process).
    Gone,
    /// `libproc` refused or returned something unusable.
    Failed(String),
}

/// A vnode descriptor of the VM process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    /// `vst_dev` of the file.
    pub dev: u32,
    /// `vst_ino` of the file.
    pub ino: u64,
    /// Whether the descriptor is a regular file (directories and devices are not counted).
    pub regular: bool,
    /// Allocated 512-byte blocks (`vst_blocks`), never the apparent size.
    pub blocks: i64,
    /// The path the kernel reports for the vnode.
    pub path: PathBuf,
}

/// The allocated bytes of the regular files in `files` that lie under `clone` and whose
/// `(dev, ino)` is not in `seen`, each inode once.
///
/// `seen` is the walk's inode set: a file both walked and held open is counted by the walk only.
/// Paths are compared by components, so `<clone>-other/x` is not under `<clone>`. A path of
/// [`MAYBE_TRUNCATED`] bytes or more counts whatever it starts with.
pub fn unseen_bytes(files: &[OpenFile], clone: &Path, seen: &HashSet<(u32, u64)>) -> u64 {
    let mut counted: HashSet<(u32, u64)> = HashSet::new();
    let mut bytes = 0u64;
    for f in files {
        let truncated = f.path.as_os_str().len() >= MAYBE_TRUNCATED;
        if !f.regular || f.path == clone || !(truncated || f.path.starts_with(clone)) {
            continue;
        }
        let key = (f.dev, f.ino);
        if seen.contains(&key) || !counted.insert(key) {
            continue;
        }
        bytes = bytes.saturating_add((f.blocks.max(0) as u64).saturating_mul(512));
    }
    bytes
}

/// The run's VM process: the one this user's `com.apple.Virtualization.VirtualMachine` that holds a
/// descriptor on the clone directory.
#[derive(Debug, Clone)]
pub struct VmProcess {
    pid: libc::c_int,
    clone: PathBuf,
}

impl VmProcess {
    /// The process `pid`, taken for the VM of `clone` without looking.
    #[cfg(test)]
    pub fn of_pid(pid: libc::c_int, clone: &Path) -> VmProcess {
        VmProcess {
            pid,
            clone: clone.to_owned(),
        }
    }

    /// Identifies the VM process of the container whose share is `clone`.
    ///
    /// The kernel reports canonical paths, so `clone` is canonicalised first. Exactly one process of
    /// this user may match; none (after a short wait for the VM to open the share) or several is an
    /// `Err` naming which, and the caller refuses the run.
    pub fn find(clone: &Path) -> Result<VmProcess, String> {
        let clone =
            std::fs::canonicalize(clone).map_err(|e| format!("canonicalising the clone: {e}"))?;
        let deadline = std::time::Instant::now() + vm_wait();
        loop {
            let hits = serving(std::slice::from_ref(&clone))?;
            match hits[..] {
                [pid] => return Ok(VmProcess { pid, clone }),
                [] if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                [] => {
                    return Err(format!(
                        "no {VM_EXECUTABLE} process of this user holds {}",
                        clone.display()
                    ));
                }
                _ => {
                    return Err(format!(
                        "{} {VM_EXECUTABLE} processes ({hits:?}) hold {}; refusing to guess which is the run's",
                        hits.len(),
                        clone.display()
                    ));
                }
            }
        }
    }

    /// The allocated bytes the VM holds open under the clone that `seen` does not already hold.
    ///
    /// `Err(ProcError::Gone)` when the process is gone or its pid now belongs to another program: it
    /// holds nothing any more, so what a walk of the clone sees is the whole measure.
    /// `Err(ProcError::Failed)` when `libproc` goes on failing for [`EXIT_GRACE`] on a process that is
    /// still there: what it holds is unknown, and the ceiling cannot be checked.
    pub fn open_bytes(&self, seen: &HashSet<(u32, u64)>) -> Result<u64, ProcError> {
        let files = list_or_gone(|| is_own_vm(self.pid), || vnode_fds(self.pid))?;
        Ok(unseen_bytes(&files, &self.clone, seen))
    }

    /// The kernel's count of what the VM process wrote, in bytes (`ri_logical_writes`).
    ///
    /// It says that something was written, never how much space was taken: a reservation of any size
    /// (`fallocate`), or one byte written far past the end of a file, moves it by the file system's
    /// records alone. A reservation can leave it still, and mostly does on a volume whose free space is
    /// contiguous: 17 of 20 did, of 400 MiB each.
    ///
    /// `Err(ProcError::Gone)` when the process is gone or its pid now belongs to another program,
    /// `Err(ProcError::Failed)` when the kernel does not answer for one that is there.
    pub fn written(&self) -> Result<u64, ProcError> {
        if !is_own_vm(self.pid) {
            return Err(ProcError::Gone);
        }
        usage(self.pid).map(|u| u.ri_logical_writes)
    }

    /// The memory the VM process takes, in bytes, as macOS charges it (`ri_phys_footprint`). Errors as [`written`](Self::written).
    pub fn footprint(&self) -> Result<u64, ProcError> {
        if !is_own_vm(self.pid) {
            return Err(ProcError::Gone);
        }
        usage(self.pid).map(|u| u.ri_phys_footprint)
    }
}

/// How long [`VmProcess::find`] waits for the VM to open the share: five seconds.
fn vm_wait() -> std::time::Duration {
    // A test's stand-in for `container` starts no VM, and says how long to look for one, in milliseconds. A shipped
    // build only ever waits its full time.
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("EXPLOSIVE_SANDBOX_TEST_VM_WAIT")
        .ok()
        .and_then(|ms| ms.parse().ok())
    {
        return std::time::Duration::from_millis(ms);
    }
    std::time::Duration::from_secs(5)
}

/// What the kernel counted for `pid`; [`ProcError::Gone`] when there is no such process.
fn usage(pid: libc::c_int) -> Result<libc::rusage_info_v4, ProcError> {
    // SAFETY: an all-zero struct is a valid out-parameter.
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is exactly the struct that `RUSAGE_INFO_V4` names.
    let rc = unsafe {
        libc::proc_pid_rusage(
            pid,
            libc::RUSAGE_INFO_V4,
            (&mut info as *mut libc::rusage_info_v4).cast(),
        )
    };
    if rc == 0 {
        return Ok(info);
    }
    let e = std::io::Error::last_os_error();
    Err(if e.raw_os_error() == Some(libc::ESRCH) {
        ProcError::Gone
    } else {
        ProcError::Failed(format!("proc_pid_rusage of pid {pid}: {e}"))
    })
}

/// The VM processes of this user that serve one of `shares`, which are canonical: each holds a descriptor on that very
/// directory.
fn serving(shares: &[PathBuf]) -> Result<Vec<libc::c_int>, String> {
    let mut pids = list_pids()?;
    pids.retain(|pid| serves(*pid, shares));
    Ok(pids)
}

/// Whether `pid` is one of [`serving`]. One that exits while we look, or that this user cannot inspect, is not.
fn serves(pid: libc::c_int, shares: &[PathBuf]) -> bool {
    is_own_vm(pid)
        && vnode_fds(pid)
            .is_ok_and(|files| files.iter().any(|f| !f.regular && shares.contains(&f.path)))
}

/// Ends the VM process of this user that serves one of `shares`, the places where one run's clone can be, with SIGKILL,
/// and waits for it to be gone.
///
/// `Err` says why there was no signal (no such process or several, or one that was no longer it when looked at again
/// right before), or that the signal failed, or that the process is there [`KILL_WAIT`] after it.
pub fn kill_vm(shares: &[PathBuf]) -> Result<(), String> {
    let shares: Vec<PathBuf> = shares
        .iter()
        .filter_map(|s| std::fs::canonicalize(s).ok())
        .collect();
    let hits = serving(&shares)?;
    let [pid] = hits[..] else {
        return Err(format!(
            "{} VM processes hold the run's directory, and only a single one is ended",
            hits.len()
        ));
    };
    // The pid may have been given to another process since.
    if !serves(pid, &shares) {
        return Err(format!("pid {pid} is no longer the run's VM"));
    }
    // SAFETY: `kill` has no memory effects; `pid` is positive, so it names one process.
    if unsafe { libc::kill(pid, libc::SIGKILL) } != 0 {
        let e = std::io::Error::last_os_error();
        return Err(format!("ending the VM, pid {pid}: {e}"));
    }
    let deadline = std::time::Instant::now() + KILL_WAIT;
    while is_own_vm(pid) {
        if std::time::Instant::now() >= deadline {
            return Err(format!(
                "the VM, pid {pid}, is there {KILL_WAIT:?} after SIGKILL"
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Ok(())
}

/// Whether a VM process of this user holds a file or a folder in `dir`, or `dir` itself: the container that shares it is
/// up. One whose files cannot be listed counts as if it did, and so does a machine whose processes cannot be.
pub fn is_held_by_a_vm(dir: &Path) -> bool {
    // The kernel reports canonical paths. One that is not there any more is held by nobody.
    let Ok(dir) = std::fs::canonicalize(dir) else {
        return false;
    };
    let Ok(pids) = list_pids() else { return true };
    let holds = |pid: libc::c_int| match list_or_gone(|| is_own_vm(pid), || vnode_fds(pid)) {
        Ok(files) => files.iter().any(|f| f.path.starts_with(&dir)),
        Err(e) => e != ProcError::Gone,
    };
    pids.into_iter().any(|pid| is_own_vm(pid) && holds(pid))
}

/// What `list` returns for a process that `alive` says is there, asked again for up to [`EXIT_GRACE`]
/// while it fails. `Err(ProcError::Gone)` as soon as `alive` says no or `list` finds the process gone;
/// the last failure when the grace ran out.
fn list_or_gone(
    alive: impl Fn() -> bool,
    mut list: impl FnMut() -> Result<Vec<OpenFile>, ProcError>,
) -> Result<Vec<OpenFile>, ProcError> {
    let deadline = std::time::Instant::now() + EXIT_GRACE;
    loop {
        if !alive() {
            return Err(ProcError::Gone);
        }
        match list() {
            // A process on its way out has closed its descriptors before its pid is free: that is a VM
            // that is going, not one that hides its files.
            Err(ProcError::Failed(_)) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            done => return done,
        }
    }
}

/// Every pid on the machine.
fn list_pids() -> Result<Vec<libc::c_int>, String> {
    // SAFETY: a null buffer asks for the count only.
    let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if n <= 0 {
        return Err(format!(
            "proc_listallpids: {}",
            std::io::Error::last_os_error()
        ));
    }
    // Room for processes that start between the two calls.
    let mut pids = vec![0 as libc::c_int; n as usize + 64];
    let bytes = (pids.len() * std::mem::size_of::<libc::c_int>()) as libc::c_int;
    // SAFETY: the buffer holds `bytes` bytes.
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    if got <= 0 {
        return Err(format!(
            "proc_listallpids: {}",
            std::io::Error::last_os_error()
        ));
    }
    pids.truncate((got as usize).min(pids.len()));
    pids.retain(|p| *p > 0);
    Ok(pids)
}

/// Whether `pid` is a VM process run by this user: executable basename and uid both match.
fn is_own_vm(pid: libc::c_int) -> bool {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is `path.len()` bytes.
    let n = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    if n <= 0 {
        return false;
    }
    let exe = Path::new(std::ffi::OsStr::new(
        std::str::from_utf8(&path[..n as usize]).unwrap_or(""),
    ));
    if exe.file_name().and_then(|n| n.to_str()) != Some(VM_EXECUTABLE) {
        return false;
    }
    // SAFETY: an all-zero struct is a valid out-parameter.
    let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is exactly one `proc_bsdshortinfo`.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDT_SHORTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdshortinfo).cast(),
            std::mem::size_of::<libc::proc_bsdshortinfo>() as libc::c_int,
        )
    };
    got as usize == std::mem::size_of::<libc::proc_bsdshortinfo>()
        // SAFETY: `getuid` has no preconditions.
        && info.pbsi_uid == unsafe { libc::getuid() }
}

/// Every vnode descriptor of `pid`. A descriptor that closes between the listing and its query is
/// skipped; a process that is gone is [`ProcError::Gone`].
pub fn vnode_fds(pid: libc::c_int) -> Result<Vec<OpenFile>, ProcError> {
    let fail = |what: &str| {
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() == Some(libc::ESRCH) {
            ProcError::Gone
        } else {
            ProcError::Failed(format!("{what} of pid {pid}: {e}"))
        }
    };
    let entry = std::mem::size_of::<libc::proc_fdinfo>();
    let mut fds: Vec<libc::proc_fdinfo> = Vec::new();
    // The table can grow between the size query and the read; ask again with more room.
    for _ in 0..8 {
        // SAFETY: a null buffer asks for the size only.
        let need =
            unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
        if need < 0 {
            return Err(fail("PROC_PIDLISTFDS size"));
        }
        let cap = need as usize / entry + 32;
        fds = vec![
            libc::proc_fdinfo {
                proc_fd: 0,
                proc_fdtype: 0
            };
            cap
        ];
        // SAFETY: the buffer holds `cap` entries.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDLISTFDS,
                0,
                fds.as_mut_ptr().cast(),
                (cap * entry) as libc::c_int,
            )
        };
        if got < 0 {
            return Err(fail("PROC_PIDLISTFDS"));
        }
        // A listing that filled the buffer may be cut short.
        if (got as usize) < cap * entry {
            fds.truncate(got as usize / entry);
            break;
        }
        fds.clear();
    }
    if fds.is_empty() {
        // An empty table is not a process: a live VM holds at least its stdio.
        return Err(ProcError::Failed(format!("pid {pid} lists no descriptors")));
    }
    let mut out = Vec::new();
    for fd in fds {
        if fd.proc_fdtype != libc::PROX_FDTYPE_VNODE as u32 {
            continue;
        }
        // SAFETY: an all-zero struct is a valid out-parameter.
        let mut info: VnodeFdInfoWithPath = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<VnodeFdInfoWithPath>() as libc::c_int;
        // SAFETY: the buffer is exactly one `vnode_fdinfowithpath`.
        let got = unsafe {
            libc::proc_pidfdinfo(
                pid,
                fd.proc_fd,
                PROC_PIDFDVNODEPATHINFO,
                (&mut info as *mut VnodeFdInfoWithPath).cast(),
                size,
            )
        };
        if got != size {
            // Closed since the listing, or the pid went away: the next listing says which.
            continue;
        }
        let st = &info.pvip.vip_vi.vi_stat;
        // SAFETY: `vip_path` is a NUL-terminated array of `PATH_LEN` bytes inside the live struct.
        let raw = unsafe {
            std::slice::from_raw_parts(info.pvip.vip_path.as_ptr().cast::<u8>(), PATH_LEN)
        };
        let path = CStr::from_bytes_until_nul(raw)
            .map(|c| c.to_bytes())
            .unwrap_or(raw);
        out.push(OpenFile {
            dev: st.vst_dev,
            ino: st.vst_ino,
            regular: u32::from(st.vst_mode) & libc::S_IFMT as u32 == libc::S_IFREG as u32,
            blocks: st.vst_blocks,
            path: PathBuf::from(std::ffi::OsStr::from_bytes(path)),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dev: u32, ino: u64, blocks: i64, path: &str) -> OpenFile {
        OpenFile {
            dev,
            ino,
            regular: true,
            blocks,
            path: PathBuf::from(path),
        }
    }

    /// Layouts of the structs the `libc` crate lacks, against `<sys/proc_info.h>` of the macOS SDK
    /// (`sizeof(struct proc_fileinfo)` 24, `sizeof(struct vnode_info_path)` 1176,
    /// `sizeof(struct vnode_fdinfowithpath)` 1200).
    #[test]
    fn struct_layouts_match_the_sdk_headers() {
        assert_eq!(std::mem::size_of::<ProcFileInfo>(), 24);
        assert_eq!(std::mem::size_of::<libc::vinfo_stat>(), 136);
        assert_eq!(std::mem::size_of::<libc::vnode_info_path>(), 1176);
        assert_eq!(std::mem::size_of::<VnodeFdInfoWithPath>(), 1200);
        assert_eq!(std::mem::size_of::<libc::proc_fdinfo>(), 8);
        assert_eq!(
            std::mem::size_of_val(&unsafe { std::mem::zeroed::<libc::vnode_info_path>() }.vip_path),
            PATH_LEN
        );
    }

    #[test]
    fn only_files_under_the_clone_count() {
        let clone = Path::new("/private/runs/r1/project");
        let files = [
            file(1, 10, 2048, "/private/runs/r1/project/big"),
            file(1, 11, 2048, "/private/runs/r1/project/sub/dir/f"),
            file(1, 12, 9999, "/private/runs/r1/project-other/x"),
            file(1, 13, 9999, "/Users/u/Library/containers/es/rootfs.ext4"),
            file(1, 14, 9999, "/private/runs/r1"),
        ];
        assert_eq!(unseen_bytes(&files, clone, &HashSet::new()), 2 * 2048 * 512);
    }

    #[test]
    fn a_file_the_walk_saw_is_not_counted_again() {
        let clone = Path::new("/c");
        let files = [file(1, 10, 100, "/c/named"), file(1, 11, 100, "/c/gone")];
        let seen = HashSet::from([(1, 10)]);
        assert_eq!(unseen_bytes(&files, clone, &seen), 100 * 512);
        // Same inode on another device is another file.
        let seen = HashSet::from([(2, 10)]);
        assert_eq!(unseen_bytes(&files, clone, &seen), 200 * 512);
    }

    #[test]
    fn two_descriptors_of_one_file_count_once() {
        let clone = Path::new("/c");
        let files = [file(1, 10, 100, "/c/big"), file(1, 10, 100, "/c/big")];
        assert_eq!(unseen_bytes(&files, clone, &HashSet::new()), 100 * 512);
    }

    /// The kernel returns the tail of a path longer than `vip_path`: a file nested deep under the
    /// clone comes back starting with a directory name, not with the clone.
    #[test]
    fn a_path_the_kernel_may_have_cut_counts() {
        let clone = Path::new("/c");
        let tail = format!("/{}/{}", "d".repeat(200), "e".repeat(800));
        let files = [file(1, 10, 100, &tail), file(1, 11, 7, "/elsewhere/vm.img")];
        assert_eq!(unseen_bytes(&files, clone, &HashSet::new()), 100 * 512);
    }

    #[test]
    fn directories_and_negative_blocks_add_nothing() {
        let clone = Path::new("/c");
        let mut dir = file(1, 5, 8, "/c/sub");
        dir.regular = false;
        let files = [dir, file(1, 6, -3, "/c/odd")];
        assert_eq!(unseen_bytes(&files, clone, &HashSet::new()), 0);
    }

    /// Real `libproc`: this test process's own descriptor on a file it just wrote is listed with the
    /// file's allocated size and its canonical path, and survives an unlink.
    #[test]
    fn libproc_lists_an_unlinked_open_file_with_its_allocation() {
        use std::io::Write;
        let d = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(d.path()).unwrap();
        let path = dir.join("held");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&vec![1u8; 4 << 20]).unwrap();
        f.sync_all().unwrap();
        std::fs::remove_file(&path).unwrap();
        let pid = std::process::id() as libc::c_int;
        let files = vnode_fds(pid).unwrap();
        let held = files
            .iter()
            .find(|o| o.path == path)
            .unwrap_or_else(|| panic!("the unlinked file is not listed"));
        assert!(held.regular);
        assert!(held.blocks as u64 * 512 >= 4 << 20, "{held:?}");
        let got = unseen_bytes(&files, &dir, &HashSet::new());
        assert!(got >= 4 << 20, "{got}");
        drop(f);
    }

    /// Real `libproc`: this test process's own count moves when it writes.
    #[test]
    fn the_count_moves_for_a_write() {
        use std::io::Write;
        let pid = std::process::id() as libc::c_int;
        let start = usage(pid).unwrap().ri_logical_writes;
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(&vec![1u8; 4 << 20]).unwrap();
        let written = usage(pid).unwrap().ri_logical_writes;
        assert!(written >= start + (4 << 20), "{start} then {written}");
    }

    #[test]
    fn a_process_that_is_gone_has_no_count() {
        let mut dead = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = dead.id() as libc::c_int;
        dead.wait().unwrap();
        assert_eq!(usage(pid).err(), Some(ProcError::Gone));
        // A live process that is not a VM of this user is not the run's any more.
        let own = VmProcess::of_pid(std::process::id() as libc::c_int, Path::new("/c"));
        assert_eq!(own.written(), Err(ProcError::Gone));
    }

    /// A VM on its way out lists no descriptors for a moment before its pid is free: it is gone, not
    /// hiding its files. One that stays and never lists them is a failure, within the grace.
    #[test]
    fn a_process_that_stops_listing_its_files_gets_a_moment_to_be_gone() {
        let failed = || Err(ProcError::Failed("no descriptors".into()));
        let asked = std::cell::Cell::new(0);
        let got = list_or_gone(
            || asked.get() < 3,
            || {
                asked.set(asked.get() + 1);
                failed()
            },
        );
        assert_eq!(got, Err(ProcError::Gone));

        let started = std::time::Instant::now();
        assert_eq!(list_or_gone(|| true, failed), failed());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    /// This process holds the directory, and is no VM: it gets no signal.
    #[test]
    fn a_directory_that_no_vm_serves_has_nobody_ended() {
        let d = tempfile::tempdir().unwrap();
        let _held = std::fs::File::open(d.path()).unwrap();
        let share = d.path().to_owned();
        for shares in [vec![], vec![share.join("gone")], vec![share]] {
            let e = kill_vm(&shares).unwrap_err();
            assert!(e.starts_with("0 VM processes"), "{e}");
        }
    }

    #[test]
    fn a_pid_that_is_not_a_vm_process_is_not_identified() {
        let d = tempfile::tempdir().unwrap();
        // This test process holds no VM share, and is not a VM executable.
        assert!(!is_own_vm(std::process::id() as libc::c_int));
        let vm = VmProcess {
            pid: std::process::id() as libc::c_int,
            clone: d.path().to_owned(),
        };
        assert_eq!(vm.open_bytes(&HashSet::new()), Err(ProcError::Gone));
    }
}
