// SPDX-License-Identifier: Apache-2.0
//! The macos-native backend: the command runs under App Sandbox through a launcher signed for its
//! network profile, in an APFS clone of the project. The memory ceiling is soft — a watcher sums the
//! process group's physical footprint and kills the group past it — and a process that leaves the
//! group escapes the watcher, which is why `enforced.tree` says `best-effort` and `pids` says `none`.

use std::io::Read;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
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
        if ok {
            Ok(bin)
        } else {
            Err(setup_refusal(format!(
                "the {} launcher fails codesign --verify: run `setup` again",
                profile_name(p)
            )))
        }
    }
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

/// Reads a stream to its end, keeping at most `cap` bytes; the flag says bytes were dropped.
fn capped_reader<R: Read + Send + 'static>(mut r: R, cap: u64) -> JoinHandle<(Vec<u8>, bool)> {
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
        (kept, cut)
    })
}

/// The summed physical footprint of every process in group `pgid`, in bytes.
fn group_footprint(pgid: u32) -> u64 {
    let Ok(pids) = pids_by_type(ProcFilter::ByProgramGroup { pgrpid: pgid }) else {
        return 0;
    };
    pids.iter()
        .filter_map(|&pid| pidrusage::<RUsageInfoV4>(pid as i32).ok())
        .map(|u| u.ri_phys_footprint)
        .sum()
}

fn kill_group(pgid: u32) {
    // SAFETY: plain syscall; a group that is already gone returns ESRCH, which is fine.
    unsafe {
        libc::killpg(pgid as libc::pid_t, libc::SIGKILL);
    }
}

fn wait_watching(
    child: &mut Child,
    pgid: u32,
    ceiling: u64,
    timeout: Duration,
) -> std::io::Result<(std::process::ExitStatus, bool, bool, u64)> {
    let start = Instant::now();
    let mut peak = 0u64;
    let (mut timed_out, mut oom) = (false, false);
    loop {
        if let Some(status) = child.try_wait()? {
            // Sweep anything the command left behind in its group.
            kill_group(pgid);
            return Ok((status, timed_out, oom, peak));
        }
        let used = group_footprint(pgid);
        peak = peak.max(used);
        if !oom && !timed_out {
            if used > ceiling {
                oom = true;
                kill_group(pgid);
            } else if start.elapsed() >= timeout {
                timed_out = true;
                kill_group(pgid);
            }
        }
        std::thread::sleep(SAMPLE);
    }
}

impl Backend for NativeBackend {
    fn id(&self) -> BackendId {
        BackendId::MacosNative
    }

    fn probe(&self) -> Result<(), Refusal> {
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
        let cwd = stage.cwd(run.cwd.as_deref());
        let program = resolve_program(&run.argv[0], &cwd)?;
        let mut cmd = Command::new(&launcher);
        // App Sandbox resets the working directory to the container's, so the launcher takes it as
        // its first argument and changes into it after the sandbox applied.
        cmd.arg(&cwd)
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
        let (status, timed_out, oom_killed, peak) =
            wait_watching(&mut child, pgid, ceiling, timeout).map_err(|e| {
                kill_group(pgid);
                Refusal::unkeyed(format!("waiting for the command failed: {e}"))
            })?;
        let duration_ms = started.elapsed().as_millis() as u64;
        let (stdout, out_cut) = out.join().unwrap_or_default();
        let (stderr, err_cut) = err.join().unwrap_or_default();
        let (changed_files, files_cut) = stage.changed_files(cap);
        Ok(RunReport {
            observations: Observations {
                refused: false,
                timed_out,
                oom_killed,
                pid_limit_hit: false,
                exit_code: status.code(),
                signal: status.signal(),
            },
            outcome: RunOutcome {
                peak_mib: Some(peak.div_ceil(1024 * 1024)),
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
}
