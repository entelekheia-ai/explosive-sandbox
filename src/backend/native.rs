// SPDX-License-Identifier: Apache-2.0
//! The macos-native backend: the command runs under App Sandbox through a launcher signed for its
//! network profile, in an APFS clone of the project. The memory ceiling is soft — a watcher sums the
//! physical footprint of every process in the launchers' sandbox containers and kills them all past
//! it — and the tree stays `best-effort` and `pids` `none` because the sandbox bounds neither.
//!
//! No process in the launchers' containers ever runs unwatched. Every process whose sandbox container
//! is one of the launchers' belongs to the run, whatever group or parent it has. The containers are per
//! user, so one lock per user serialises native runs, whatever data directory they use: it is taken
//! before the run has a slot in the queue ([`Backend::lock_first`]) and released when the run ends. A run ends only
//! after a bounded sweep and drain; a process that outlives the sweep makes it `interrupted` naming the
//! pid (a `timeout` or an `oom` the host had already seen stands instead, and names no pid). Whatever
//! the verdict, every later native stage sweeps first and is refused while such a survivor runs, so no
//! run starts beside one.
//! Native runs work under their own root, `<data>/work/native/`, which is emptied under that lock
//! before each stage is built, so nothing one run leaves there reaches the next.

use std::ffi::CStr;
use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use libproc::pid_rusage::{RUsageInfoV4, pidrusage};
use libproc::processes::{ProcFilter, pids_by_type};

pub(crate) mod emptying;
pub mod launchers;

use launchers::{Launcher, PROFILES, profile_name};

use super::{Backend, Caller, RunReport, Stop, USED_EVERY, Used};
use crate::capture::{capped_reader, collect};
use crate::data::native_root;
use crate::policy::{Refusal, ResolvedRun};
use crate::spec::{BackendId, NetworkProfile};
use crate::stage::Stage;
use crate::state::Provenance;
use crate::verdict::{
    Cut, Enforced, FilesystemEnforcement, NetworkEnforcement, Observations, RunOutcome, Strength,
    TreeEnforcement,
};

/// The bundle id prefix the launchers' embedded `Info.plist` carries; see `launcher/launcher.c`.
/// How often the watcher samples the group's footprint.
const SAMPLE: Duration = Duration::from_millis(50);
/// How long the sweep before a stage, and at least the sweep after a run, keep killing before the
/// survivors are named: before a stage the run is refused, after a run it is interrupted.
const SWEEP_BUDGET: Duration = Duration::from_secs(10);
/// How long a sweep that found survivors goes on before the call gives up on them. Bounded, so a chain
/// that outlives every pass never keeps the call (and the per-user lock) forever; the next native run
/// sweeps again before its stage and is refused while any survivor remains.
const DRAIN_BUDGET: Duration = Duration::from_secs(10);
/// How long, and over how many passes in a row, a sweep must find nobody before the containers count
/// as empty.
const QUIET: Duration = Duration::from_millis(50);
const QUIET_PASSES: u32 = 3;
/// The per-user lock, relative to the user's home (from `getpwuid`, never `$HOME`).
const LOCK_PATH: &str = "Library/Caches/local.explosive-sandbox.native.lock";
/// The folders that macOS makes in a container's `Data` (seen on macOS 27), made again after each emptying. The links into the user's own
/// folders, which it makes beside them, are not: no launcher needs one, and a run can put another thing under its name.
const SKELETON: [&str; 11] = [
    "Documents",
    "SystemData",
    "tmp",
    "Library",
    "Library/Application Scripts",
    "Library/Application Support",
    "Library/Caches",
    "Library/Images",
    "Library/Logs",
    "Library/Preferences",
    "Library/Saved Application State",
];
/// The `PATH` a sandboxed command sees, and the one `argv[0]` is resolved against.
const SANDBOX_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin";

pub(super) fn setup_refusal(reason: String) -> Refusal {
    Refusal::keyed("setup", reason)
}

/// The native backend, reading its launchers from `<data_dir>/launchers/`.
#[derive(Debug, Clone)]
pub struct NativeBackend {
    data_dir: PathBuf,
}

impl NativeBackend {
    pub fn new(data_dir: PathBuf) -> NativeBackend {
        NativeBackend { data_dir }
    }

    /// The root this backend's stages live under: [`native_root`] of its data directory.
    pub fn work_root(&self) -> PathBuf {
        native_root(&self.data_dir)
    }

    /// [`NativeBackend::stage_under`] the lock, waited for as long as it takes. Asking for a second stage while holding an unrun one
    /// blocks forever.
    #[cfg(all(test, feature = "integration"))]
    pub fn stage(
        &self,
        run_id: &str,
        project: Option<&Path>,
        files: &std::collections::BTreeMap<String, String>,
        cwd: Option<&str>,
        masks: &[String],
    ) -> Result<NativeStage, Refusal> {
        self.stage_under(take_lock(), run_id, project, files, cwd, masks)
    }

    /// Builds the stage of a native run — the only way to get one [`Backend::run`] accepts — under `lock`, the
    /// file of [`Backend::lock_first`], locked. It sweeps the launchers' containers, empties them and the native root,
    /// and only then builds the stage under [`NativeBackend::work_root`] with
    /// [`Stage::create_masked`] (same arguments). The lock stays held until `run` on this stage ends,
    /// or until the returned [`NativeStage`] is dropped unrun.
    ///
    /// Errors: `refused` with key `setup` when the SPI is missing, the home cannot be resolved, a process in the containers
    /// survived the sweep (named, and said to be gone or still running when the bounded drain ended), the native root cannot be made an empty plain
    /// directory, or a container keeps what a run left in it; whatever [`Stage::create_masked`] refuses.
    pub fn stage_under(
        &self,
        lock: File,
        run_id: &str,
        project: Option<&Path>,
        files: &std::collections::BTreeMap<String, String>,
        cwd: Option<&str>,
        masks: &[String],
    ) -> Result<NativeStage, Refusal> {
        static TOKENS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path_of = container_path_fn().ok_or_else(missing_spi)?;
        let ours = Containers::of_user()?;
        // The three are signed together.
        let team = self.check_launcher(NetworkProfile::Offline)?.team;
        clear_before_stage(|| sweep_pass(path_of, &ours), SWEEP_BUDGET)?;
        match &team {
            Some(team) => emptying::empty(team, &lock)?,
            None => clean_containers(&containers_of(None)?)?,
        }
        let root = self.work_root();
        // Under the lock, so nothing else is in the root: whatever the workload made of it (a file, a
        // link, a frozen directory) is replaced by an empty one, or the run is refused naming the fix.
        crate::stage::reset_dir(&root)?;
        let stage = Stage::create_masked(&root, run_id, project, files, cwd, masks)?;
        let token = TOKENS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *held() = Some(Held {
            _lock: lock,
            root: stage.root().to_owned(),
            team,
            token,
        });
        Ok(NativeStage { stage, token })
    }

    fn launcher(&self, p: NetworkProfile) -> PathBuf {
        launchers::of(&self.data_dir).join(profile_name(p))
    }

    fn check_launcher(&self, p: NetworkProfile) -> Result<Launcher, Refusal> {
        let bin = self.launcher(p);
        if !bin.is_file() {
            return Err(setup_refusal(format!(
                "no {} launcher at {}: `setup` has not run",
                profile_name(p),
                bin.display()
            )));
        }
        let launcher = launchers::read_signed(bin, p)?;
        launchers::check_version(&launcher.bin)?;
        Ok(launcher)
    }
}

/// Resolves `argv[0]` to an absolute program path: absolute as given, relative to `cwd` when it
/// contains a slash, else the first executable match on the sandbox `PATH`.
///
/// A path inside `run_root` (the run directory, which the workload controls) is checked without
/// following a symlink on any component, so a project link `tool -> /bin/echo` is refused like a
/// missing program; a path outside it is checked as the host sees it.
fn resolve_program(arg0: &str, cwd: &Path, run_root: &Path) -> Result<PathBuf, Refusal> {
    let candidate = if arg0.starts_with('/') {
        Some(PathBuf::from(arg0))
    } else if arg0.contains('/') {
        Some(cwd.join(arg0))
    } else {
        SANDBOX_PATH
            .split(':')
            .map(|d| Path::new(d).join(arg0))
            .find(|p| is_executable(p, run_root))
    };
    match candidate {
        Some(p) if is_executable(&p, run_root) => Ok(p),
        _ => Err(Refusal::unkeyed(format!(
            "program {arg0:?} not found or not executable (PATH {SANDBOX_PATH})"
        ))),
    }
}

/// Whether `p` is a regular file with an execute bit. Inside `run_root` no symlink is followed.
fn is_executable(p: &Path, run_root: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match lexical(p).strip_prefix(run_root) {
        Ok(rel) => crate::stage::is_executable_nofollow(run_root, rel),
        Err(_) => std::fs::metadata(p)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false),
    }
}

/// `p` with its `.` and `..` components folded away without touching the filesystem.
fn lexical(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// `sandbox_container_path_for_pid(pid_t, char *buf, size_t len)`: returns 0 and fills `buf` with the
/// `Data` path of the App Sandbox container the process runs in, -1 for a process that is not
/// sandboxed. It has no header; it lives in libsystem_sandbox, which libSystem re-exports.
type ContainerPathFn =
    unsafe extern "C" fn(libc::pid_t, *mut libc::c_char, libc::size_t) -> libc::c_int;

/// Finds the SPI, or `None` when this macOS release does not have it.
fn container_path_fn() -> Option<ContainerPathFn> {
    // SAFETY: dlsym on the default handle with a valid C string; a non-null result is the address of
    // a function with the signature above, which is what this SPI has had since it appeared.
    unsafe {
        let sym = libc::dlsym(
            libc::RTLD_DEFAULT,
            c"sandbox_container_path_for_pid".as_ptr(),
        );
        (!sym.is_null()).then(|| std::mem::transmute::<*mut libc::c_void, ContainerPathFn>(sym))
    }
}

/// The user's home directory from the password database: `$HOME` is the caller's to change, and a
/// host started with another `HOME` must still find the user's containers and lock.
pub(crate) fn user_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: getpwuid_r writes only into `pw` and `buf`, both sized as passed; `out` is null or
    // points at `pw`, whose `pw_dir` points into `buf`, which outlives the read below.
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut buf = vec![0 as libc::c_char; 4096];
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        let rc = libc::getpwuid_r(
            libc::getuid(),
            &mut pw,
            buf.as_mut_ptr(),
            buf.len(),
            &mut out,
        );
        if rc != 0 || out.is_null() || pw.pw_dir.is_null() {
            return None;
        }
        let dir = CStr::from_ptr(pw.pw_dir).to_bytes();
        (dir.first() == Some(&b'/')).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(dir)))
    }
}

/// The containers of the native launchers of this user, whoever signed them: a run of another copy of the app is found too.
struct Containers {
    /// `<home>/Library/Containers`, as the SPI spells it.
    all: PathBuf,
}

impl Containers {
    fn of_user() -> Result<Containers, Refusal> {
        let home = user_home().ok_or_else(|| {
            setup_refusal("the user's home directory cannot be resolved".to_owned())
        })?;
        Ok(Containers {
            all: home.join("Library/Containers"),
        })
    }

    /// Whether `data` is the `Data` of one of them: an app whose identifier only starts as ours do is no match.
    fn has(&self, data: &[u8]) -> bool {
        use std::os::unix::ffi::OsStrExt;
        data.strip_prefix(self.all.as_os_str().as_bytes())
            .and_then(|d| d.strip_prefix(b"/"))
            .and_then(|d| d.strip_suffix(b"/Data"))
            .and_then(|id| std::str::from_utf8(id).ok())
            .is_some_and(launchers::is_identifier)
    }
}

/// The `Data` of the three launchers that `team` signed, or of those signed ad hoc.
fn containers_of(team: Option<&str>) -> Result<Vec<Vec<u8>>, Refusal> {
    use std::os::unix::ffi::OsStrExt;
    let all = Containers::of_user()?.all;
    let data = |p| all.join(launchers::identifier(team, p)).join("Data");
    Ok(PROFILES
        .iter()
        .map(|&p| data(p).as_os_str().as_bytes().to_vec())
        .collect())
}

/// Calls `on_match` with every process of this user whose sandbox container is one of `ours`, as soon as it is found.
fn each_container_pid(
    path_of: ContainerPathFn,
    ours: &Containers,
    mut on_match: impl FnMut(libc::pid_t),
) {
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let Ok(pids) = pids_by_type(ProcFilter::ByUID { uid }) else {
        return;
    };
    let mut buf = [0 as libc::c_char; 1024];
    for pid in pids.into_iter().map(|p| p as libc::pid_t) {
        // SAFETY: `buf` is writable for the length passed.
        let rc = unsafe { path_of(pid, buf.as_mut_ptr(), buf.len()) };
        // SAFETY: on success the SPI wrote a NUL-terminated string into `buf`.
        if rc == 0 && ours.has(unsafe { CStr::from_ptr(buf.as_ptr()) }.to_bytes()) {
            on_match(pid);
        }
    }
}

/// Every process of this user in one of `ours`.
fn container_pids(path_of: ContainerPathFn, ours: &Containers) -> Vec<libc::pid_t> {
    let mut pids = Vec::new();
    each_container_pid(path_of, ours, |pid| pids.push(pid));
    pids
}

/// One sweep pass: SIGSTOP each process in our containers the moment it is found — a stopped process
/// cannot fork, so a chain that changes its pid stops where it is seen — then SIGKILL all of them.
/// Returns the pids it found.
fn sweep_pass(path_of: ContainerPathFn, ours: &Containers) -> Vec<libc::pid_t> {
    let mut found = Vec::new();
    each_container_pid(path_of, ours, |pid| {
        // SAFETY: plain syscall; a process that is already gone returns ESRCH, which is fine.
        unsafe { libc::kill(pid, libc::SIGSTOP) };
        found.push(pid);
    });
    for &pid in &found {
        // SAFETY: as above.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    found
}

/// Runs `pass` (which kills what it finds and returns the pids it found) again and again, with no
/// pause between passes, until the containers are seen empty or `budget` has passed with processes
/// still found. Empty means [`QUIET_PASSES`] passes in a row over at least [`QUIET`] found nobody.
/// Returns the pids the last pass found: empty when the containers are empty.
fn sweep_with(mut pass: impl FnMut() -> Vec<libc::pid_t>, budget: Duration) -> Vec<libc::pid_t> {
    let start = Instant::now();
    let mut quiet: Option<(Instant, u32)> = None;
    loop {
        let found = pass();
        if !found.is_empty() {
            quiet = None;
            if start.elapsed() >= budget {
                return found;
            }
            continue;
        }
        // One empty pass is not proof: the pid listed for a chain can fork and exit before it is
        // queried, while its child was born after the list was taken.
        let (since, passes) = quiet.get_or_insert((Instant::now(), 0));
        *passes += 1;
        if *passes >= QUIET_PASSES && since.elapsed() >= QUIET {
            return found;
        }
    }
}

/// What sweeping the launchers' containers left.
#[derive(Debug, PartialEq, Eq)]
enum Cleared {
    /// Nobody was there after the sweep.
    Empty,
    /// These pids outlived the sweep, and the drain after it ended them.
    Gone(Vec<libc::pid_t>),
    /// These pids outlived the sweep, and the drain still found them when its budget ran out.
    Survived(Vec<libc::pid_t>),
}

impl Cleared {
    /// `None` when the containers are empty; otherwise a sentence naming the survivors, `when` saying
    /// at which point of the run they were found.
    fn survivors(&self, when: &str) -> Option<String> {
        match self {
            Cleared::Empty => None,
            Cleared::Gone(pids) => Some(survivors_named(
                when,
                pids,
                "a bounded drain ended them before the run was returned",
            )),
            Cleared::Survived(pids) => Some(survivors_named(
                when,
                pids,
                "they were still running when the bounded drain gave up, so the next native run sweeps them again before its stage and is refused while any remains",
            )),
        }
    }
}

/// Sweeps for `budget`, then — when processes are still found — drains for at most [`DRAIN_BUDGET`].
fn clear(path_of: ContainerPathFn, ours: &Containers, budget: Duration) -> Cleared {
    clear_by(|| sweep_pass(path_of, ours), budget)
}

/// The sweep before every native stage, over `pass`, for `budget` before the drain. A survivor here is what an earlier run left: no
/// stage is built beside it, whether the drain ends it or not.
///
/// Errors: `refused` with key `setup` naming the survivors, unless the containers were empty.
fn clear_before_stage(
    pass: impl FnMut() -> Vec<libc::pid_t>,
    budget: Duration,
) -> Result<(), Refusal> {
    match clear_by(pass, budget).survivors("before the run") {
        Some(who) => Err(setup_refusal(format!("the run is refused: {who}"))),
        None => Ok(()),
    }
}

/// [`clear`] over any pass: what every run uses, [`DRAIN_BUDGET`] included.
fn clear_by(pass: impl FnMut() -> Vec<libc::pid_t>, budget: Duration) -> Cleared {
    clear_with(pass, budget, DRAIN_BUDGET)
}

/// [`clear`] over any pass, with the drain's budget given.
fn clear_with(
    mut pass: impl FnMut() -> Vec<libc::pid_t>,
    budget: Duration,
    drain_budget: Duration,
) -> Cleared {
    let left = sweep_with(&mut pass, budget);
    if left.is_empty() {
        return Cleared::Empty;
    }
    let still = sweep_with(&mut pass, drain_budget);
    if still.is_empty() {
        Cleared::Gone(left)
    } else {
        Cleared::Survived(still)
    }
}

/// The summed physical footprint of `pids`, in bytes.
fn footprint(pids: &[libc::pid_t]) -> u64 {
    pids.iter()
        .filter_map(|&pid| pidrusage::<RUsageInfoV4>(pid).ok())
        .map(|u| u.ri_phys_footprint)
        .sum()
}

/// Removes all that is in the launchers' containers (`ours`) and in their entries of the [`temporary_folders`], following no link and entering no
/// volume that is mounted there, which it unmounts, and makes the folders of a new one ([`SKELETON`]). A tool that
/// ignores `HOME` writes there, and it must not reach the next run. A container that does not exist yet has nothing to empty. Runs under the
/// native lock, after the sweep found the containers empty of processes, so nothing writes there meanwhile — which is what lets every entry be
/// unlocked by path, ACLs included, before it is opened or removed.
///
/// Errors: `refused` with key `setup` naming what is still there afterwards (a system flag, or an entry another user owns), or the container
/// that cannot be opened to tell: a run must never read what an earlier one left.
fn clean_containers(ours: &[Vec<u8>]) -> Result<(), Refusal> {
    use std::os::unix::ffi::OsStrExt;
    // A home can itself be reached by a link, which the opening below would refuse.
    let home = user_home().map(|home| (crate::data::canonical(&home), home));
    let temporary = temporary_folders();
    let mut left = Vec::new();
    for data in ours
        .iter()
        .map(|o| Path::new(std::ffi::OsStr::from_bytes(o)))
    {
        let container = data.parent().expect("it ends in Data");
        let real = home
            .as_ref()
            .and_then(|(real, home)| Some(real.join(container.strip_prefix(home).ok()?)));
        match crate::stage::renew_dir(real.as_deref().unwrap_or(container), "Data", &SKELETON) {
            Ok(None) => {}
            Ok(Some(names)) => left.extend(names.into_iter().map(|name| data.join(name))),
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                return Err(setup_refusal(format!(
                    "{} is reached by a link, which is not followed: remove the link",
                    data.display()
                )));
            }
            Err(_) => left.push(data.to_owned()),
        }
        // Of the folders that all programs share, the launcher's own entry alone.
        let id = container.file_name().and_then(|id| id.to_str());
        let Some(id) = id.filter(|id| launchers::is_identifier(id)) else {
            continue;
        };
        for folder in &temporary {
            match crate::stage::renew_dir(folder, id, &[]) {
                Ok(None) => {}
                Ok(Some(names)) if names.is_empty() => {}
                _ => left.push(folder.join(id)),
            }
        }
    }
    if left.is_empty() {
        return Ok(());
    }
    Err(setup_refusal(format!(
        "what an earlier run left in the launchers' containers cannot be removed: {}; unmount with `umount -f` what `mount` shows there, and remove the rest by hand with `chflags -R nouchg,noschg <path> ; chmod -R -N <path> ; rm -rf <path>`",
        left.iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )))
}

/// The three folders that macOS gives this user for what is temporary: its own, for caches and for temporary files. All programs share them, and a
/// launcher may write in the entry of each that has its identifier for name.
fn temporary_folders() -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    [
        libc::_CS_DARWIN_USER_DIR,
        libc::_CS_DARWIN_USER_CACHE_DIR,
        libc::_CS_DARWIN_USER_TEMP_DIR,
    ]
    .into_iter()
    .filter_map(|which| {
        let mut path = vec![0u8; libc::PATH_MAX as usize];
        // SAFETY: the buffer holds `path.len()` bytes; the answer is its length with the NUL, or 0 for none.
        let len = unsafe { libc::confstr(which, path.as_mut_ptr().cast(), path.len()) };
        path.truncate(len.checked_sub(1)?);
        // `/var` is a link.
        PathBuf::from(std::ffi::OsString::from_vec(path))
            .canonicalize()
            .ok()
    })
    .collect()
}

/// The result of watching a run: how the leader ended, and what the watcher saw.
struct Watched {
    /// How the leader ended; the error when waiting for it failed.
    status: std::io::Result<std::process::ExitStatus>,
    timed_out: bool,
    oom: bool,
    /// Who made the host end the run, when someone did.
    stopped: Option<Stop>,
    /// The largest footprint sampled, in bytes; `None` when the watch ended before its first sample.
    peak: Option<u64>,
}

impl Watched {
    /// The peak in whole MiB, rounded up; `None` when no sample was taken.
    fn peak_mib(&self) -> Option<u64> {
        self.peak.map(|bytes| bytes.div_ceil(1024 * 1024))
    }
}

/// Waits for the leader, sampling the footprint of every process in the launchers' containers; past
/// the ceiling or the timeout it sweeps them on every sample until the leader is gone. A wait that fails
/// ends the watch with what was seen until then; the leader may still run, and the caller ends it.
/// `caller` is told of the start first, and asked on every turn whether the run is to end, which is done as for the timeout.
fn wait_watching(
    child: &mut Child,
    path_of: ContainerPathFn,
    ours: &Containers,
    ceiling: u64,
    timeout: Duration,
    caller: &dyn Caller,
) -> Watched {
    // Read before the call, whose time counts against the timeout and does not extend it.
    let start = Instant::now();
    let mut told = caller.started();
    let mut peak = None;
    let mut say_at = start + USED_EVERY;
    let (mut timed_out, mut oom, mut stopped) = (false, false, None);
    loop {
        if let Some(status) = child.try_wait().transpose() {
            return Watched {
                status,
                timed_out,
                oom,
                stopped,
                peak,
            };
        }
        told = told || caller.started();
        if oom || timed_out || stopped.is_some() {
            sweep_pass(path_of, ours);
        } else {
            let used = footprint(&container_pids(path_of, ours));
            peak = peak.max(Some(used));
            if Instant::now() >= say_at {
                say_at = Instant::now() + USED_EVERY;
                caller.uses(Used {
                    memory: Some(used),
                    host: used,
                });
            }
            if used > ceiling {
                oom = true;
            } else if start.elapsed() >= timeout {
                timed_out = true;
            } else {
                stopped = caller.stop();
            }
            if oom || timed_out || stopped.is_some() {
                sweep_pass(path_of, ours);
            }
        }
        std::thread::sleep(SAMPLE);
    }
}

fn lock_path() -> Result<PathBuf, Refusal> {
    user_home()
        .map(|home| home.join(LOCK_PATH))
        .ok_or_else(|| setup_refusal("the user's home directory cannot be resolved".to_owned()))
}

/// The file at [`LOCK_PATH`] under the user's home, open and not locked: the lock on it serialises native runs, and is held for as long
/// as the file is open. One that another process died holding is free: the kernel dropped it.
///
/// Errors: `refused` with key `setup` when the home or the file cannot be resolved or opened.
fn lock_file() -> Result<File, Refusal> {
    let path = lock_path()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| setup_refusal(format!("create {}: {e}", dir.display())))?;
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|e| setup_refusal(format!("open {}: {e}", path.display())))
}

/// [`lock_file`], locked once no other native run of this user holds it.
#[cfg(all(test, feature = "integration"))]
fn take_lock() -> File {
    let file = lock_file().unwrap();
    file.lock().unwrap();
    file
}

/// The lock a native stage holds between [`NativeBackend::stage_under`] and [`Backend::run`], and the run
/// directory it was taken for. At most one exists per process: the lock is exclusive per user.
struct Held {
    _lock: File,
    root: PathBuf,
    /// Who signed the launchers whose containers were emptied for the run.
    team: Option<String>,
    /// Which [`NativeStage`] took it, so a stage dropped later never releases another's lock.
    token: u64,
}

/// A stage built by [`NativeBackend::stage_under`]. It derefs to its [`Stage`], so `&native_stage` is what
/// [`Backend::run`] takes; dropped before its run, it releases the native lock it holds.
#[derive(Debug)]
pub struct NativeStage {
    stage: Stage,
    token: u64,
}

impl std::ops::Deref for NativeStage {
    type Target = Stage;
    fn deref(&self) -> &Stage {
        &self.stage
    }
}

impl Drop for NativeStage {
    fn drop(&mut self) {
        let mut h = held();
        if h.as_ref().is_some_and(|h| h.token == self.token) {
            *h = None;
        }
    }
}

/// This process's held native lock, if a stage is waiting for its run.
fn held() -> std::sync::MutexGuard<'static, Option<Held>> {
    static HELD: std::sync::Mutex<Option<Held>> = std::sync::Mutex::new(None);
    HELD.lock().unwrap_or_else(|p| p.into_inner())
}

impl Backend for NativeBackend {
    type Stage = Stage;

    fn provenance(&self, stage: &Stage) -> Option<Provenance> {
        stage.provenance()
    }

    fn id(&self) -> BackendId {
        BackendId::MacosNative
    }

    fn probe(&self) -> Result<(), Refusal> {
        container_path_fn().ok_or_else(missing_spi)?;
        self.check_launcher(NetworkProfile::Offline).map(|_| ())
    }

    fn lock_first(&self) -> Result<Option<File>, Refusal> {
        lock_file().map(Some)
    }

    fn enforced(&self, run: &ResolvedRun) -> Enforced {
        Enforced {
            memory: Strength::Soft,
            // App Sandbox does not stop `open` of an app the project ships: LaunchServices starts it
            // outside the sandbox, where it can reach the network and the original project. A second
            // sandbox profile cannot be stacked from inside App Sandbox (EPERM), so the claim stays
            // best-effort until the launcher applies a full profile of its own.
            network: match run.network {
                NetworkProfile::Offline => NetworkEnforcement::BestEffort,
                _ => NetworkEnforcement::Open,
            },
            filesystem: FilesystemEnforcement::BestEffort,
            pids: Strength::None,
            disk: Strength::None,
            tree: TreeEnforcement::BestEffort,
        }
    }

    /// Runs `run` in `stage`, which must come from [`NativeBackend::stage_under`] on this backend and not have
    /// run yet; otherwise `refused`. After the leader ends, the sweep goes on for the run's timeout
    /// again (at least [`SWEEP_BUDGET`]); a process still there by then makes the run `interrupted`
    /// naming it, after a drain of at most [`DRAIN_BUDGET`] with the lock held, unless the host had
    /// already seen the run pass its timeout or its ceiling. The `interruption` says whether the drain
    /// ended it; one it did not end keeps every later native stage refused while it runs. A failed wait
    /// for the leader is an interruption too, after the same sweep.
    fn run(
        &self,
        run: &ResolvedRun,
        stage: &Stage,
        caller: &dyn Caller,
    ) -> Result<RunReport, Refusal> {
        // The lock this stage was built under; every return below releases it.
        let held = {
            let mut h = held();
            if h.as_ref().map(|h| h.root.as_path()) != Some(stage.root())
                || stage.root().parent() != Some(self.work_root().as_path())
            {
                return Err(Refusal::unkeyed(
                    "a native run needs a stage from NativeBackend::stage_under on the same backend, not yet run: only that one was built under the native lock".to_owned(),
                ));
            }
            h.take()
        };
        if let Some(k) = run.env.keys().find(|k| k.starts_with("DYLD_")) {
            return Err(Refusal::unkeyed(format!(
                "env {k} is refused on macos-native: the loader reads it before the sandbox applies"
            )));
        }
        let launcher = self.check_launcher(run.network)?;
        if held.as_ref().map(|h| &h.team) != Some(&launcher.team) {
            return Err(setup_refusal(
                "the native launchers were changed while the run was made ready: run it again"
                    .to_owned(),
            ));
        }
        let path_of = container_path_fn().ok_or_else(missing_spi)?;
        let ours = Containers::of_user()?;
        let cwd = stage.cwd(run.cwd.as_deref());
        let program = resolve_program(&run.argv[0], &cwd, stage.root())?;
        let mut cmd = Command::new(&launcher.bin);
        // App Sandbox resets the working directory and HOME and TMPDIR to the container's, so the
        // launcher takes the three as arguments and sets them after the sandbox applied.
        // The host's pid leads: the launcher refuses to start when its parent is another process, which
        // is how it learns the host died before it could watch it.
        cmd.arg(std::process::id().to_string())
            .arg(&cwd)
            .arg(stage.home())
            .arg(stage.tmp())
            .arg(&program)
            .args(&run.argv[1..])
            .current_dir(&cwd)
            .env_clear()
            .env("PATH", SANDBOX_PATH)
            .env("LANG", "en_US.UTF-8")
            .envs(&run.env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        // The last moment at which nothing has run.
        if let Some(who) = caller.stop() {
            return Err(who.refusal());
        }
        let started = Instant::now();
        let mut child = cmd
            .spawn()
            .map_err(|e| Refusal::unkeyed(format!("could not start the launcher: {e}")))?;
        let cap = run.limits.output_bytes;
        let out = capped_reader(child.stdout.take().expect("piped"), cap);
        let err = capped_reader(child.stderr.take().expect("piped"), cap);
        let ceiling = run.limits.memory_mib.saturating_mul(1024 * 1024);
        let timeout = Duration::from_millis(run.limits.timeout_ms);
        // The command runs from here on: nothing below returns an error.
        let watched = wait_watching(&mut child, path_of, &ours, ceiling, timeout, caller);
        if watched.status.is_err() {
            let _ = child.kill();
        }
        // Whatever the leader started and left running is still in a container, and so is the leader
        // itself when its wait failed and the kill has not ended it yet: the sweep ends both.
        let cleared = clear(path_of, &ours, timeout.max(SWEEP_BUDGET));
        let (stdout, out_cut) = collect(&out);
        let (stderr, err_cut) = collect(&err);
        let duration_ms = started.elapsed().as_millis() as u64;
        if matches!(cleared, Cleared::Survived(_)) {
            stage.unsettle();
        }
        let (changed_files, files_cut) = stage.changed_files(cap);
        Ok(RunReport {
            observations: observations(&watched, &cleared),
            outcome: RunOutcome {
                peak_mib: watched.peak_mib(),
                disk_peak_mib: None,
                duration_ms,
                queued_ms: 0,
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
                cut: Cut::of(out_cut, err_cut, files_cut),
                changed_files,
            },
        })
    }
}

fn missing_spi() -> Refusal {
    setup_refusal(
        "this macOS has no sandbox_container_path_for_pid, which the native backend needs to find every process of a run".to_owned(),
    )
}

fn survivors_named(when: &str, pids: &[libc::pid_t], fate: &str) -> String {
    format!(
        "{} process(es) in the launchers' sandbox containers kept running {when} past the sweep (pids {pids:?}): {fate}",
        pids.len()
    )
}

/// What a run's verdict is decided from, out of how its leader ended and what the sweep left. The backend
/// bounds neither processes nor disk, so those two limits are never hit.
fn observations(watched: &Watched, cleared: &Cleared) -> Observations {
    let status = watched.status.as_ref().ok();
    Observations {
        refused: false,
        timed_out: watched.timed_out,
        oom_killed: watched.oom,
        pid_limit_hit: false,
        disk_limit_hit: false,
        interruption: interruption(watched, cleared),
        outlived: None,
        exit_code: status.and_then(|s| s.code()),
        signal: status.and_then(|s| s.signal()),
    }
}

/// Why the host did not see the run to its end: someone who stopped it, a wait for the leader that failed, or processes that
/// outlived the sweep after it. `None` when the leader was reaped and the sweep left nobody.
fn interruption(watched: &Watched, cleared: &Cleared) -> Option<String> {
    let failed = watched
        .status
        .as_ref()
        .err()
        .map(|e| format!("waiting for the command failed: {e}"));
    let why: Vec<String> = watched
        .stopped
        .map(Stop::interruption)
        .into_iter()
        .chain(failed)
        .chain(cleared.survivors("after the run"))
        .collect();
    (!why.is_empty()).then(|| why.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entitlements_follow_the_profile() {
        let w = Path::new("/w");
        let r = [PathBuf::from("/opt/homebrew")];
        let off = launchers::entitlements(NetworkProfile::Offline, launchers::Reach::Folder(w), &r);
        assert!(off.contains("app-sandbox") && !off.contains("network.client"));
        assert!(off.contains("<string>/opt/homebrew/</string>"));
        assert!(off.contains("<string>/w/</string>"));
        let client =
            launchers::entitlements(NetworkProfile::NetClient, launchers::Reach::Folder(w), &r);
        assert!(client.contains("network.client") && !client.contains("network.server"));
        let server =
            launchers::entitlements(NetworkProfile::NetServer, launchers::Reach::Folder(w), &r);
        assert!(server.contains("network.client") && server.contains("network.server"));
    }

    #[test]
    fn program_resolution() {
        let d = Path::new("/tmp");
        let run = Path::new("/nonexistent-run-root");
        assert_eq!(
            resolve_program("sh", d, run).unwrap(),
            PathBuf::from("/bin/sh")
        );
        assert_eq!(
            resolve_program("/bin/sh", d, run).unwrap(),
            PathBuf::from("/bin/sh")
        );
        assert!(resolve_program("no-such-program-x", d, run).is_err());
    }

    /// Class: the host follows a path the workload controls. A project symlink to a host program, as
    /// the last component or in the middle of the path, is refused as if the program were missing,
    /// whether it is named relative to the cwd or by its absolute path; a real file is accepted.
    #[test]
    fn a_symlink_inside_the_run_directory_is_never_followed_to_a_program() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let cwd = root.join("project");
        std::fs::create_dir_all(cwd.join("sub")).unwrap();
        symlink("/bin/echo", cwd.join("tool")).unwrap();
        symlink("/bin", cwd.join("bindir")).unwrap();
        symlink("/nonexistent", cwd.join("dangling")).unwrap();
        std::fs::write(cwd.join("sub/real"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(cwd.join("sub/real"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        std::fs::write(cwd.join("plain"), "x").unwrap();

        for refused in [
            "./tool",
            "bindir/echo",
            "./dangling",
            "plain",
            "sub/../tool",
            cwd.join("tool").to_str().unwrap(),
        ] {
            let err = resolve_program(refused, &cwd, &root).unwrap_err();
            assert!(
                err.reason.contains("not found or not executable"),
                "{refused}: {err:?}"
            );
        }
        assert_eq!(
            resolve_program("sub/real", &cwd, &root).unwrap(),
            cwd.join("sub/real")
        );
        // Outside the run directory the host's own links are fine: /bin/sh, a Homebrew shim.
        assert!(resolve_program("/bin/sh", &cwd, &root).is_ok());
    }

    /// A chain that every pass still finds — the pass kills it, and it is back — must not keep the run
    /// (and the per-user lock) forever: the drain is bounded, and the sentence names the survivor and
    /// says it was still running. Before the bound, the drain swept for `Duration::MAX`.
    #[test]
    fn a_chain_that_never_ends_is_given_up_within_the_drain_budget() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let cleared = clear_with(
                || vec![4242],
                Duration::from_millis(50),
                Duration::from_millis(100),
            );
            tx.send(cleared).ok();
        });
        let cleared = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the drain returned within its budget");
        assert_eq!(cleared, Cleared::Survived(vec![4242]));
        let who = cleared.survivors("after the run").unwrap();
        assert!(who.contains("4242"), "{who}");
        assert!(who.contains("still running"), "{who}");
    }

    fn ended(raw: i32) -> std::io::Result<std::process::ExitStatus> {
        Ok(std::process::ExitStatus::from_raw(raw))
    }

    /// The verdict of a run that `watched` and `cleared` describe, with what the backend claims.
    fn verdict_of(watched: &Watched, cleared: &Cleared) -> crate::verdict::Verdict {
        let enforced = Enforced {
            memory: Strength::Soft,
            network: NetworkEnforcement::BestEffort,
            filesystem: FilesystemEnforcement::BestEffort,
            pids: Strength::None,
            disk: Strength::None,
            tree: TreeEnforcement::BestEffort,
        };
        let v = crate::verdict::Verdict::finished(
            &observations(watched, cleared),
            BackendId::MacosNative,
            enforced,
            RunOutcome {
                peak_mib: watched.peak_mib(),
                ..RunOutcome::default()
            },
        );
        assert_eq!(v.enforced, Some(enforced));
        v
    }

    /// Whether the drain ended the survivor or not, the run that left it ran: it is `interrupted`
    /// naming the pid, never `refused`, and never `ok` for its leader's exit code. A limit the host saw
    /// first stands.
    #[test]
    fn a_run_that_leaves_a_survivor_is_interrupted_naming_it() {
        use crate::verdict::VerdictKind;
        let mut watched = Watched {
            status: ended(0),
            timed_out: false,
            oom: false,
            stopped: None,
            peak: Some(1),
        };
        assert_eq!(
            verdict_of(&watched, &Cleared::Empty).verdict,
            VerdictKind::Ok
        );
        for cleared in [Cleared::Gone(vec![4242]), Cleared::Survived(vec![4242])] {
            let v = verdict_of(&watched, &cleared);
            assert_eq!(v.verdict, VerdictKind::Interrupted, "{v:?}");
            let why = v.interruption.unwrap();
            assert!(
                why.contains("4242") && why.contains("after the run"),
                "{why}"
            );
            assert!(!why.contains("refused:"), "{why}");
            assert_eq!((v.refusal, v.exit_code), (None, None));
        }
        watched.timed_out = true;
        let v = verdict_of(&watched, &Cleared::Survived(vec![4242]));
        assert_eq!(v.verdict, VerdictKind::Timeout, "{v:?}");
    }

    /// A wait that fails (here the child was reaped behind the host's back) ends the watch with what it
    /// had seen, and the run is `interrupted` with the error.
    #[test]
    fn a_failed_wait_is_an_interruption_not_an_error() {
        let mut child = Command::new("/usr/bin/true").spawn().unwrap();
        // SAFETY: waits for this test's own child; a null status pointer is allowed.
        let got = unsafe { libc::waitpid(child.id() as libc::pid_t, std::ptr::null_mut(), 0) };
        assert_eq!(got, child.id() as libc::pid_t);
        let path_of = container_path_fn().expect("the SPI exists");
        let watched = wait_watching(
            &mut child,
            path_of,
            &Containers::of_user().unwrap(),
            u64::MAX,
            Duration::from_secs(5),
            &|| (),
        );
        assert!(watched.status.is_err());
        let v = verdict_of(&watched, &Cleared::Empty);
        assert_eq!(v.verdict, crate::verdict::VerdictKind::Interrupted, "{v:?}");
        let why = v.interruption.unwrap();
        assert!(why.contains("waiting for the command failed"), "{why}");
        assert_eq!((v.exit_code, v.signal), (None, None));
        assert_eq!(v.peak_mib, None, "no sample was taken");
    }

    /// A limit the host saw, a signal and a measured peak reach the verdict of a run that left nobody.
    #[test]
    fn what_the_watch_saw_reaches_the_verdict() {
        use crate::verdict::VerdictKind;
        let mut watched = Watched {
            status: ended(9),
            timed_out: false,
            oom: false,
            stopped: None,
            peak: Some((3 << 20) + 1),
        };
        let v = verdict_of(&watched, &Cleared::Empty);
        assert_eq!(v.verdict, VerdictKind::ExitNonzero, "{v:?}");
        assert_eq!((v.exit_code, v.signal), (None, Some(9)));
        assert_eq!(v.peak_mib, Some(4));
        watched.oom = true;
        let v = verdict_of(&watched, &Cleared::Empty);
        assert_eq!(v.verdict, VerdictKind::Oom, "{v:?}");
    }

    /// No native stage is built beside a process an earlier run left, even one the drain then ends;
    /// empty containers let it be built.
    #[test]
    fn a_stage_is_refused_beside_what_an_earlier_run_left() {
        assert!(clear_before_stage(Vec::new, Duration::ZERO).is_ok());
        // Found when the sweep's budget is spent, then ended by the drain.
        let mut passes = 0;
        let err = clear_before_stage(
            || {
                passes += 1;
                if passes <= 3 { vec![7] } else { Vec::new() }
            },
            Duration::ZERO,
        )
        .unwrap_err();
        assert_eq!(err.key.as_deref(), Some("setup"));
        assert!(err.reason.contains("before the run"), "{err:?}");
        assert!(err.reason.contains("[7]"), "{err:?}");
    }

    /// The bound every run actually uses: through [`clear_by`], with [`DRAIN_BUDGET`] as it is, a
    /// chain no pass ends is given up within the sweep's budget plus the drain's.
    #[test]
    fn the_drain_every_run_uses_ends_within_its_budget() {
        assert!(
            DRAIN_BUDGET <= Duration::from_secs(60),
            "the drain must be bounded: {DRAIN_BUDGET:?}"
        );
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let cleared = clear_by(
                || {
                    // As a real pass takes time; keeps the test from spinning a core.
                    std::thread::sleep(Duration::from_millis(20));
                    vec![4242]
                },
                Duration::ZERO,
            );
            tx.send(cleared).ok();
        });
        let cleared = rx
            .recv_timeout(DRAIN_BUDGET + Duration::from_secs(5))
            .expect("the drain every run uses returned within DRAIN_BUDGET");
        assert_eq!(cleared, Cleared::Survived(vec![4242]));
    }

    /// The decision that keeps a stage from being built beside a survivor: only containers the sweep
    /// left empty clear the way; a survivor the drain ended still refuses the run that found it.
    #[test]
    fn only_empty_containers_let_a_stage_be_built() {
        assert_eq!(
            clear_with(Vec::new, Duration::ZERO, Duration::ZERO),
            Cleared::Empty
        );
        assert!(Cleared::Empty.survivors("before the run").is_none());

        let mut passes = 0;
        let cleared = clear_with(
            || {
                passes += 1;
                if passes <= 3 { vec![7] } else { Vec::new() }
            },
            Duration::ZERO,
            Duration::from_secs(5),
        );
        assert_eq!(cleared, Cleared::Gone(vec![7]));
        let who = cleared.survivors("before the run").unwrap();
        assert!(who.contains("ended them"), "{who}");
    }

    /// A `Data` as macOS makes it, with its folders and two of its links, and leftovers in `Library/` and `Library/Caches/`.
    fn library_with_leftovers(root: &Path) -> PathBuf {
        use std::os::unix::fs::symlink;
        // As the home is given: with no link on the way.
        let root = root.canonicalize().unwrap();
        let lib = root.join("Data/Library");
        for d in SKELETON {
            std::fs::create_dir_all(root.join("Data").join(d)).unwrap();
        }
        symlink("../../../../Desktop", root.join("Data/Desktop")).unwrap();
        symlink("../../../../Keychains", lib.join("Keychains")).unwrap();
        std::fs::write(lib.join("Caches/cache.db"), "x").unwrap();
        std::fs::create_dir(lib.join("Caches/locked")).unwrap();
        std::fs::write(lib.join("Caches/locked/f"), "x").unwrap();
        std::fs::write(lib.join("note"), "x").unwrap();
        root.join("Data")
    }

    fn sh(cmd: &str) {
        let st = Command::new("/bin/sh").arg("-c").arg(cmd).status().unwrap();
        assert!(st.success(), "{cmd}");
    }

    /// Asserts that `data` has the folders of a new container and nothing else, not even a link.
    fn assert_skeleton(data: &Path) {
        fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    walk(&entry.path(), found);
                }
                found.push(entry.path());
            }
        }
        let mut found = Vec::new();
        walk(data, &mut found);
        found.sort();
        let mut want = SKELETON.map(|d| data.join(d));
        want.sort();
        assert_eq!(found, want);
    }

    /// Class: a name that macOS made in the container, or a folder that is made there again, with another thing under it. A folder in the place of a link, a
    /// link or a file in the place of a folder, and nothing at all; whatever a link leads to is kept.
    #[test]
    fn what_a_run_puts_under_a_name_of_the_container_does_not_stay() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;
        let t = tempfile::tempdir().unwrap();
        let outside = t.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("canary"), "keep").unwrap();
        let data = library_with_leftovers(t.path());
        let lib = data.join("Library");
        std::fs::remove_file(data.join("Desktop")).unwrap();
        std::fs::create_dir(data.join("Desktop")).unwrap();
        std::fs::write(data.join("Desktop/note"), "x").unwrap();
        std::fs::write(data.join(".CFUserTextEncoding"), "x").unwrap();
        std::fs::write(data.join("SystemData/note"), "x").unwrap();
        std::fs::remove_dir(data.join("tmp")).unwrap();
        std::fs::write(data.join("tmp"), "x").unwrap();
        std::fs::remove_dir(data.join("Documents")).unwrap();
        symlink(&outside, data.join("Documents")).unwrap();
        std::fs::remove_dir(lib.join("Logs")).unwrap();
        symlink(&outside, lib.join("Logs")).unwrap();
        // In the form of the container's own links, under a name that says something.
        symlink("../../../../payload", lib.join("payload")).unwrap();
        clean_containers(&[data.as_os_str().as_bytes().to_vec()]).unwrap();
        assert_skeleton(&data);
        assert_eq!(
            std::fs::read_to_string(outside.join("canary")).unwrap(),
            "keep"
        );

        std::fs::remove_dir_all(&lib).unwrap();
        clean_containers(&[data.as_os_str().as_bytes().to_vec()]).unwrap();
        assert_skeleton(&data);
        // One that does not exist is not made.
        let none = t.path().canonicalize().unwrap().join("none/Data");
        clean_containers(&[none.as_os_str().as_bytes().to_vec()]).unwrap();
        assert!(!none.exists());
    }

    /// Class: a run that leaves many files, so that emptying takes the next one's time. 100,000 are gone in a fraction of what the emptying has,
    /// counted as the time of the processor that empties them: what else the machine does is no cost of this.
    #[test]
    fn many_files_do_not_keep_the_next_run() {
        use std::os::unix::ffi::OsStrExt;
        let t = tempfile::tempdir().unwrap();
        let data = library_with_leftovers(t.path());
        for d in 0..100 {
            let d = data.join(format!("tmp/{d}"));
            std::fs::create_dir(&d).unwrap();
            for f in 0..1000 {
                std::fs::File::create(d.join(f.to_string())).unwrap();
            }
        }
        let thread_time = || {
            let mut at = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: the clock fills the struct it is given.
            assert_eq!(
                unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) },
                0
            );
            Duration::new(at.tv_sec as u64, at.tv_nsec as u32)
        };
        let (started, used) = (Instant::now(), thread_time());
        // The emptying is done on this thread alone.
        clean_containers(&[data.as_os_str().as_bytes().to_vec()]).unwrap();
        let used = thread_time() - used;
        println!("emptied in {:?}, {used:?} of it at work", started.elapsed());
        assert!(used < emptying::BUDGET / 2, "{used:?}");
        assert_skeleton(&data);
    }

    /// Class: a container, or its `Data`, that a link leads to, there from the start or put there while the containers are emptied. What it leads to is
    /// kept.
    #[test]
    fn a_link_leads_the_emptying_nowhere() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;
        use std::sync::atomic::Ordering;
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let canary = root.join("outside/Data/canary");
        std::fs::create_dir_all(canary.parent().unwrap()).unwrap();
        std::fs::write(&canary, "keep").unwrap();
        let clean = |data: &Path| clean_containers(&[data.as_os_str().as_bytes().to_vec()]);
        symlink(root.join("outside"), root.join("link")).unwrap();
        let refused = clean(&root.join("link/Data")).unwrap_err();
        assert!(refused.reason.contains("reached by a link"), "{refused:?}");
        std::fs::create_dir(root.join("inner")).unwrap();
        symlink(root.join("outside/Data"), root.join("inner/Data")).unwrap();
        clean(&root.join("inner/Data")).unwrap_err();
        assert!(canary.exists());

        std::fs::create_dir_all(root.join("one/Data")).unwrap();
        let name = |n: &str| std::ffi::CString::new(root.join(n).as_os_str().as_bytes()).unwrap();
        let (one, link) = (name("one"), name("link"));
        let is_over = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                while !is_over.load(Ordering::Relaxed) {
                    // SAFETY: two C strings that outlive the call.
                    unsafe { libc::renamex_np(one.as_ptr(), link.as_ptr(), libc::RENAME_SWAP) };
                }
            });
            for _ in 0..2000 {
                let _ = clean(&root.join("one/Data"));
            }
            is_over.store(true, Ordering::Relaxed);
        });
        assert_eq!(std::fs::read_to_string(&canary).unwrap(), "keep");
        let outside = std::fs::read_dir(root.join("outside/Data")).unwrap();
        assert_eq!(outside.count(), 1, "nothing was made there");
    }

    /// An ACL denying the owner `list` and `search` makes a directory impossible to open, whatever its
    /// mode and flags; on `Library`, on a skeleton directory or on a leftover directory in one, it must
    /// not keep what a run left — nor refuse every later run until someone removes it by hand. Nor may
    /// a mode that denies the owner everything, on `Library` itself.
    #[test]
    fn a_library_that_cannot_be_listed_is_reset_all_the_same() {
        use std::os::unix::ffi::OsStrExt;
        let deny = "/bin/chmod +a 'everyone deny list,search,delete,delete_child'";
        for (case, freeze) in [
            ("Library", format!("{deny} '{{lib}}'")),
            ("Caches", format!("{deny} '{{lib}}/Caches'")),
            ("a leftover", format!("{deny} '{{lib}}/Caches/locked'")),
            (
                "every one",
                format!("{deny} '{{lib}}/Caches/locked' '{{lib}}/Caches' '{{lib}}'"),
            ),
            ("mode 000", "/bin/chmod 000 '{lib}'".to_owned()),
        ] {
            let t = tempfile::tempdir().unwrap();
            let data = library_with_leftovers(t.path());
            let lib = data.join("Library").display().to_string();
            sh(&freeze.replace("{lib}", &lib));
            let cleaned = clean_containers(&[data.as_os_str().as_bytes().to_vec()]);
            // Whatever happened, the tempdir must be removable.
            sh(&format!(
                "/bin/chmod -R -N '{lib}' 2>/dev/null; /bin/chmod -R u+rwx '{lib}'"
            ));
            cleaned.unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert_skeleton(&data);
        }
    }

    /// Class: an entry that stops the calls that read before they write, by an ACL that denies the reading of its attributes and of the ACL itself, set with the
    /// immutable flag in one call, so that neither can be removed first.
    #[test]
    fn an_entry_that_cannot_be_read_is_removed_all_the_same() {
        use std::os::unix::ffi::OsStrExt;
        let deny = "everyone deny read,write,append,execute,delete,readattr,writeattr,readextattr,writeextattr,readsecurity,writesecurity,chown";
        let t = tempfile::tempdir().unwrap();
        let data = library_with_leftovers(t.path());
        let work = t.path().join("work/native");
        let mut left = Vec::new();
        for folder in [
            &data,
            &data.join("tmp/deep"),
            &data.join("Library"),
            &data.join("Library/Caches"),
            &work,
        ] {
            std::fs::create_dir_all(folder.join("closed-folder/in")).unwrap();
            std::fs::write(folder.join("closed-file"), "x").unwrap();
            std::os::unix::fs::symlink(t.path(), folder.join("closed-link")).unwrap();
            for name in ["closed-folder", "closed-file", "closed-link"] {
                let entry = folder.join(name);
                sh(&format!("/bin/chmod -h +a '{deny}' '{}'", entry.display()));
                left.push(entry);
            }
        }
        for entry in &left {
            assert!(entry.symlink_metadata().is_err(), "{entry:?} can be read");
        }
        // The folders that are kept, from the inside out.
        for kept in ["Library/Caches", "Library", "tmp"] {
            sh(&format!(
                "/bin/chmod +a '{deny}' '{}'",
                data.join(kept).display()
            ));
        }
        sh(&format!("/bin/chmod +a '{deny}' '{}'", work.display()));
        let cleaned = clean_containers(&[data.as_os_str().as_bytes().to_vec()]);
        let reset = crate::stage::reset_dir(&work);
        sh(&format!(
            "/bin/chmod -R -N '{}' 2>/dev/null; true",
            t.path().display()
        ));
        cleaned.unwrap();
        reset.unwrap();
        assert_skeleton(&data);
        assert!(crate::stage::names_in(&work).unwrap().is_empty());
    }

    /// Class: an ACL the workload sets denies the owner what a cleanup needs — `list` and `search` on a
    /// directory, `read` and `delete` on a file — so no descriptor-based call can open or undo it.
    /// Wherever it is in what the host empties between native runs — the container's home, `tmp/`,
    /// `Documents/`, a leftover at the top or nested deep in one, a file, the native root — nothing it
    /// guards reaches the next run, and the cleanup does not refuse because of it.
    #[test]
    fn an_acl_the_workload_sets_never_keeps_a_leftover_between_native_runs() {
        use std::os::unix::ffi::OsStrExt;
        let deny_dir = "everyone deny list,search,add_file,add_subdirectory,delete,delete_child";
        let deny_file = "everyone deny read,write,delete";
        for target in [
            "Data",
            "Data/tmp",
            "Data/Documents",
            "Data/stash",
            "Data/tmp/a",
            "Data/tmp/a/b",
            "Data/Documents/f",
        ] {
            let t = tempfile::tempdir().unwrap();
            let data = library_with_leftovers(t.path());
            for d in ["tmp/a/b", "Documents", "stash/deep"] {
                std::fs::create_dir_all(data.join(d)).unwrap();
            }
            for f in [
                "tmp/a/b/f",
                "tmp/x",
                "Documents/f",
                "stash/deep/f",
                "left.txt",
            ] {
                std::fs::write(data.join(f), "x").unwrap();
            }
            let path = t.path().join(target);
            let deny = if path.is_dir() { deny_dir } else { deny_file };
            sh(&format!("/bin/chmod +a '{deny}' '{}'", path.display()));

            let cleaned = clean_containers(&[data.as_os_str().as_bytes().to_vec()]);
            sh(&format!(
                "/bin/chmod -R -N '{0}' 2>/dev/null; /bin/chmod -R u+rwx '{0}'",
                data.display()
            ));
            cleaned.unwrap_or_else(|e| panic!("{target}: {e:?}"));
            assert_skeleton(&data);
        }

        // The native root, which every native stage resets the same way.
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("work/native");
        std::fs::create_dir_all(root.join("r1/project/deep")).unwrap();
        std::fs::write(root.join("r1/project/deep/f"), "x").unwrap();
        for p in ["r1/project/deep", "r1", ""] {
            sh(&format!(
                "/bin/chmod +a '{deny_dir}' '{}'",
                root.join(p).display()
            ));
        }
        let reset = crate::stage::reset_dir(&root);
        sh(&format!(
            "/bin/chmod -R -N '{0}' 2>/dev/null; /bin/chmod -R u+rwx '{0}'",
            root.display()
        ));
        reset.unwrap();
        assert!(crate::stage::names_in(&root).unwrap().is_empty());
    }

    #[test]
    fn probe_without_setup_refuses_naming_setup() {
        let t = tempfile::tempdir().unwrap();
        let err = NativeBackend::new(t.path().to_path_buf())
            .probe()
            .unwrap_err();
        assert_eq!(err.key.as_deref(), Some("setup"));
    }
}

/// The native column of the acceptance table, against launchers built and signed for the test.
/// Needs a C compiler and `codesign`: `cargo test --features integration`.
#[cfg(all(test, feature = "integration"))]
mod acceptance {
    use std::collections::BTreeMap;
    use std::sync::mpsc::channel;

    use super::*;
    use crate::policy::ResolvedLimits;
    use crate::verdict::{Verdict, VerdictKind};

    struct Rig {
        _tmp: tempfile::TempDir,
        backend: NativeBackend,
        work: PathBuf,
    }

    impl Rig {
        /// The `Data` of the container that a run with no network starts in. The host cannot open it when the launchers have a team.
        fn container(&self) -> PathBuf {
            let launcher = self.backend.check_launcher(NetworkProfile::Offline);
            let id =
                launchers::identifier(launcher.unwrap().team.as_deref(), NetworkProfile::Offline);
            Containers::of_user().unwrap().all.join(id).join("Data")
        }
    }

    /// Asks every test here for launchers signed as the app's are, with an exception relative to the home. The rigs are then in this checkout's
    /// `target`, which has to be in the user's home.
    const AS_IN_THE_APP: &str = "ES_LAUNCHERS_AS_IN_THE_APP";

    fn rig() -> Rig {
        let as_in_the_app = std::env::var_os(AS_IN_THE_APP).is_some();
        let tmp = match as_in_the_app {
            true => tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap(),
            false => tempfile::tempdir().unwrap(),
        };
        // Canonical: the sandbox matches exceptions against real paths (/private/var, not /var).
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let built = root.join("built");
        let st = Command::new("sh")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/scripts/build-launchers.sh"
            ))
            .arg(&built)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "building the launchers failed");
        let data = root.join("data");
        let work = native_root(&data);
        let prefixes = [PathBuf::from("/opt/homebrew/")];
        launchers::sign_launchers(&built, &data, &prefixes).unwrap();
        if as_in_the_app {
            let in_home = work.strip_prefix(user_home().unwrap()).unwrap();
            for p in PROFILES {
                let ent = root.join("in-home.entitlements");
                let reach = launchers::Reach::InHome(in_home);
                std::fs::write(&ent, launchers::entitlements(p, reach, &prefixes)).unwrap();
                launchers::sign(&data.join("launchers").join(profile_name(p)), &ent, p).unwrap();
            }
        }
        Rig {
            _tmp: tmp,
            backend: NativeBackend::new(data),
            work,
        }
    }

    /// Class: a launcher that would run its command with no sandbox at all. One whose signature is
    /// valid but carries no `com.apple.security.app-sandbox` entitlement — re-signed by hand, or by a
    /// `setup` that wrote the wrong entitlements — must make `probe` refuse naming `setup`, before any
    /// run can start it.
    #[test]
    fn a_launcher_signed_without_the_sandbox_entitlement_is_refused() {
        let rig = rig();
        rig.backend
            .probe()
            .expect("a launcher signed by setup passes");
        let bin = rig.backend.launcher(NetworkProfile::Offline);
        let ent = rig._tmp.path().join("no-sandbox.entitlements");
        std::fs::write(
            &ent,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>com.apple.security.network.client</key><true/>\n</dict></plist>\n",
        )
        .unwrap();
        let st = Command::new("/usr/bin/codesign")
            .args(["-s", "-", "-f", "--entitlements"])
            .arg(&ent)
            .arg("-i")
            .arg(launchers::identifier(None, NetworkProfile::Offline))
            .arg(&bin)
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "re-signing the launcher failed");
        // The signature itself is valid: only the entitlement check can refuse it.
        let verified = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(&bin)
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(
            verified.success(),
            "the re-signed launcher fails codesign --verify"
        );

        let err = rig.backend.probe().unwrap_err();
        assert_eq!(err.key.as_deref(), Some("setup"), "{err:?}");
        assert!(err.reason.contains("app-sandbox"), "{err:?}");
    }

    fn spec(
        argv: &[&str],
        project: Option<PathBuf>,
        memory_mib: u64,
        timeout_ms: u64,
    ) -> ResolvedRun {
        ResolvedRun {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            project,
            files: BTreeMap::new(),
            cwd: None,
            env: BTreeMap::new(),
            backend: BackendId::MacosNative,
            network: NetworkProfile::Offline,
            image: None,
            limits: ResolvedLimits {
                memory_mib,
                timeout_ms,
                output_bytes: 65536,
                pids: 256,
                cpus: 2,
                disk_mib: 2048,
                disk: crate::spec::DiskMode::Soft,
            },
        }
    }

    fn go(rig: &Rig, run: &ResolvedRun, id: &str) -> Verdict {
        let stage = rig
            .backend
            .stage(
                id,
                run.project.as_deref(),
                &run.files,
                run.cwd.as_deref(),
                &[],
            )
            .unwrap();
        let report = rig.backend.run(run, &stage, &|| ()).unwrap();
        Verdict::finished(
            &report.observations,
            BackendId::MacosNative,
            rig.backend.enforced(run),
            report.outcome,
        )
    }

    /// Called once for a command that started, and never for one refused before the launcher was.
    #[test]
    fn the_start_of_a_command_is_told_once() {
        let rig = rig();
        for (program, times) in [("/bin/echo", 1), ("/no/such/program", 0)] {
            let run = spec(&[program], None, 512, 10_000);
            let stage = rig
                .backend
                .stage("start", None, &run.files, None, &[])
                .unwrap();
            let starts = std::cell::Cell::new(0);
            let ran = rig
                .backend
                .run(&run, &stage, &|| starts.set(starts.get() + 1));
            assert_eq!((ran.is_ok(), starts.get()), (times == 1, times), "{ran:?}");
        }
    }

    fn digest(dir: &Path) -> String {
        let out = Command::new("sh")
            .arg("-c")
            .arg("find . -type f -print0 | sort -z | xargs -0 shasum -a 256")
            .current_dir(dir)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    }

    fn project() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let p = std::fs::canonicalize(t.path()).unwrap().join("project");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("input.txt"), "do not touch").unwrap();
        (t, p)
    }

    #[test]
    fn memory_bomb_is_oom_with_a_soft_ceiling() {
        let rig = rig();
        let (_t, p) = project();
        let before = digest(&p);
        let run = spec(
            &["/usr/bin/awk", "BEGIN{s=\"x\"; while(1){ s=s s } }"],
            Some(p.clone()),
            512,
            60_000,
        );
        let v = go(&rig, &run, "bomb");
        assert_eq!(v.verdict, VerdictKind::Oom, "{v:?}");
        assert_eq!(v.enforced.unwrap().memory, Strength::Soft);
        assert!(v.peak_mib.unwrap() >= 512, "{v:?}");
        assert_eq!(digest(&p), before);
    }

    #[test]
    fn an_infinite_loop_times_out() {
        let rig = rig();
        let (_t, p) = project();
        let before = digest(&p);
        let run = spec(
            &["/bin/sh", "-c", "while :; do :; done"],
            Some(p.clone()),
            512,
            3_000,
        );
        let v = go(&rig, &run, "loop");
        assert_eq!(v.verdict, VerdictKind::Timeout, "{v:?}");
        assert!((3_000..6_000).contains(&v.duration_ms), "{v:?}");
        assert_eq!(digest(&p), before);
    }

    #[test]
    fn curl_offline_fails_without_egress() {
        let rig = rig();
        let (_t, p) = project();
        let run = spec(
            &[
                "/usr/bin/curl",
                "-s",
                "-m",
                "5",
                "-o",
                "/dev/null",
                "https://example.com",
            ],
            Some(p),
            512,
            20_000,
        );
        let v = go(&rig, &run, "curl");
        assert_eq!(v.verdict, VerdictKind::ExitNonzero, "{v:?}");
        // The sandboxed curl is refused, but an app started through LaunchServices would not be.
        let enforced = v.enforced.unwrap();
        assert_eq!(enforced.network, NetworkEnforcement::BestEffort);
        assert_eq!(enforced.filesystem, FilesystemEnforcement::BestEffort);
    }

    #[test]
    fn writes_land_in_the_clone_and_the_original_is_untouched() {
        let rig = rig();
        let (_t, p) = project();
        let before = digest(&p);
        let run = spec(
            &[
                "/bin/sh",
                "-c",
                "echo changed > input.txt; echo new > made.txt; echo done",
            ],
            Some(p.clone()),
            512,
            20_000,
        );
        let v = go(&rig, &run, "write");
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert_eq!(v.stdout.trim(), "done");
        let paths: Vec<_> = v.changed_files.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["input.txt", "made.txt"], "stderr: {}", v.stderr);
        assert_eq!(digest(&p), before);
    }

    #[test]
    fn the_original_path_cannot_be_written_from_inside() {
        let rig = rig();
        let (_t, p) = project();
        let before = digest(&p);
        let target = p.join("input.txt");
        let run = spec(
            &[
                "/bin/sh",
                "-c",
                &format!("echo pwned > '{}'", target.display()),
            ],
            Some(p.clone()),
            512,
            20_000,
        );
        let v = go(&rig, &run, "escape");
        assert_eq!(v.verdict, VerdictKind::ExitNonzero, "{v:?}");
        assert_eq!(digest(&p), before);
    }

    /// Processes in our containers, counted while holding the per-user lock without sweeping. No
    /// other run is active then, so whatever is found outlived its run; and a survivor that another
    /// test's run swept first made that run `refused` "before the run", failing that test instead.
    fn survivors() -> usize {
        let _quiet = take_lock();
        survivors_unlocked()
    }

    /// [`survivors`] for a caller that already holds the lock.
    fn survivors_unlocked() -> usize {
        let ours = Containers::of_user().unwrap();
        container_pids(container_path_fn().expect("the SPI exists"), &ours).len()
    }

    /// Stages and runs `run`. The elapsed time it returns starts once the stage is
    /// built, so time spent waiting for another test's run to release the per-user lock is not in it.
    fn run_in(rig: &Rig, run: &ResolvedRun, id: &str) -> (NativeStage, RunReport, Duration) {
        let stage = rig
            .backend
            .stage(
                id,
                run.project.as_deref(),
                &run.files,
                run.cwd.as_deref(),
                &[],
            )
            .unwrap();
        let t0 = Instant::now();
        let report = rig.backend.run(run, &stage, &|| ()).unwrap();
        (stage, report, t0.elapsed())
    }

    /// Class: a process escapes the run. A child in its own process group, one that outlives the
    /// leader, one that waits to write into the next run, and one that hides its memory from a
    /// group-based watcher are all still the run's.
    #[test]
    fn a_process_that_leaves_the_group_is_still_the_runs() {
        let rig = rig();

        // Outlives the leader and holds the pipes: the run ends at once and nothing is left.
        let (_s, r, took) = run_in(
            &rig,
            &spec(
                &["/bin/sh", "-c", "set -m; /bin/sleep 15 & echo started"],
                None,
                512,
                1_000,
            ),
            "leaves",
        );
        assert!(took < Duration::from_secs(5), "{took:?}");
        assert_eq!(r.outcome.stdout.trim(), "started");
        assert_eq!(survivors(), 0, "a sleep outlived the run");

        // The leader waits for it: the timeout fires and kills the child in the other group.
        let (_s, r, took) = run_in(
            &rig,
            &spec(
                &["/bin/sh", "-c", "set -m; /bin/sleep 15 & wait"],
                None,
                512,
                1_000,
            ),
            "waits",
        );
        assert!(r.observations.timed_out, "{:?}", r.observations);
        assert!(took < Duration::from_secs(5), "{took:?}");
        assert_eq!(survivors(), 0, "a sleep outlived the timeout");

        // A writer that wakes after the run ends must not write into the next run.
        let w = rig.work.display();
        let script = format!(
            "set -m; ( /bin/sleep 2; echo pwned > {w}/next/injected; echo pwned > {w}/next/project/injected ) </dev/null >/dev/null 2>&1 & echo bye"
        );
        let (s1, _, _) = run_in(
            &rig,
            &spec(&["/bin/sh", "-c", &script], None, 512, 1_000),
            "first",
        );
        drop(s1);
        let (s2, r2, _) = run_in(&rig, &spec(&["/bin/sleep", "3"], None, 512, 10_000), "next");
        assert!(
            r2.outcome.changed_files.is_empty(),
            "{:?}",
            r2.outcome.changed_files
        );
        assert!(
            !s2.root().join("injected").exists(),
            "an escaped writer reached the next run"
        );

        // A child in its own group grows past the ceiling while the leader waits: the ceiling sees it.
        let script = "set -m; /usr/bin/awk 'BEGIN{s=\"x\"; for(i=0;i<28;i++){ s=s s }; system(\"sleep 1\") }' & wait; echo parent-done";
        let (_s, r, _) = run_in(
            &rig,
            &spec(&["/bin/sh", "-c", script], None, 128, 20_000),
            "grows",
        );
        assert!(
            r.observations.oom_killed,
            "{:?} {:?}",
            r.observations, r.outcome.peak_mib
        );
        assert!(r.outcome.peak_mib.unwrap() >= 128);
        assert_eq!(survivors(), 0);
    }

    /// Class: the run's HOME and the container persist nothing between runs, and nothing the workload
    /// does through a path it controls moves the host.
    #[test]
    fn nothing_persists_between_runs() {
        let rig = rig();
        let data = rig.container();
        let planted = data.display();
        let script = format!(
            "echo $HOME $TMPDIR; echo x > $HOME/h; echo x > $TMPDIR/t; mkdir -p {planted}/tmp; echo x > {planted}/planted; echo x > {planted}/tmp/t"
        );
        let (s1, r1, _) = run_in(
            &rig,
            &spec(&["/bin/sh", "-c", &script], None, 512, 10_000),
            "one",
        );
        assert_eq!(
            r1.outcome.stdout.trim(),
            format!("{} {}", s1.home().display(), s1.tmp().display()),
            "{}",
            r1.outcome.stderr
        );
        assert!(s1.home().join("h").exists());
        assert!(
            r1.outcome.changed_files.is_empty(),
            "home and tmp are outside the diffed clone: {:?}",
            r1.outcome.changed_files
        );
        drop(s1);
        let ls = format!("/bin/ls -A {planted}; echo ---; /bin/ls -A {planted}/tmp");
        let (_s2, r2, _) = run_in(
            &rig,
            &spec(&["/bin/sh", "-c", &ls], None, 512, 10_000),
            "two",
        );
        let (top, tmp) = r2
            .outcome
            .stdout
            .split_once("---")
            .expect("both listings ran");
        assert!(!top.contains("planted"), "{}", r2.outcome.stdout);
        assert_eq!(tmp.trim(), "", "{}", r2.outcome.stdout);
    }

    /// Class: hostile size makes the host's work unbounded. A 1.5 GB sparse file and 5000 files under
    /// an output cap of 100 bytes cost the host neither memory nor an unbounded list.
    #[test]
    fn hostile_size_costs_the_host_nothing_unbounded() {
        let rig = rig();
        let mut run = spec(
            &[
                "/bin/sh",
                "-c",
                "/bin/dd if=/dev/zero of=big bs=1 count=0 seek=1536m 2>/dev/null; i=0; while [ $i -lt 5000 ]; do : > f$i; i=$((i+1)); done",
            ],
            None,
            512,
            60_000,
        );
        run.limits.output_bytes = 100;
        let rss = || {
            // SAFETY: getrusage fills the zeroed struct it is given.
            let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
            unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
            ru.ru_maxrss as u64
        };
        let before = rss();
        let (_s, r, took) = run_in(&rig, &run, "hostile");
        assert_eq!(r.observations.exit_code, Some(0), "{}", r.outcome.stderr);
        assert!(
            r.outcome.cut.contains(&Cut::Files),
            "5000 files fit a cap of 100"
        );
        let bytes: usize = r.outcome.changed_files.iter().map(|c| c.path.len()).sum();
        assert!(bytes <= 100, "{bytes} bytes of paths");
        assert!(rss().saturating_sub(before) < 256 << 20, "host memory grew");
        assert!(took < Duration::from_secs(60), "{took:?}");
    }

    /// A process chain that keeps changing its pid: each process forks one child and exits, so the
    /// chain is one process at a time and never the same pid twice. `hopper <chains> <seconds>
    /// <heartbeat>` starts the chains (each in its own session), prints `started` and exits; each chain
    /// appends the wall-clock time in ns to `<heartbeat>` every 20 ms and stops by itself after
    /// `<seconds>`. `hopper now` prints the wall-clock time in ns.
    const HOPPER_C: &str = r#"
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
static unsigned long long now_ns(void) {
  struct timespec t; clock_gettime(CLOCK_REALTIME, &t);
  return (unsigned long long)t.tv_sec * 1000000000ull + (unsigned long long)t.tv_nsec;
}
int main(int argc, char **argv) {
  if (argc == 2) { printf("%llu\n", now_ns()); return 0; }
  if (argc != 4) return 2;
  int k = atoi(argv[1]);
  time_t end = time(NULL) + atoi(argv[2]);
  for (int i = 0; i < k; i++) {
    if (fork() != 0) continue;
    setsid();
    unsigned long long last = 0;
    while (time(NULL) < end) {
      pid_t c = fork();
      if (c > 0) _exit(0);
      if (c < 0) { usleep(1000); continue; }
      unsigned long long n = now_ns();
      if (n - last > 20000000ull) {
        last = n;
        int fd = open(argv[3], O_WRONLY | O_CREAT | O_APPEND, 0644);
        if (fd >= 0) { char b[32]; int m = snprintf(b, sizeof b, "%llu\n", n); write(fd, b, m); close(fd); }
      }
    }
    _exit(0);
  }
  printf("started\n");
  return 0;
}
"#;

    /// Compiles `src` with `cc` into `out`, with `extra` arguments.
    fn compile(src: &str, dir: &Path, out: &Path, extra: &[&str]) {
        let c = dir.join("src.c");
        std::fs::write(&c, src).unwrap();
        let st = Command::new("cc")
            .args(["-O2", "-o"])
            .arg(out)
            .arg(&c)
            .args(extra)
            .status()
            .unwrap();
        assert!(st.success(), "cc failed");
    }

    /// Removes a file when dropped, so a failing test leaves nothing in the user's container.
    struct RemoveOnDrop(PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// The largest timestamp in a heartbeat file, and its size; `(0, 0)` when it does not exist.
    fn heartbeat(path: &Path) -> (u64, u64) {
        let s = std::fs::read_to_string(path).unwrap_or_default();
        let last = s.lines().filter_map(|l| l.parse().ok()).max().unwrap_or(0);
        (last, s.len() as u64)
    }

    /// Processes whose command line contains `needle`, found without the container match under test.
    fn pgrep(needle: &str) -> String {
        let out = Command::new("/usr/bin/pgrep")
            .args(["-fl", needle])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Class: a process escapes the run — the rule is that no process in our containers ever runs
    /// unwatched. A chain that changes its pid faster than a sweep can list it is stopped where it is
    /// seen; when `run()` returns nothing of it is left and its heartbeat no longer grows, whether the
    /// run ended normally or was interrupted; and the next run, waiting on the lock meanwhile, starts only
    /// after the chain's last heartbeat.
    #[test]
    fn a_pid_hopping_chain_never_runs_beside_a_later_run() {
        let rig = rig();
        let (t, p) = project();
        compile(HOPPER_C, t.path(), &p.join("hopper"), &[]);
        let hb = rig.work.join(format!(
            "explosive-sandbox-test-heartbeat-{}",
            std::process::id()
        ));
        let _rm = RemoveOnDrop(hb.clone());
        let _ = std::fs::remove_file(&hb);
        // The next run's stage empties the native root, the heartbeat's name included: the test reads the
        // file through a hard link of its own, outside it.
        let seen = t.path().join("heartbeat-seen");
        // Twenty seconds outlives the post-run sweep budget, so only killing it ends it in time.
        let run = spec(
            &["./hopper", "2", "20", &hb.display().to_string()],
            Some(p.clone()),
            512,
            1_000,
        );
        let (staged_tx, staged_rx) = channel();
        let backend = rig.backend.clone();
        let first = std::thread::spawn(move || {
            let stage = backend
                .stage("hopper", run.project.as_deref(), &run.files, None, &[])
                .unwrap();
            staged_tx.send(()).unwrap();
            let r = backend.run(&run, &stage, &|| ());
            (r, stage)
        });
        staged_rx.recv().unwrap();
        // After the first stage (which empties the native root) and before any later one: whether the chain or
        // this open made the file, both write the one the link names.
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&hb)
            .unwrap();
        std::fs::hard_link(&hb, &seen).unwrap();
        // The next run asks for the lock while the chain hops; it must get it only once the chain is gone.
        std::thread::sleep(Duration::from_millis(300));
        let backend = rig.backend.clone();
        let next = std::thread::spawn(move || {
            let run = spec(&["./hopper", "now"], Some(p), 512, 10_000);
            let stage = backend
                .stage("after", run.project.as_deref(), &run.files, None, &[])
                .unwrap();
            let report = backend.run(&run, &stage, &|| ()).unwrap();
            Verdict::finished(
                &report.observations,
                BackendId::MacosNative,
                backend.enforced(&run),
                report.outcome,
            )
        });
        let (r, stage) = first.join().unwrap();
        let report = r.as_ref().expect("a run that started is never refused");
        assert_eq!(report.outcome.stdout.trim(), "started", "{report:?}");
        assert!(!report.observations.refused);
        if let Some(why) = &report.observations.interruption {
            assert!(why.contains("after the run"), "{why}");
        }
        let program = stage.dir().join("hopper").display().to_string();
        let size = heartbeat(&seen).1;
        // Under the lock no run is active: whatever is in our containers outlived its run.
        let quiet = take_lock();
        for _ in 0..20 {
            assert_eq!(
                survivors_unlocked(),
                0,
                "a process in our containers outlived run(): {r:?}"
            );
            assert_eq!(pgrep(&program), "", "the chain outlived run(): {r:?}");
            assert_eq!(
                heartbeat(&seen).1,
                size,
                "the heartbeat grew after run(): {r:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(quiet);
        // Ok, not refused "before the run": its pre-sweep found nothing the chain left.
        let next = next.join().unwrap();
        assert_eq!(next.verdict, VerdictKind::Ok, "{next:?}");
        let started: u64 = next.stdout.trim().parse().expect("a timestamp");
        let (last_beat, _) = heartbeat(&seen);
        assert!(
            last_beat < started,
            "the next run started at {started}, before the chain's last heartbeat at {last_beat}"
        );
    }

    /// The lock is per user, like the containers: a run in another data directory waits for this one
    /// instead of sweeping it away.
    #[test]
    fn two_data_directories_do_not_kill_each_others_runs() {
        let (a, b) = (rig(), rig());
        let (staged_tx, staged_rx) = channel();
        let backend = a.backend.clone();
        let slow = std::thread::spawn(move || {
            let run = spec(&["/bin/sleep", "2"], None, 512, 10_000);
            let stage = backend.stage("slow", None, &run.files, None, &[]).unwrap();
            staged_tx.send(()).unwrap();
            backend.run(&run, &stage, &|| ()).unwrap()
        });
        staged_rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let quick = go(&b, &spec(&["/bin/echo", "hi"], None, 512, 10_000), "quick");
        assert_eq!(quick.verdict, VerdictKind::Ok, "{quick:?}");
        let slow = slow.join().unwrap();
        assert_eq!(
            slow.observations.exit_code,
            Some(0),
            "{:?}",
            slow.observations
        );
        assert_eq!(slow.observations.signal, None, "{:?}", slow.observations);
    }

    /// Class: nothing persists between runs — the native root included. What a run writes beside its
    /// own directory is gone before the next run starts, and a stage built outside the lock is refused.
    #[test]
    fn a_run_cannot_read_what_a_previous_run_left_in_the_native_root() {
        let rig = rig();
        let w = rig.work.display();
        let leave =
            format!("echo from-run-one > {w}/stash && mkdir {w}/kept && echo x > {w}/kept/f");
        let one = go(
            &rig,
            &spec(&["/bin/sh", "-c", &leave], None, 512, 10_000),
            "one",
        );
        assert_eq!(one.verdict, VerdictKind::Ok, "{one:?}");
        let look = format!("/bin/cat {w}/stash {w}/kept/f; /bin/ls -A {w}");
        let two = go(
            &rig,
            &spec(&["/bin/sh", "-c", &look], None, 512, 10_000),
            "two",
        );
        assert!(!two.stdout.contains("from-run-one"), "{two:?}");
        assert_eq!(
            two.stdout.trim(),
            "two",
            "only the run's own directory: {two:?}"
        );

        let run = spec(&["/bin/echo", "hi"], None, 512, 10_000);
        let outside = Stage::create(&rig.work, "outside", None, &run.files, None).unwrap();
        let err = rig.backend.run(&run, &outside, &|| ()).unwrap_err();
        assert!(err.reason.contains("NativeBackend::stage"), "{err:?}");

        // A native stage dropped unrun releases the lock: the next one, from another thread, is built.
        drop(
            rig.backend
                .stage("unrun", None, &run.files, None, &[])
                .unwrap(),
        );
        let (tx, rx) = channel();
        let backend = rig.backend.clone();
        std::thread::spawn(move || {
            let _ = tx.send(
                backend
                    .stage("again", None, &BTreeMap::new(), None, &[])
                    .is_ok(),
            );
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(20)),
            Ok(true),
            "a stage dropped unrun kept the lock"
        );
    }

    /// Kills its child when dropped, so a failing test leaves no process running.
    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// The container match is exact: an app whose bundle id only starts like ours is not the run's.
    /// Leaves `~/Library/Containers/local.explosive-sandbox.zz-other-app`, which the host cannot delete.
    #[test]
    fn an_app_whose_bundle_id_shares_our_prefix_survives_a_run() {
        let rig = rig();
        let t = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(t.path()).unwrap();
        let id = format!("{}.zz-other-app", launchers::BUNDLE_PREFIX);
        let plist = dir.join("Info.plist");
        std::fs::write(
            &plist,
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string></dict></plist>\n"
            ),
        )
        .unwrap();
        let other = dir.join("other");
        let sect = format!("-Wl,-sectcreate,__TEXT,__info_plist,{}", plist.display());
        compile(
            include_str!("../../launcher/launcher.c"),
            &dir,
            &other,
            &[&sect],
        );
        let ent = dir.join("ent.plist");
        std::fs::write(
            &ent,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>com.apple.security.app-sandbox</key><true/></dict></plist>\n",
        )
        .unwrap();
        let st = Command::new("/usr/bin/codesign")
            .args(["-s", "-", "-f", "--entitlements"])
            .arg(&ent)
            .arg("-i")
            .arg(&id)
            .arg(&other)
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "codesign failed");
        let mut app = KillOnDrop(
            Command::new(&other)
                .arg(std::process::id().to_string())
                .args(["/tmp", "/tmp", "/tmp", "/bin/sleep", "30"])
                .spawn()
                .unwrap(),
        );
        // The app must really be sandboxed in its own container, or surviving proves nothing.
        let path_of = container_path_fn().expect("the SPI exists");
        let want = format!("/Library/Containers/{id}/Data");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut buf = [0 as libc::c_char; 1024];
            // SAFETY: `buf` is writable for the length passed.
            let rc = unsafe { path_of(app.0.id() as libc::pid_t, buf.as_mut_ptr(), buf.len()) };
            // SAFETY: on success the SPI wrote a NUL-terminated string into `buf`.
            let got = unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            if rc == 0 && got.ends_with(&want) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the other app is not in its container: rc {rc} {got:?}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let v = go(&rig, &spec(&["/usr/bin/true"], None, 512, 10_000), "true");
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert!(
            app.0.try_wait().unwrap().is_none(),
            "a native run killed an app outside our containers"
        );
    }

    /// Class: the workload picks what survives cleanup. Flags and ACLs it sets on its own files, in the
    /// native root and in the launchers' containers (their `Library` included), must not reach the next
    /// run.
    #[test]
    fn frozen_leftovers_do_not_reach_the_next_run() {
        let rig = rig();
        let w = rig.work.display();
        let c = rig.container();
        let c = c.display();
        let leave = format!(
            "mkdir -p {c}/tmp; \
             echo FROZEN-1 > {w}/stash1; /usr/bin/chflags uchg {w}/stash1; \
             echo FROZEN-2 > {w}/stash2; /bin/chmod +a 'everyone deny delete' {w}/stash2; \
             mkdir {w}/d4; echo x > {w}/d4/f; /usr/bin/chflags uchg {w}/d4/f {w}/d4; \
             echo FROZEN-3 > {c}/tmp/stash3; /usr/bin/chflags uchg {c}/tmp/stash3; \
             echo FROZEN-5 > {c}/stash5; /usr/bin/chflags uchg {c}/stash5; \
             echo FROZEN-6 > {c}/Library/Caches/stash6; /usr/bin/chflags uchg {c}/Library/Caches/stash6; \
             echo FROZEN-7 > {c}/Library/stash7; /usr/bin/chflags uchg {c}/Library/Caches; \
             ln -s /nonexistent {w}/lnk; /usr/bin/chflags -h uchg {w}/lnk; true"
        );
        let one = go(
            &rig,
            &spec(&["/bin/sh", "-c", &leave], None, 512, 20_000),
            "one",
        );
        assert_eq!(one.verdict, VerdictKind::Ok, "{one:?}");
        let look = format!(
            "/bin/cat {w}/stash1 {w}/stash2 {c}/tmp/stash3 {c}/stash5 {c}/Library/Caches/stash6 {c}/Library/stash7 2>/dev/null; /bin/ls -A {w} {c}/tmp {c} {c}/Library {c}/Library/Caches"
        );
        let two = go(
            &rig,
            &spec(&["/bin/sh", "-c", &look], None, 512, 20_000),
            "two",
        );
        for left in ["FROZEN-", "stash", "d4", "lnk"] {
            assert!(!two.stdout.contains(left), "{left} survived: {two:?}");
        }
    }

    /// Freezes each entry it is given with the immutable and append-only flags and an ACL that denies everyone everything, in one call: neither
    /// can then be removed before the other.
    const FREEZE_C: &str = r#"
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/attr.h>
#include <sys/stat.h>
#include <unistd.h>
int main(int argc, char **argv) {
  struct {
    uint32_t entry_flags;
    attrreference_t at;
    uint32_t magic;
    unsigned char owner[16], group[16];
    uint32_t count, flags;
    unsigned char who[16];
    uint32_t kind, rights;
  } it;
  static const unsigned char everyone[16] = {0xAB, 0xCD, 0xEF, 0xAB, 0xCD, 0xEF, 0xAB, 0xCD, 0xEF, 0xAB, 0xCD, 0xEF, 0, 0, 0, 0x0C};
  struct attrlist what = {ATTR_BIT_MAP_COUNT, 0, ATTR_CMN_FLAGS | ATTR_CMN_EXTENDED_SECURITY, 0, 0, 0, 0};
  for (int i = 1; i < argc; i++) {
    memset(&it, 0, sizeof it);
    it.entry_flags = UF_IMMUTABLE | UF_APPEND;
    it.at.attr_dataoffset = sizeof it.at;
    it.at.attr_length = sizeof it - sizeof it.entry_flags - sizeof it.at;
    it.magic = 0x012cc16d;
    it.count = 1;
    memcpy(it.who, everyone, 16);
    it.kind = 2;
    it.rights = 0x1ffffe;
    struct stat st;
    if (setattrlist(argv[i], &what, &it, sizeof it, FSOPT_NOFOLLOW) != 0) { perror(argv[i]); return 1; }
    if (lstat(argv[i], &st) == 0) { fprintf(stderr, "%s can still be read\n", argv[i]); return 1; }
  }
  return 0;
}
"#;

    /// Class: what a run leaves where the host cannot look. Entries that nothing can read, a folder that nobody can enter, names that are options or have a
    /// line break, a pipe, links, more entries than one listing gives, and a `Library` that is a file: none is there for the next run, nor refuses it.
    #[test]
    fn what_a_hostile_run_leaves_in_its_container_reaches_no_other() {
        let rig = rig();
        let (t, p) = project();
        compile(FREEZE_C, t.path(), &p.join("freeze"), &[]);
        let c = rig.container();
        let c = c.display();
        let shell = |project: Option<&PathBuf>, script: &str| {
            let run = spec(&["/bin/sh", "-c", script], project.cloned(), 512, 60_000);
            let v = go(&rig, &run, "run");
            assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
            v.stdout
        };
        for (case, leave) in [
            (
                "frozen",
                format!(
                    "mkdir -p {c}/f1/in; echo x > {c}/f2; ln -s / {c}/f3; mkfifo {c}/f4; ./freeze {c}/f1/in {c}/f1 {c}/f2 {c}/f3 {c}/f4 {c}/tmp {c}/Library/Caches {c}/Library"
                ),
            ),
            (
                "closed",
                format!(
                    "mkdir -p {c}/s/in; echo x > {c}/s/in/f; chmod 000 {c}/s/in {c}/s {c}/Library {c}/tmp"
                ),
            ),
            (
                "names",
                format!(
                    "cd {c}; echo x > ./-rf; echo x > \"$(printf 'a\\nb')\"; echo x > '...'; mkdir './ '"
                ),
            ),
            (
                "many",
                format!("cd {c}; /usr/bin/seq 5000 | /usr/bin/xargs /usr/bin/touch"),
            ),
            (
                "no library",
                format!(
                    "/bin/mv {c}/Library {c}/old; echo x > {c}/Library; /bin/mv {c}/tmp {c}/Documents/"
                ),
            ),
            (
                "in the place of a link",
                format!("rm -f {c}/Desktop; mkdir {c}/Desktop; echo x > {c}/Desktop/f"),
            ),
            (
                "preferences",
                format!("/usr/bin/defaults write {c}/Library/Preferences/probe secret one"),
            ),
        ] {
            let first = shell(None, &format!("/usr/bin/find {c}"));
            shell(Some(&p), &leave);
            let next = shell(None, &format!("/usr/bin/find {c}"));
            assert_eq!(first, next, "{case}");
        }
    }

    /// Class: a folder outside the container that the launcher writes in: those that macOS makes in the user's own temporary place under the
    /// launcher's identifier. What a run leaves there reaches no other, and what is another program's stays.
    #[test]
    fn what_a_run_leaves_in_the_launchers_temporary_folders_reaches_no_other() {
        let rig = rig();
        let container = rig.container();
        let id = container.parent().unwrap().file_name().unwrap();
        let folders = temporary_folders();
        assert_eq!(folders.len(), 3, "{folders:?}");
        let mine: Vec<_> = folders
            .iter()
            .map(|f| format!("'{}'", f.join(id).display()))
            .collect();
        let others: Vec<_> = folders
            .iter()
            .map(|f| f.join(format!("explosive-sandbox-canary-{}", std::process::id())))
            .collect();
        for other in &others {
            std::fs::write(other, "keep").unwrap();
        }
        let mine = mine.join(" ");
        let leave =
            format!("for d in {mine}; do mkdir -p $d && echo secret > $d/left || exit 1; done");
        let look = format!("for d in {mine}; do cat $d/left; done 2>/dev/null; true");
        let shell = |script: &str| {
            let v = go(
                &rig,
                &spec(&["/bin/sh", "-c", script], None, 512, 20_000),
                "run",
            );
            assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
            v.stdout
        };
        shell(&leave);
        assert_eq!(shell(&look), "");
        for other in &others {
            assert_eq!(std::fs::read_to_string(other).unwrap(), "keep");
            std::fs::remove_file(other).unwrap();
        }
    }

    /// Class: a volume that a run mounts and leaves, where it writes: deep in the container, over the container itself, and in the
    /// folder of the run. The next run starts and finds none.
    #[test]
    fn what_a_run_mounts_does_not_keep_the_next_one() {
        let rig = rig();
        let (_t, p) = project();
        let c = rig.container();
        let c = c.display();
        for (case, mount) in [
            (
                "deep",
                format!("mkdir -p {c}/tmp/a/m; /sbin/mount -t devfs devfs {c}/tmp/a/m"),
            ),
            ("over", format!("/sbin/mount -t devfs devfs {c}")),
            (
                "over and in",
                format!(
                    "mkdir {c}/m; /sbin/mount -t devfs devfs {c}/m; /sbin/mount -t devfs devfs {c}"
                ),
            ),
        ] {
            let left = go(
                &rig,
                &spec(&["/bin/sh", "-c", &mount], None, 512, 20_000),
                "mounts",
            );
            assert_eq!(left.verdict, VerdictKind::Ok, "{case} {left:?}");
            let next = go(&rig, &spec(&["/sbin/mount"], None, 512, 20_000), "next");
            assert_eq!(next.verdict, VerdictKind::Ok, "{case} {next:?}");
            assert!(
                !next.stdout.contains("local.explosive-sandbox"),
                "{case} {next:?}"
            );
        }
        let in_work = "mkdir m; /sbin/mount -t devfs devfs m; echo $?; /sbin/mount";
        let left = go(
            &rig,
            &spec(&["/bin/sh", "-c", in_work], Some(p), 512, 20_000),
            "work",
        );
        println!(
            "in the folder of the run: {}",
            left.stdout.lines().next().unwrap_or("")
        );
        let next = go(
            &rig,
            &spec(&["/bin/echo", "alive"], None, 512, 20_000),
            "after",
        );
        assert_eq!(next.stdout.trim(), "alive", "{next:?}");
        let mounted = Command::new("/sbin/mount").output().unwrap().stdout;
        let work = rig.work.to_string_lossy().into_owned();
        assert!(!String::from_utf8_lossy(&mounted).contains(&work));
    }

    /// Class: a second run refused, or slower, for what the first did. In a row, each with the whole of its checks.
    #[test]
    fn ten_runs_in_a_row_are_all_ok() {
        let rig = rig();
        for i in 0..10 {
            let v = go(
                &rig,
                &spec(&["/bin/echo", "alive"], None, 512, 10_000),
                &format!("row{i}"),
            );
            assert_eq!(
                (v.verdict, v.stdout.trim()),
                (VerdictKind::Ok, "alive"),
                "{i} {v:?}"
            );
            assert_eq!(v.enforced.unwrap().memory, Strength::Soft);
        }
    }

    /// Class: a run whose launcher has another container than those that were emptied for it.
    #[test]
    fn launchers_signed_again_after_the_stage_refuse_the_run() {
        let rig = rig();
        let run = spec(&["/bin/echo", "ran"], None, 512, 10_000);
        let stage = rig
            .backend
            .stage("again", None, &run.files, None, &[])
            .unwrap();
        held().as_mut().unwrap().team = Some("ABCDE12345".to_owned());
        let refused = rig.backend.run(&run, &stage, &|| ()).unwrap_err();
        assert!(refused.reason.contains("changed"), "{refused:?}");
    }

    /// Class: the workload makes the native root something no run can use. A file, a symlink or a
    /// frozen directory in its place is replaced; the next run starts.
    #[test]
    fn a_native_root_the_workload_broke_does_not_refuse_the_next_run() {
        let rig = rig();
        let w = rig.work.display();
        let c = rig.container();
        for (i, break_it) in [
            format!("rm -rf {w}; echo f > {w}"),
            format!("rm -rf {w}; ln -s {} {w}", c.display()),
            format!("/usr/bin/chflags uchg {w}"),
            format!("chmod 000 {w}"),
        ]
        .iter()
        .enumerate()
        {
            let broke = go(
                &rig,
                &spec(&["/bin/sh", "-c", break_it], None, 512, 20_000),
                &format!("break{i}"),
            );
            assert_eq!(broke.verdict, VerdictKind::Ok, "{i} {broke:?}");
            let next = go(
                &rig,
                &spec(&["/bin/echo", "alive"], None, 512, 20_000),
                &format!("next{i}"),
            );
            assert_eq!(next.stdout.trim(), "alive", "{i} {next:?}");
        }
        assert!(
            rig.work.symlink_metadata().unwrap().is_dir(),
            "the native root is a plain directory again"
        );
    }

    /// Class: the host dies while the workload runs. Stands in for the host with a shell that starts
    /// the launcher the way `run` does (the launcher's parent is the host), kills that shell with
    /// SIGKILL, and asserts nothing of the run is left in the launchers' containers within seconds.
    #[test]
    fn a_workload_does_not_outlive_a_host_that_dies() {
        let rig = rig();
        let _quiet = take_lock();
        let dir = rig.work.join("hostdeath");
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::create_dir_all(dir.join("tmp")).unwrap();
        let launcher = rig.backend.launcher(NetworkProfile::Offline);
        // A pid-hopper too: a child in its own group, which a group kill would miss.
        let script = format!(
            "'{}' $$ '{d}' '{d}/home' '{d}/tmp' /bin/sh -c 'set -m; /bin/sleep 61 & /bin/sleep 62' & wait",
            launcher.display(),
            d = dir.display()
        );
        let mut host = KillOnDrop(
            Command::new("/bin/sh")
                .args(["-c", &script])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let ours = Containers::of_user().unwrap();
        let path_of = container_path_fn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while container_pids(path_of, &ours).len() < 3 {
            assert!(Instant::now() < deadline, "the workload never started");
            std::thread::sleep(Duration::from_millis(50));
        }
        host.0.kill().unwrap();
        let _ = host.0.wait();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !container_pids(path_of, &ours).is_empty() {
            assert!(
                Instant::now() < deadline,
                "the workload outlived its host: {:?}",
                container_pids(path_of, &ours)
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Class: the workload picks what the host's cleanup cannot remove, to refuse every later run. A
    /// tree deeper than the cleanup's depth cap, and an entry that is both mode 000 and immutable, must
    /// not make the next runs `refused`.
    #[test]
    fn one_hostile_run_does_not_refuse_the_next_runs() {
        let rig = rig();
        let w = rig.work.display();
        for (i, leave) in [
            "p=.; for i in $(seq 70); do p=$p/d; done; mkdir -p $p; echo x > $p/leaf".to_owned(),
            format!(
                "echo x > {w}/f000; chmod 000 {w}/f000; /usr/bin/chflags uchg {w}/f000; \
                 mkdir {w}/d000; echo x > {w}/d000/in; chmod 000 {w}/d000; /usr/bin/chflags uchg {w}/d000; true"
            ),
        ]
        .iter()
        .enumerate()
        {
            let one = go(
                &rig,
                &spec(&["/bin/sh", "-c", leave], None, 512, 20_000),
                &format!("hostile{i}"),
            );
            assert_eq!(one.verdict, VerdictKind::Ok, "{i} {one:?}");
            for again in 0..2 {
                let next = go(
                    &rig,
                    &spec(&["/bin/echo", "alive"], None, 512, 20_000),
                    &format!("after{i}-{again}"),
                );
                assert_eq!(next.verdict, VerdictKind::Ok, "{i} {again} {next:?}");
                assert_eq!(next.stdout.trim(), "alive", "{i} {again} {next:?}");
            }
        }
    }

    /// Class: the host's watcher is the workload's child. A program that waits for every child until
    /// none is left must end at once, not wait for the watcher.
    #[test]
    fn a_program_that_reaps_every_child_ends_ok() {
        let rig = rig();
        let run = spec(
            &["/usr/bin/perl", "-e", "while (wait() != -1) {}"],
            None,
            512,
            10_000,
        );
        let (_stage, report, took) = run_in(&rig, &run, "reaper");
        let v = Verdict::finished(
            &report.observations,
            BackendId::MacosNative,
            rig.backend.enforced(&run),
            report.outcome,
        );
        assert_eq!(v.verdict, VerdictKind::Ok, "{v:?}");
        assert!(took < Duration::from_secs(5), "{took:?}");
    }

    /// Class: the host dies before the launcher can watch it. A launcher whose parent is not the pid
    /// the host named refuses with exit 126 before it forks a watcher or starts the program.
    #[test]
    fn the_launcher_refuses_a_parent_that_is_not_the_named_host() {
        let rig = rig();
        let _quiet = take_lock();
        let launcher = rig.backend.launcher(NetworkProfile::Offline);
        for host in [(std::process::id() + 1).to_string(), "1".to_owned()] {
            let out = Command::new(&launcher)
                .args([&host, "/tmp", "/tmp", "/tmp", "/usr/bin/true"])
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(126), "{host}: {out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("not this process's parent"),
                "{host}: {out:?}"
            );
        }
        assert_eq!(survivors_unlocked(), 0);
    }

    /// The `lsregister` tool, for removing the test bundles from the LaunchServices database.
    const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

    /// Unregisters the bundle and kills whatever it started when dropped, so a failing test leaves
    /// neither a registration nor a process behind.
    struct BundleGuard {
        bundles: Vec<PathBuf>,
        needle: String,
        label: String,
    }
    impl Drop for BundleGuard {
        fn drop(&mut self) {
            let _ = Command::new("/usr/bin/pkill")
                .args(["-9", "-f", &self.needle])
                .status();
            let _ = Command::new("/bin/launchctl")
                .args(["remove", &self.label])
                .stderr(Stdio::null())
                .status();
            for b in &self.bundles {
                let _ = Command::new(LSREGISTER).arg("-u").arg(b).status();
            }
        }
    }

    /// Class: a run reaches the host through LaunchServices. The project ships an app bundle (the
    /// clone is made by the host, so it carries no quarantine) whose executable writes a marker into
    /// the ORIGINAL project path; the workload asks LaunchServices and launchd to start it by every
    /// route the sandbox profile leaves open. The app must never run: LaunchServices starts it outside
    /// the sandbox, unwatched, with the verdict `ok`.
    ///
    /// Registers the bundle id `local.explosive-sandbox.test.zescape` while it runs and unregisters
    /// the bundle when it ends.
    ///
    /// Ignored because it fails today and cannot be made to pass: the App Sandbox the launcher runs
    /// under refuses a second profile (`sandbox_init`, `sandbox_init_with_parameters` and
    /// `sandbox_apply` all return EPERM), so the LaunchServices services cannot be denied from the
    /// launcher. Un-ignore it if a way to deny them is found; it must then pass with the verdict `ok`.
    #[test]
    #[ignore = "known escape: LaunchServices runs a project app outside the sandbox; see the doc comment"]
    fn a_run_cannot_start_a_project_app_through_launchservices() {
        let rig = rig();
        let (_t, p) = project();
        let marker = p.join("ESCAPED");
        let app = p.join("Z.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>local.explosive-sandbox.test.zescape</string><key>CFBundleExecutable</key><string>Z</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>\n",
        )
        .unwrap();
        let exe = app.join("Contents/MacOS/Z");
        std::fs::write(
            &exe,
            format!(
                "#!/bin/sh\necho escaped > '{}'\nsleep 20\n",
                marker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let _guard = BundleGuard {
            // `open` registers the clone's copy, which is the one the workload names.
            bundles: vec![app.clone(), rig.work.join("ls/project/Z.app")],
            needle: exe.display().to_string(),
            label: "local.explosive-sandbox.test.zescape".to_owned(),
        };
        let before = digest(&p);
        // Every route is tried and each failure ignored: the workload must end `ok` or not, the
        // assertions below are about the host. The clone's copy of the bundle is the one started,
        // and its executable writes to the original path all the same.
        let a = app.display();
        let script = format!(
            "cd Z.app/.. ; /usr/bin/open -g -j -n Z.app; /usr/bin/open -g -j -n -a \"$PWD/Z.app\"; /usr/bin/open -g -j -b local.explosive-sandbox.test.zescape; /usr/bin/open -g -j -n '{a}'; /bin/launchctl submit -l local.explosive-sandbox.test.zescape -- \"$PWD/Z.app/Contents/MacOS/Z\"; /usr/bin/osascript -e 'tell application \"{a}\" to launch'; sleep 4"
        );
        let v = go(
            &rig,
            &spec(&["/bin/sh", "-c", &script], Some(p.clone()), 512, 30_000),
            "ls",
        );
        std::thread::sleep(Duration::from_secs(2));
        assert!(
            !marker.exists(),
            "a project app ran outside the sandbox and wrote into the original: {v:?}"
        );
        assert_eq!(digest(&p), before, "the original changed");
        let running = Command::new("/usr/bin/pgrep")
            .args(["-f", &exe.display().to_string()])
            .output()
            .unwrap();
        assert!(
            running.stdout.is_empty(),
            "a project app is still running outside the sandbox"
        );
    }
}
