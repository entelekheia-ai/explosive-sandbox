// SPDX-License-Identifier: Apache-2.0
//! The macos-native backend: the command runs under App Sandbox through a launcher signed for its
//! network profile, in an APFS clone of the project. The memory ceiling is soft — a watcher sums the
//! physical footprint of every process in the launchers' sandbox containers and kills them all past
//! it — and the tree stays `best-effort` and `pids` `none` because the sandbox bounds neither.
//!
//! Every process whose sandbox container is one of the launchers' belongs to the run, whatever group
//! or parent it has: a native run takes an exclusive lock for its whole duration, sweeps those
//! processes before and after the command, and refuses when one survives.

use std::ffi::CStr;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use libproc::pid_rusage::{RUsageInfoV4, pidrusage};
use libproc::processes::{ProcFilter, pids_by_type};

use super::{Backend, RunReport};
use crate::policy::{Refusal, ResolvedRun};
use crate::spec::{BackendId, NetworkProfile};
use crate::stage::Stage;
use crate::verdict::{
    Enforced, FilesystemEnforcement, NetworkEnforcement, Observations, RunOutcome, Strength,
    TreeEnforcement,
};

/// The bundle id prefix the launchers' embedded `Info.plist` carries; see `launcher/launcher.c`.
pub const BUNDLE_PREFIX: &str = "local.explosive-sandbox";
/// How often the watcher samples the group's footprint.
const SAMPLE: Duration = Duration::from_millis(50);
/// What every path inside a launcher's sandbox container contains.
const CONTAINER_MARK: &str = "/Library/Containers/local.explosive-sandbox.";
/// Rounds of kill-then-look a sweep makes before it reports survivors.
const SWEEP_ROUNDS: u32 = 50;
/// The pause between sweep rounds.
const SWEEP_PAUSE: Duration = Duration::from_millis(10);
/// How long the output readers get to finish after the sweep.
const READER_DEADLINE: Duration = Duration::from_secs(2);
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
/// ad-hoc with its profile's entitlements. `work_root` gets the read-write exception;
/// `runtime_prefixes` (absolute, ending in `/`) get read-only ones. Called by `setup`.
pub fn sign_launchers(
    unsigned_dir: &Path,
    data_dir: &Path,
    work_root: &Path,
    runtime_prefixes: &[PathBuf],
) -> Result<(), Refusal> {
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
fn resolve_program(arg0: &str, cwd: &Path) -> Result<PathBuf, Refusal> {
    let candidate = if arg0.starts_with('/') {
        Some(PathBuf::from(arg0))
    } else if arg0.contains('/') {
        Some(cwd.join(arg0))
    } else {
        SANDBOX_PATH
            .split(':')
            .map(|d| Path::new(d).join(arg0))
            .find(|p| is_executable(p))
    };
    match candidate {
        Some(p) if is_executable(&p) => Ok(p),
        _ => Err(Refusal::unkeyed(format!(
            "program {arg0:?} not found or not executable (PATH {SANDBOX_PATH})"
        ))),
    }
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// A finished reader's bytes and whether the cap cut any.
type Captured = (Vec<u8>, bool);

/// Reads a stream to its end on a thread, keeping at most `cap` bytes; the receiver gets the bytes and
/// a flag saying bytes were dropped.
fn capped_reader<R: Read + Send + 'static>(mut r: R, cap: u64) -> Receiver<Captured> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut cut = false;
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = cap.saturating_sub(kept.len() as u64) as usize;
                    if n > room {
                        cut = true;
                    }
                    kept.extend_from_slice(&buf[..n.min(room)]);
                }
            }
        }
        tx.send((kept, cut)).ok();
    });
    rx
}

/// Waits for a reader up to `READER_DEADLINE`; a reader that does not finish (something still holds
/// the pipe) yields what is known, nothing, flagged as cut.
fn collect(rx: &Receiver<Captured>) -> Captured {
    match rx.recv_timeout(READER_DEADLINE) {
        Ok(c) => c,
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => (Vec::new(), true),
    }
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

/// Every process of this user whose sandbox container is one of the launchers'.
fn container_pids(path_of: ContainerPathFn) -> Vec<libc::pid_t> {
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let Ok(pids) = pids_by_type(ProcFilter::ByUID { uid }) else {
        return Vec::new();
    };
    pids.into_iter()
        .map(|p| p as libc::pid_t)
        .filter(|&pid| {
            let mut buf = [0 as libc::c_char; 1024];
            // SAFETY: `buf` is writable for the length passed.
            let rc = unsafe { path_of(pid, buf.as_mut_ptr(), buf.len()) };
            // SAFETY: on success the SPI wrote a NUL-terminated string into `buf`.
            rc == 0
                && unsafe { CStr::from_ptr(buf.as_ptr()) }
                    .to_string_lossy()
                    .contains(CONTAINER_MARK)
        })
        .collect()
}

fn kill_all(pids: &[libc::pid_t]) {
    for &pid in pids {
        // SAFETY: plain syscall; a process that is already gone returns ESRCH, which is fine.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
        }
    }
}

/// SIGKILLs every process in the launchers' containers, again and again until none is left, for at
/// most `SWEEP_ROUNDS` rounds. Returns how many were still there at the end.
fn sweep(path_of: ContainerPathFn) -> usize {
    for _ in 0..SWEEP_ROUNDS {
        let pids = container_pids(path_of);
        if pids.is_empty() {
            return 0;
        }
        kill_all(&pids);
        std::thread::sleep(SWEEP_PAUSE);
    }
    container_pids(path_of).len()
}

/// The summed physical footprint of `pids`, in bytes.
fn footprint(pids: &[libc::pid_t]) -> u64 {
    pids.iter()
        .filter_map(|&pid| pidrusage::<RUsageInfoV4>(pid).ok())
        .map(|u| u.ri_phys_footprint)
        .sum()
}

fn kill_group(pgid: u32) {
    // SAFETY: plain syscall; a group that is already gone returns ESRCH, which is fine.
    unsafe {
        libc::killpg(pgid as libc::pid_t, libc::SIGKILL);
    }
}

/// The `Data` directory of the container of launcher `p`, under the user's home.
fn container_data(p: NetworkProfile) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        Path::new(&home)
            .join("Library/Containers")
            .join(format!("{BUNDLE_PREFIX}.{}", profile_name(p)))
            .join("Data"),
    )
}

/// Removes what a previous run left in the launchers' containers: every top-level entry of `Data`
/// that `containermanagerd` did not create, and the contents of `tmp/` and `Documents/`. A tool that
/// ignores `HOME` writes there, and it must not reach the next run. Best effort: a container that
/// does not exist yet has nothing to clean.
fn clean_containers() {
    for p in PROFILES {
        let Some(data) = container_data(p) else {
            continue;
        };
        let Ok(names) = crate::stage::names_in(&data) else {
            continue;
        };
        for name in names {
            if CONTAINER_EMPTIED.contains(&name.as_str()) {
                let _ = crate::stage::empty_dir(&data.join(&name));
            } else if !CONTAINER_OWN.contains(&name.as_str()) {
                let _ = crate::stage::remove_in(&data, &name);
            }
        }
    }
}

/// The result of watching a run: how the leader ended, and what the watcher saw.
struct Watched {
    status: std::process::ExitStatus,
    timed_out: bool,
    oom: bool,
    peak: u64,
}

/// Waits for the leader, sampling the footprint of every process in the launchers' containers; past
/// the ceiling or the timeout it kills them all, and keeps killing until the leader is gone.
fn wait_watching(
    child: &mut Child,
    pgid: u32,
    path_of: ContainerPathFn,
    ceiling: u64,
    timeout: Duration,
) -> std::io::Result<Watched> {
    let start = Instant::now();
    let mut peak = 0u64;
    let (mut timed_out, mut oom) = (false, false);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Watched {
                status,
                timed_out,
                oom,
                peak,
            });
        }
        let pids = container_pids(path_of);
        let used = footprint(&pids);
        peak = peak.max(used);
        if !oom && !timed_out {
            if used > ceiling {
                oom = true;
            } else if start.elapsed() >= timeout {
                timed_out = true;
            }
        }
        if oom || timed_out {
            kill_all(&pids);
            kill_group(pgid);
        }
        std::thread::sleep(SAMPLE);
    }
}

/// Holds the exclusive lock that serialises native runs, for as long as it lives.
struct RunLock(std::fs::File);

impl RunLock {
    /// Blocks until no other native run holds `<data_dir>/native.lock`, then holds it.
    fn take(data_dir: &Path) -> Result<RunLock, Refusal> {
        let path = data_dir.join("native.lock");
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .and_then(|f| f.lock().map(|()| f))
            .map_err(|e| setup_refusal(format!("lock {}: {e}", path.display())))?;
        Ok(RunLock(f))
    }
}

impl Backend for NativeBackend {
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
            network: match run.network {
                NetworkProfile::Offline => NetworkEnforcement::Blocked,
                _ => NetworkEnforcement::Open,
            },
            filesystem: FilesystemEnforcement::Clone,
            pids: Strength::None,
            tree: TreeEnforcement::BestEffort,
        }
    }

    fn run(&self, run: &ResolvedRun, stage: &Stage) -> Result<RunReport, Refusal> {
        if let Some(k) = run.env.keys().find(|k| k.starts_with("DYLD_")) {
            return Err(Refusal::unkeyed(format!(
                "env {k} is refused on macos-native: the loader reads it before the sandbox applies"
            )));
        }
        let launcher = self.check_launcher(run.network)?;
        let path_of = container_path_fn().ok_or_else(missing_spi)?;
        let cwd = stage.cwd(run.cwd.as_deref());
        let program = resolve_program(&run.argv[0], &cwd)?;
        // One native run at a time: two would share a container, and the sweep below kills every
        // process in it.
        let _lock = RunLock::take(&self.data_dir)?;
        let survivors = sweep(path_of);
        if survivors > 0 {
            return Err(survivors_refusal("before the run", survivors));
        }
        clean_containers();
        let mut cmd = Command::new(&launcher);
        // App Sandbox resets the working directory and HOME and TMPDIR to the container's, so the
        // launcher takes the three as arguments and sets them after the sandbox applied.
        cmd.arg(&cwd)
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
        let started = Instant::now();
        let mut child = cmd
            .spawn()
            .map_err(|e| Refusal::unkeyed(format!("could not start the launcher: {e}")))?;
        let pgid = child.id();
        let cap = run.limits.output_bytes;
        let out = capped_reader(child.stdout.take().expect("piped"), cap);
        let err = capped_reader(child.stderr.take().expect("piped"), cap);
        let ceiling = run.limits.memory_mib.saturating_mul(1024 * 1024);
        let timeout = Duration::from_millis(run.limits.timeout_ms);
        let watched = wait_watching(&mut child, pgid, path_of, ceiling, timeout).map_err(|e| {
            kill_group(pgid);
            sweep(path_of);
            Refusal::unkeyed(format!("waiting for the command failed: {e}"))
        })?;
        // The leader is reaped; whatever it started and left running is still in a container.
        let survivors = sweep(path_of);
        let (stdout, out_cut) = collect(&out);
        let (stderr, err_cut) = collect(&err);
        let duration_ms = started.elapsed().as_millis() as u64;
        if survivors > 0 {
            return Err(survivors_refusal("after the run", survivors));
        }
        let (changed_files, files_cut) = stage.changed_files(cap);
        Ok(RunReport {
            observations: Observations {
                refused: false,
                timed_out: watched.timed_out,
                oom_killed: watched.oom,
                pid_limit_hit: false,
                exit_code: watched.status.code(),
                signal: watched.status.signal(),
            },
            outcome: RunOutcome {
                peak_mib: Some(watched.peak.div_ceil(1024 * 1024)),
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

fn survivors_refusal(when: &str, n: usize) -> Refusal {
    setup_refusal(format!(
        "{n} process(es) in the launchers' sandbox containers survived SIGKILL {when}: native runs are refused until they are gone"
    ))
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
        assert_eq!(resolve_program("sh", d).unwrap(), PathBuf::from("/bin/sh"));
        assert_eq!(
            resolve_program("/bin/sh", d).unwrap(),
            PathBuf::from("/bin/sh")
        );
        assert!(resolve_program("no-such-program-x", d).is_err());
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
        let work = data.join("work");
        sign_launchers(&built, &data, &work, &[PathBuf::from("/opt/homebrew/")]).unwrap();
        Rig {
            _tmp: tmp,
            backend: NativeBackend::new(data),
            work,
        }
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
            },
        }
    }

    fn go(rig: &Rig, run: &ResolvedRun, id: &str) -> Verdict {
        let stage = Stage::create(
            &rig.work,
            id,
            run.project.as_deref(),
            &run.files,
            run.cwd.as_deref(),
            run.limits.output_bytes,
        )
        .unwrap();
        let report = rig.backend.run(run, &stage).unwrap();
        Verdict::finished(
            &report.observations,
            BackendId::MacosNative,
            rig.backend.enforced(run),
            report.outcome,
        )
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
        assert_eq!(v.enforced.unwrap().network, NetworkEnforcement::Blocked);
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

    fn survivors() -> usize {
        container_pids(container_path_fn().expect("the SPI exists")).len()
    }

    fn run_in(rig: &Rig, run: &ResolvedRun, id: &str) -> (Stage, RunReport) {
        let stage = Stage::create(
            &rig.work,
            id,
            None,
            &run.files,
            run.cwd.as_deref(),
            run.limits.output_bytes,
        )
        .unwrap();
        let report = rig.backend.run(run, &stage).unwrap();
        (stage, report)
    }

    /// Class: a process escapes the run. A child in its own process group, one that outlives the
    /// leader, one that waits to write into the next run, and one that hides its memory from a
    /// group-based watcher are all still the run's.
    #[test]
    fn a_process_that_leaves_the_group_is_still_the_runs() {
        let rig = rig();

        // Outlives the leader and holds the pipes: the run ends at once and nothing is left.
        let t0 = Instant::now();
        let (_s, r) = run_in(
            &rig,
            &spec(
                &["/bin/sh", "-c", "set -m; /bin/sleep 15 & echo started"],
                None,
                512,
                1_000,
            ),
            "leaves",
        );
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
        assert_eq!(r.outcome.stdout.trim(), "started");
        assert_eq!(survivors(), 0, "a sleep outlived the run");

        // The leader waits for it: the timeout fires and kills the child in the other group.
        let t0 = Instant::now();
        let (_s, r) = run_in(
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
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
        assert_eq!(survivors(), 0, "a sleep outlived the timeout");

        // A writer that wakes after the run ends must not write into the next run.
        let w = rig.work.display();
        let script = format!(
            "set -m; ( /bin/sleep 2; echo pwned > {w}/next/injected; echo pwned > {w}/next/project/injected ) </dev/null >/dev/null 2>&1 & echo bye"
        );
        let (s1, _) = run_in(
            &rig,
            &spec(&["/bin/sh", "-c", &script], None, 512, 1_000),
            "first",
        );
        drop(s1);
        let (s2, r2) = run_in(&rig, &spec(&["/bin/sleep", "3"], None, 512, 10_000), "next");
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
        let (_s, r) = run_in(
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
        let (s1, r1) = run_in(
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
        let (_s2, r2) = run_in(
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
        let t0 = Instant::now();
        let (_s, r) = run_in(&rig, &run, "hostile");
        assert_eq!(r.observations.exit_code, Some(0), "{}", r.outcome.stderr);
        assert!(r.outcome.truncated, "5000 files fit a cap of 100");
        let bytes: usize = r.outcome.changed_files.iter().map(|c| c.path.len()).sum();
        assert!(bytes <= 100, "{bytes} bytes of paths");
        assert!(rss().saturating_sub(before) < 256 << 20, "host memory grew");
        assert!(t0.elapsed() < Duration::from_secs(60));
    }
}
