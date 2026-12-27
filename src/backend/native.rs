// SPDX-License-Identifier: Apache-2.0
//! The macos-native backend: the command runs under App Sandbox through a launcher signed for its
//! network profile, in an APFS clone of the project. The memory ceiling is soft — a watcher sums the
//! physical footprint of every process in the launchers' sandbox containers and kills them all past
//! it — and the tree stays `best-effort` and `pids` `none` because the sandbox bounds neither.
//!
//! No process in the launchers' containers ever runs unwatched. Every process whose sandbox container
//! is one of the launchers' belongs to the run, whatever group or parent it has. The containers are per
//! user, so one lock per user serialises native runs, whatever data directory they use: it is taken
//! before the stage exists ([`NativeBackend::stage_until`]) and released when the run ends. A run ends only
//! after a bounded sweep and drain; a process that outlives the sweep makes it `interrupted` naming the
//! pid (a `timeout` or an `oom` the host had already seen stands instead, and names no pid). Whatever
//! the verdict, every later native stage sweeps first and is refused while such a survivor runs, so no
//! run starts beside one.
//! Native runs work under their own root, `<data>/work/native/`, which is emptied under that lock
//! before each stage is built, so nothing one run leaves there reaches the next.

use std::ffi::CStr;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use libproc::pid_rusage::{RUsageInfoV4, pidrusage};
use libproc::processes::{ProcFilter, pids_by_type};

use super::{Backend, Caller, RunReport, Stop};
use crate::capture::{capped_reader, collect};
use crate::data::native_root;
use crate::policy::{Refusal, ResolvedRun};
use crate::spec::{BackendId, NetworkProfile};
use crate::stage::Stage;
use crate::state::Provenance;
use crate::verdict::{
    Enforced, FilesystemEnforcement, NetworkEnforcement, Observations, RunOutcome, Strength,
    TreeEnforcement,
};

/// The bundle id prefix the launchers' embedded `Info.plist` carries; see `launcher/launcher.c`.
pub const BUNDLE_PREFIX: &str = "local.explosive-sandbox";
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
/// The record of each launcher container's original `Library` links, relative to the user's home:
/// beside the lock, outside every container, so no run can write it.
const LINKS_RECORD_PATH: &str = "Library/Caches/local.explosive-sandbox.native.links.json";
/// How long after its `Library` a link may be born and still count as one `containermanagerd` made.
const ORIGINAL_LINK_WINDOW_SECS: i64 = 120;
/// How often a wait for the per-user lock tries again.
const LOCK_POLL: Duration = Duration::from_millis(20);
/// The entries of a container's `Data` that `containermanagerd` creates and the host leaves alone.
const CONTAINER_OWN: [&str; 10] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
    "SystemData",
    "tmp",
    ".CFUserTextEncoding",
];
/// Entries of a container's `Data` that are kept but emptied before every run.
const CONTAINER_EMPTIED: [&str; 2] = ["tmp", "Documents"];
/// The real directories `containermanagerd` creates in a container's `Data/Library` (seen on macOS 27);
/// everything else in it is a symlink into the user's own `Library`. Kept, emptied of all but those
/// symlinks, before every run. One missing here is removed, which costs the next run nothing.
const LIBRARY_SKELETON: [&str; 7] = [
    "Application Scripts",
    "Application Support",
    "Caches",
    "Images",
    "Logs",
    "Preferences",
    "Saved Application State",
];
/// The `PATH` a sandboxed command sees, and the one `argv[0]` is resolved against.
const SANDBOX_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin";

pub fn profile_name(p: NetworkProfile) -> &'static str {
    match p {
        NetworkProfile::Offline => "offline",
        NetworkProfile::NetClient => "net-client",
        NetworkProfile::NetServer => "net-server",
    }
}

const PROFILES: [NetworkProfile; 3] = [
    NetworkProfile::Offline,
    NetworkProfile::NetClient,
    NetworkProfile::NetServer,
];

/// Copies the unsigned launchers from `unsigned_dir` into `<data_dir>/launchers/` and signs each
/// ad-hoc with its profile's entitlements. [`native_root`]`(data_dir)` gets the read-write exception;
/// `runtime_prefixes` (absolute, ending in `/`) get read-only ones. Called by `setup`; a launcher
/// signed before the native root existed must be signed again.
///
/// Errors: `refused` with key `setup` when a launcher cannot be copied, its entitlements cannot be
/// written, or `codesign` fails.
pub fn sign_launchers(
    unsigned_dir: &Path,
    data_dir: &Path,
    runtime_prefixes: &[PathBuf],
) -> Result<(), Refusal> {
    let work_root = native_root(data_dir);
    let work_root = work_root.as_path();
    let dest = data_dir.join("launchers");
    std::fs::create_dir_all(&dest)
        .map_err(|e| setup_refusal(format!("create {}: {e}", dest.display())))?;
    for p in PROFILES {
        let name = profile_name(p);
        let bin = dest.join(name);
        std::fs::copy(unsigned_dir.join(name), &bin)
            .map_err(|e| setup_refusal(format!("copy the {name} launcher: {e}")))?;
        let ent = dest.join(format!("{name}.entitlements"));
        std::fs::write(&ent, entitlements(p, work_root, runtime_prefixes))
            .map_err(|e| setup_refusal(format!("write {}: {e}", ent.display())))?;
        let out = Command::new("/usr/bin/codesign")
            .args(["-s", "-", "-f", "--entitlements"])
            .arg(&ent)
            .arg("-i")
            .arg(format!("{BUNDLE_PREFIX}.{name}"))
            .arg(&bin)
            .output()
            .map_err(|e| setup_refusal(format!("run codesign: {e}")))?;
        if !out.status.success() {
            return Err(setup_refusal(format!(
                "codesign {name}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
    }
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn dir_string(p: &Path) -> String {
    let mut s = p.to_string_lossy().into_owned();
    if !s.ends_with('/') {
        s.push('/');
    }
    xml_escape(&s)
}

fn entitlements(p: NetworkProfile, work_root: &Path, runtime_prefixes: &[PathBuf]) -> String {
    let mut keys = String::from("<key>com.apple.security.app-sandbox</key><true/>\n");
    if matches!(p, NetworkProfile::NetClient | NetworkProfile::NetServer) {
        keys.push_str("<key>com.apple.security.network.client</key><true/>\n");
    }
    if matches!(p, NetworkProfile::NetServer) {
        keys.push_str("<key>com.apple.security.network.server</key><true/>\n");
    }
    keys.push_str(
        "<key>com.apple.security.temporary-exception.files.absolute-path.read-only</key><array>",
    );
    for r in runtime_prefixes {
        keys.push_str(&format!("<string>{}</string>", dir_string(r)));
    }
    keys.push_str("</array>\n");
    keys.push_str(
        "<key>com.apple.security.temporary-exception.files.absolute-path.read-write</key><array>",
    );
    keys.push_str(&format!(
        "<string>{}</string></array>\n",
        dir_string(work_root)
    ));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n{keys}</dict></plist>\n"
    )
}

fn setup_refusal(reason: String) -> Refusal {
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

    /// [`NativeBackend::stage_until`] with no deadline and no cancellation: waits for the lock for as
    /// long as it takes.
    #[cfg(all(test, feature = "integration"))]
    pub fn stage(
        &self,
        run_id: &str,
        project: Option<&Path>,
        files: &std::collections::BTreeMap<String, String>,
        cwd: Option<&str>,
        masks: &[String],
    ) -> Result<NativeStage, Refusal> {
        self.stage_until(run_id, project, files, cwd, masks, None, &|| false)
    }

    /// Builds the stage of a native run — the only way to get one [`Backend::run`] accepts. It waits
    /// for the per-user native lock, sweeps the launchers' containers, empties them and the native root,
    /// and only then builds the stage under [`NativeBackend::work_root`] with
    /// [`Stage::create_masked`] (same arguments). The lock stays held until `run` on this stage ends,
    /// or until the returned [`NativeStage`] is dropped unrun.
    ///
    /// Waits while another native run of this user, in any process and any data directory, holds the
    /// lock — including one still sweeping a survivor — and gives up at `deadline` or when
    /// `cancelled()` is true, checked before every attempt; a lock taken is never given up for either.
    /// Asking for a second stage with no deadline while holding an unrun one blocks forever.
    ///
    /// Errors: `refused` with key `setup` when the SPI is missing, the home or the lock cannot be
    /// resolved or opened, a process in the containers survived the sweep (named, and said to be gone
    /// or still running when the bounded drain ended), the native root cannot be made an empty plain
    /// directory, or a container keeps what a run left in it; `refused` (no key) naming the wait when
    /// the deadline passed or the caller cancelled; whatever [`Stage::create_masked`] refuses.
    #[allow(clippy::too_many_arguments)]
    pub fn stage_until(
        &self,
        run_id: &str,
        project: Option<&Path>,
        files: &std::collections::BTreeMap<String, String>,
        cwd: Option<&str>,
        masks: &[String],
        deadline: Option<Instant>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<NativeStage, Refusal> {
        static TOKENS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path_of = container_path_fn().ok_or_else(missing_spi)?;
        let ours = our_containers()?;
        let lock = RunLock::take_until(deadline, cancelled)?;
        clear_before_stage(|| sweep_pass(path_of, &ours), SWEEP_BUDGET)?;
        clean_containers(&ours, &links_record()?)?;
        let root = self.work_root();
        // Under the lock, so nothing else is in the root: whatever the workload made of it (a file, a
        // link, a frozen directory) is replaced by an empty one, or the run is refused naming the fix.
        crate::stage::reset_dir(&root)?;
        let stage = Stage::create_masked(&root, run_id, project, files, cwd, masks)?;
        let token = TOKENS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *held() = Some(Held {
            _lock: lock,
            root: stage.root().to_owned(),
            token,
        });
        Ok(NativeStage { stage, token })
    }

    fn launcher(&self, p: NetworkProfile) -> PathBuf {
        self.data_dir.join("launchers").join(profile_name(p))
    }

    fn check_launcher(&self, p: NetworkProfile) -> Result<PathBuf, Refusal> {
        let bin = self.launcher(p);
        if !bin.is_file() {
            return Err(setup_refusal(format!(
                "no {} launcher at {}: `setup` has not run",
                profile_name(p),
                bin.display()
            )));
        }
        let ok = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(&bin)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && has_sandbox_entitlement(&bin) {
            Ok(bin)
        } else {
            Err(setup_refusal(format!(
                "the {} launcher fails codesign --verify or lacks the app-sandbox entitlement: run `setup` again",
                profile_name(p)
            )))
        }
    }
}

/// Whether the signature of `bin` carries `com.apple.security.app-sandbox`: a launcher signed
/// without it would run its command with no sandbox at all.
fn has_sandbox_entitlement(bin: &Path) -> bool {
    Command::new("/usr/bin/codesign")
        .args(["-d", "--entitlements", "-"])
        .arg(bin)
        .stdin(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("com.apple.security.app-sandbox"))
        .unwrap_or(false)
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
pub(super) fn user_home() -> Option<PathBuf> {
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

/// The `Data` directory of the container of launcher `p`, under the user's home.
fn container_data(p: NetworkProfile) -> Option<PathBuf> {
    Some(
        user_home()?
            .join("Library/Containers")
            .join(format!("{BUNDLE_PREFIX}.{}", profile_name(p)))
            .join("Data"),
    )
}

/// The three launchers' container `Data` paths, as the SPI spells them.
fn our_containers() -> Result<Vec<Vec<u8>>, Refusal> {
    use std::os::unix::ffi::OsStrExt;
    PROFILES
        .iter()
        .map(|&p| {
            container_data(p)
                .map(|d| d.as_os_str().as_bytes().to_vec())
                .ok_or_else(|| {
                    setup_refusal("the user's home directory cannot be resolved".to_owned())
                })
        })
        .collect()
}

/// Calls `on_match` with every process of this user whose sandbox container `Data` path equals one of
/// `ours` — exactly, so an app whose bundle id merely starts with ours is never a match — as soon as
/// it is found.
fn each_container_pid(
    path_of: ContainerPathFn,
    ours: &[Vec<u8>],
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
        if rc == 0
            && ours
                .iter()
                .any(|o| unsafe { CStr::from_ptr(buf.as_ptr()) }.to_bytes() == o)
        {
            on_match(pid);
        }
    }
}

/// Every process of this user in one of `ours`.
fn container_pids(path_of: ContainerPathFn, ours: &[Vec<u8>]) -> Vec<libc::pid_t> {
    let mut pids = Vec::new();
    each_container_pid(path_of, ours, |pid| pids.push(pid));
    pids
}

/// One sweep pass: SIGSTOP each process in our containers the moment it is found — a stopped process
/// cannot fork, so a chain that changes its pid stops where it is seen — then SIGKILL all of them.
/// Returns the pids it found.
fn sweep_pass(path_of: ContainerPathFn, ours: &[Vec<u8>]) -> Vec<libc::pid_t> {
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
fn clear(path_of: ContainerPathFn, ours: &[Vec<u8>], budget: Duration) -> Cleared {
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

/// Removes what a previous run left in the launchers' containers (`ours`): every top-level entry of
/// `Data` that `containermanagerd` did not create, the contents of `tmp/` and `Documents/`, and all of
/// `Library/` but its skeleton ([`crate::stage::reset_library`] with [`LIBRARY_SKELETON`] and the
/// links `record` holds for the container). The first time a container is seen, its original links
/// ([`crate::stage::original_mirror_links`]) are added to `record`, which only this function writes. A tool
/// that ignores `HOME` writes there, and it must not reach the next run. Follows no symlink: most of
/// `Library/` links into the user's own `Library`, and only the links go. A container that does not
/// exist yet has nothing to clean. Runs under the native lock, after the sweep found the containers
/// empty, so nothing writes there meanwhile — which is what lets every entry be unlocked by path, ACLs
/// included, before it is opened or removed. Whatever is still there afterwards, or cannot be listed
/// to tell, is a refusal naming it, never a leftover passed on in silence.
///
/// Errors: `refused` with key `setup` naming the entries that are still there afterwards (a system
/// flag, or an entry another user owns): a run must never read what an earlier one left.
fn clean_containers(ours: &[Vec<u8>], record: &Path) -> Result<(), Refusal> {
    use std::os::unix::ffi::OsStrExt;
    let mut left = Vec::new();
    let mut links = read_links_record(record)?;
    for data in ours
        .iter()
        .map(|o| Path::new(std::ffi::OsStr::from_bytes(o)))
    {
        if data.symlink_metadata().is_err() {
            // The container does not exist yet: nothing to clean.
            continue;
        }
        // A workload can lock its own home too; unlock it before listing it.
        crate::stage::unlock_path(data);
        let Ok(names) = crate::stage::names_in(data) else {
            left.push(data.to_owned());
            continue;
        };
        for name in names {
            if name == "Library" {
                let key = data.to_string_lossy().into_owned();
                if !links.contains_key(&key) {
                    let first = crate::stage::original_mirror_links(
                        data,
                        &LIBRARY_SKELETON,
                        ORIGINAL_LINK_WINDOW_SECS,
                    )
                    .map_err(|e| {
                        setup_refusal(format!("read the links of {}: {e}", data.display()))
                    })?;
                    links.insert(key.clone(), first);
                    write_links_record(record, &links)?;
                }
                match crate::stage::reset_library(data, &LIBRARY_SKELETON, &links[&key]) {
                    Ok(extra) => left.extend(extra.iter().map(|e| data.join(e))),
                    Err(_) => left.push(data.join(&name)),
                }
            } else if CONTAINER_EMPTIED.contains(&name.as_str()) {
                let dir = data.join(&name);
                let _ = crate::stage::empty_dir_unlocking(&dir);
                // One that cannot be listed afterwards counts as kept: never a silent leftover.
                if !crate::stage::names_in(&dir).is_ok_and(|n| n.is_empty()) {
                    left.push(dir);
                }
            } else if !CONTAINER_OWN.contains(&name.as_str()) {
                let _ = crate::stage::remove_in_unlocking(data, &name);
                if !crate::stage::names_in(data).is_ok_and(|n| !n.contains(&name)) {
                    left.push(data.join(&name));
                }
            }
        }
    }
    if left.is_empty() {
        return Ok(());
    }
    Err(setup_refusal(format!(
        "what an earlier run left in the launchers' containers cannot be removed: {}; remove it by hand with `chflags -R nouchg,noschg <path> ; chmod -R -N <path> ; rm -rf <path>`",
        left.iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )))
}

/// Where the record of the containers' original `Library` links lives: [`LINKS_RECORD_PATH`] under the
/// user's home.
fn links_record() -> Result<PathBuf, Refusal> {
    user_home()
        .map(|h| h.join(LINKS_RECORD_PATH))
        .ok_or_else(|| setup_refusal("the user's home directory cannot be resolved".to_owned()))
}

type LinksRecord = std::collections::BTreeMap<String, std::collections::BTreeSet<String>>;

/// The record at `path`: per container `Data` path, the `Library` links it started with. A record
/// that does not exist yet is empty.
///
/// Errors: `refused` with key `setup` naming the path when it cannot be read or parsed: without it, a
/// link a run planted cannot be told from one the container came with.
fn read_links_record(path: &Path) -> Result<LinksRecord, Refusal> {
    let fix = |why: String| {
        setup_refusal(format!(
            "the record of the launchers' container links {} {why}; remove it and the next native run records them again",
            path.display()
        ))
    };
    let text = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(mut f) => {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut f, &mut text)
                .map_err(|e| fix(format!("cannot be read ({e})")))?;
            text
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(LinksRecord::new()),
        Err(e) => return Err(fix(format!("cannot be opened ({e})"))),
    };
    serde_json::from_str(&text).map_err(|e| fix(format!("is not valid ({e})")))
}

/// Writes `record` to `path`, mode 0600, replacing it in one rename. Runs under the native lock.
fn write_links_record(path: &Path, record: &LinksRecord) -> Result<(), Refusal> {
    let fail = |e: std::io::Error| setup_refusal(format!("write {}: {e}", path.display()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let tmp = path.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .map_err(fail)?;
    let text = serde_json::to_string_pretty(record).expect("a record serializes");
    std::io::Write::write_all(&mut f, text.as_bytes()).map_err(fail)?;
    std::fs::rename(&tmp, path).map_err(fail)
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
    ours: &[Vec<u8>],
    ceiling: u64,
    timeout: Duration,
    caller: &dyn Caller,
) -> Watched {
    // Read before the call, whose time counts against the timeout and does not extend it.
    let start = Instant::now();
    let mut told = caller.started();
    let mut peak = None;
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

/// Holds the per-user lock that serialises native runs, for as long as it lives.
struct RunLock {
    _file: std::fs::File,
}

impl RunLock {
    /// Waits until no other native run of this user holds the lock at [`LOCK_PATH`] under the user's
    /// home, then holds it.
    #[cfg(all(test, feature = "integration"))]
    fn take() -> Result<RunLock, Refusal> {
        RunLock::take_until(None, &|| false)
    }

    /// Waits until no other native run of this user holds the lock at [`LOCK_PATH`] under the user's
    /// home, then holds it; gives up when `deadline` passes or `cancelled()` is true, checked before
    /// every attempt, mirroring `Queue::acquire_unless`. A lock another process died holding is free:
    /// the kernel dropped it.
    ///
    /// Errors: `refused` with key `setup` when the home or the lock file cannot be resolved or
    /// opened; `refused` (no key) when the deadline passed or the caller cancelled.
    fn take_until(
        deadline: Option<Instant>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<RunLock, Refusal> {
        let home = user_home().ok_or_else(|| {
            setup_refusal("the user's home directory cannot be resolved".to_owned())
        })?;
        let path = home.join(LOCK_PATH);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| setup_refusal(format!("create {}: {e}", dir.display())))?;
        }
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .map_err(|e| setup_refusal(format!("open {}: {e}", path.display())))?;
        loop {
            if cancelled() {
                return Err(Refusal::unkeyed(
                    "cancelled while waiting for the native lock".to_owned(),
                ));
            }
            match f.try_lock() {
                Ok(()) => return Ok(RunLock { _file: f }),
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(setup_refusal(format!("lock {}: {e}", path.display())));
                }
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(Refusal::unkeyed(
                    "the native lock was still held by another run when the wait ended".to_owned(),
                ));
            }
            std::thread::sleep(LOCK_POLL);
        }
    }
}

/// The lock a native stage holds between [`NativeBackend::stage_until`] and [`Backend::run`], and the run
/// directory it was taken for. At most one exists per process: the lock is exclusive per user.
struct Held {
    _lock: RunLock,
    root: PathBuf,
    /// Which [`NativeStage`] took it, so a stage dropped later never releases another's lock.
    token: u64,
}

/// A stage built by [`NativeBackend::stage_until`]. It derefs to its [`Stage`], so `&native_stage` is what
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

    /// Runs `run` in `stage`, which must come from [`NativeBackend::stage_until`] on this backend and not have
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
        let _held = {
            let mut h = held();
            if h.as_ref().map(|h| h.root.as_path()) != Some(stage.root())
                || stage.root().parent() != Some(self.work_root().as_path())
            {
                return Err(Refusal::unkeyed(
                    "a native run needs a stage from NativeBackend::stage_until on the same backend, not yet run: only that one was built under the native lock".to_owned(),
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
        let path_of = container_path_fn().ok_or_else(missing_spi)?;
        let ours = our_containers()?;
        let cwd = stage.cwd(run.cwd.as_deref());
        let program = resolve_program(&run.argv[0], &cwd, stage.root())?;
        let mut cmd = Command::new(&launcher);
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
                truncated: out_cut || err_cut || files_cut,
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
        let off = entitlements(NetworkProfile::Offline, w, &r);
        assert!(off.contains("app-sandbox") && !off.contains("network.client"));
        assert!(off.contains("<string>/opt/homebrew/</string>"));
        assert!(off.contains("<string>/w/</string>"));
        let client = entitlements(NetworkProfile::NetClient, w, &r);
        assert!(client.contains("network.client") && !client.contains("network.server"));
        let server = entitlements(NetworkProfile::NetServer, w, &r);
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
            &[],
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

    /// What a run leaves in `Data/Library` — a cache, a preference, a new directory, a link of its own,
    /// a skeleton link swapped for one to elsewhere — never reaches the next run, while the links
    /// `containermanagerd` made into the user's `Library`, and whatever any link points at, are kept.
    #[test]
    fn a_container_library_is_reset_to_its_skeleton_following_no_link() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;
        let t = tempfile::tempdir().unwrap();
        let outside = t.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("canary"), "keep").unwrap();
        let data = t.path().join("Data");
        let lib = data.join("Library");
        for d in LIBRARY_SKELETON {
            std::fs::create_dir_all(lib.join(d)).unwrap();
        }
        symlink("../../../../Keychains", lib.join("Keychains")).unwrap();
        symlink(
            "../../../../../Preferences/com.apple.security.plist",
            lib.join("Preferences/com.apple.security.plist"),
        )
        .unwrap();
        // What a run left.
        std::fs::write(lib.join("Caches/cache.db"), "x").unwrap();
        std::fs::create_dir_all(lib.join("Caches/tool/deep")).unwrap();
        std::fs::write(lib.join("Preferences/tool.plist"), "x").unwrap();
        std::fs::write(lib.join("note"), "x").unwrap();
        std::fs::create_dir(lib.join("WebKit")).unwrap();
        symlink(&outside, lib.join("Fonts")).unwrap();
        symlink(&outside, lib.join("Logs/out")).unwrap();
        symlink("../../../../../Caches/elsewhere", lib.join("Caches/odd")).unwrap();
        std::fs::write(lib.join("Images/kept.png"), "x").unwrap();
        // Frozen so that what is inside could not be removed: a flag on `Library` and on a skeleton
        // directory, an ACL denying deletion on another, a mode that denies the owner on a third.
        let sh = |cmd: &str| {
            let st = Command::new("/bin/sh").arg("-c").arg(cmd).status().unwrap();
            assert!(st.success(), "{cmd}");
        };
        let q = |p: &Path| format!("'{}'", p.display());
        sh(&format!("/usr/bin/chflags uchg {}", q(&lib.join("Caches"))));
        sh(&format!(
            "/bin/chmod +a 'everyone deny delete_child' {}",
            q(&lib.join("Logs"))
        ));
        sh(&format!("/bin/chmod 000 {}", q(&lib.join("Images"))));
        sh(&format!("/usr/bin/chflags uchg {}", q(&lib)));

        clean_containers(
            &[data.as_os_str().as_bytes().to_vec()],
            &t.path().join("links.json"),
        )
        .unwrap();

        let mut names = crate::stage::names_in(&lib).unwrap();
        names.sort();
        let mut want: Vec<String> = LIBRARY_SKELETON.iter().map(|s| s.to_string()).collect();
        want.push("Keychains".to_owned());
        want.sort();
        assert_eq!(names, want);
        for d in LIBRARY_SKELETON.iter().filter(|d| **d != "Preferences") {
            assert!(
                crate::stage::names_in(&lib.join(d)).unwrap().is_empty(),
                "{d}"
            );
        }
        assert_eq!(
            crate::stage::names_in(&lib.join("Preferences")).unwrap(),
            ["com.apple.security.plist"]
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("canary")).unwrap(),
            "keep"
        );
    }

    /// A `Data` with a skeleton `Library` (two mirror links, the skeleton directories) and leftovers in
    /// `Library/` and `Library/Caches/`.
    fn library_with_leftovers(root: &Path) -> PathBuf {
        use std::os::unix::fs::symlink;
        let lib = root.join("Data/Library");
        for d in LIBRARY_SKELETON {
            std::fs::create_dir_all(lib.join(d)).unwrap();
        }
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

    /// Asserts `Library` under `data` is back to the skeleton `library_with_leftovers` made.
    fn assert_skeleton(data: &Path) {
        let lib = data.join("Library");
        let mut names = crate::stage::names_in(&lib).unwrap();
        names.sort();
        let mut want: Vec<String> = LIBRARY_SKELETON.iter().map(|s| s.to_string()).collect();
        want.push("Keychains".to_owned());
        want.sort();
        assert_eq!(names, want);
        for d in LIBRARY_SKELETON {
            assert!(
                crate::stage::names_in(&lib.join(d)).unwrap().is_empty(),
                "{d}"
            );
        }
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
            let cleaned = clean_containers(
                &[data.as_os_str().as_bytes().to_vec()],
                &t.path().join("links.json"),
            );
            // Whatever happened, the tempdir must be removable.
            sh(&format!(
                "/bin/chmod -R -N '{lib}' 2>/dev/null; /bin/chmod -R u+rwx '{lib}'"
            ));
            cleaned.unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert_skeleton(&data);
        }
    }

    /// A symlink a run plants in the form of the container's own — a mirror of the user's `Library` —
    /// still carries its name to the next run, and enough of them pile up without bound: only the
    /// links recorded the first time the container was seen survive, and a skeleton directory swapped
    /// for such a link is a directory again.
    #[test]
    fn a_planted_mirror_link_does_not_survive_the_reset() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;
        let t = tempfile::tempdir().unwrap();
        let data = library_with_leftovers(t.path());
        let lib = data.join("Library");
        let record = t.path().join("links.json");
        let ours = [data.as_os_str().as_bytes().to_vec()];
        clean_containers(&ours, &record).unwrap();
        assert_skeleton(&data);

        symlink("../../../../payload-1", lib.join("payload-1")).unwrap();
        for i in 0..50 {
            symlink(
                format!("../../../../../Preferences/p{i}"),
                lib.join(format!("Preferences/p{i}")),
            )
            .unwrap();
        }
        std::fs::remove_dir(lib.join("Caches")).unwrap();
        symlink("../../../../Caches", lib.join("Caches")).unwrap();
        clean_containers(&ours, &record).unwrap();
        assert_skeleton(&data);
        assert!(
            lib.join("Caches").symlink_metadata().unwrap().is_dir(),
            "Caches is a directory again"
        );
    }

    /// The first record of a container a run already used keeps only the links born with its
    /// `Library`: one planted later is not mistaken for the container's own.
    #[test]
    fn the_first_record_keeps_only_links_born_with_the_library() {
        use std::os::unix::fs::symlink;
        let t = tempfile::tempdir().unwrap();
        let data = library_with_leftovers(t.path());
        let lib = data.join("Library");
        // A whole second later, so the birth times differ.
        std::thread::sleep(Duration::from_millis(1100));
        symlink("../../../../payload", lib.join("payload")).unwrap();
        let links = crate::stage::original_mirror_links(&data, &LIBRARY_SKELETON, 0).unwrap();
        assert_eq!(links.into_iter().collect::<Vec<_>>(), ["Keychains"]);
    }

    #[test]
    fn a_links_record_that_cannot_be_parsed_refuses_naming_it() {
        let t = tempfile::tempdir().unwrap();
        let record = t.path().join("links.json");
        std::fs::write(&record, "not json").unwrap();
        let err = read_links_record(&record).unwrap_err();
        assert_eq!(err.key.as_deref(), Some("setup"));
        assert!(err.reason.contains("links.json"), "{err:?}");
        assert!(
            read_links_record(&t.path().join("none.json"))
                .unwrap()
                .is_empty()
        );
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

            let cleaned = clean_containers(
                &[data.as_os_str().as_bytes().to_vec()],
                &t.path().join("links.json"),
            );
            sh(&format!(
                "/bin/chmod -R -N '{0}' 2>/dev/null; /bin/chmod -R u+rwx '{0}'",
                data.display()
            ));
            cleaned.unwrap_or_else(|e| panic!("{target}: {e:?}"));
            let mut top = crate::stage::names_in(&data).unwrap();
            top.sort();
            assert_eq!(top, ["Documents", "Library", "tmp"], "{target}");
            for d in ["tmp", "Documents"] {
                assert!(
                    crate::stage::names_in(&data.join(d)).unwrap().is_empty(),
                    "{target}: {d} kept something"
                );
            }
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

    fn rig() -> Rig {
        let tmp = tempfile::tempdir().unwrap();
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
        sign_launchers(&built, &data, &[PathBuf::from("/opt/homebrew/")]).unwrap();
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
            .arg(format!("{BUNDLE_PREFIX}.offline"))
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
        let _quiet = RunLock::take().unwrap();
        survivors_unlocked()
    }

    /// [`survivors`] for a caller that already holds the lock.
    fn survivors_unlocked() -> usize {
        let ours = our_containers().expect("a home");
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
        let data = container_data(NetworkProfile::Offline).expect("HOME is set");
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
        assert!(r.outcome.truncated, "5000 files fit a cap of 100");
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
        let hb = container_data(NetworkProfile::Offline)
            .expect("a home")
            .join("Library")
            .join(format!(
                "explosive-sandbox-test-heartbeat-{}",
                std::process::id()
            ));
        let _rm = RemoveOnDrop(hb.clone());
        let _ = std::fs::remove_file(&hb);
        // The next run's stage empties `Library`, the heartbeat's name included: the test reads the
        // file through a hard link of its own, outside the container.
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
        // After the first stage (which cleans `Library`) and before any later one: whether the chain or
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
        let quiet = RunLock::take().unwrap();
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
        let id = format!("{BUNDLE_PREFIX}.zz-other-app");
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

    #[test]
    fn the_lock_wait_honours_its_deadline_and_cancellation() {
        let _held = RunLock::take().unwrap();
        let at = Instant::now();
        let err = RunLock::take_until(Some(at + Duration::from_millis(200)), &|| false)
            .err()
            .expect("the lock is held");
        assert!(err.reason.contains("still held"), "{err:?}");
        assert!(at.elapsed() < Duration::from_secs(5));
        let err = RunLock::take_until(None, &|| true)
            .err()
            .expect("cancelled");
        assert!(err.reason.contains("cancelled"), "{err:?}");
    }

    /// Class: the workload picks what survives cleanup. Flags and ACLs it sets on its own files, in the
    /// native root and in the launchers' containers (their `Library` included), must not reach the next
    /// run.
    #[test]
    fn frozen_leftovers_do_not_reach_the_next_run() {
        let rig = rig();
        let w = rig.work.display();
        let c = container_data(NetworkProfile::Offline).expect("a home");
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

    /// Class: the workload makes the native root something no run can use. A file, a symlink or a
    /// frozen directory in its place is replaced; the next run starts.
    #[test]
    fn a_native_root_the_workload_broke_does_not_refuse_the_next_run() {
        let rig = rig();
        let w = rig.work.display();
        let c = container_data(NetworkProfile::Offline).expect("a home");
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
        let _quiet = RunLock::take().unwrap();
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
        let ours = our_containers().unwrap();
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
        let _quiet = RunLock::take().unwrap();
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
