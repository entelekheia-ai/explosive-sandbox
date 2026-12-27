// SPDX-License-Identifier: Apache-2.0
//! `setup`: prepares a machine to run the sandbox. Idempotent; each step reports one line.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::backend::Backend;
use crate::backend::container::{ContainerBackend, container_command, installed_container};
use crate::backend::native::sign_launchers;
use crate::data;
use crate::policy::{MAX_POLICY_BYTES, Policy};
use crate::program::Container;

/// The read-only prefixes the launchers are signed with: where Homebrew keeps its tools, which the
/// native backend's `PATH` includes.
const RUNTIME_PREFIXES: [&str; 1] = ["/opt/homebrew/"];

/// What one `setup` step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// `false` when the step could not do what it is for.
    pub ok: bool,
    /// The one line printed for it.
    pub line: String,
}

impl Step {
    /// A successful step with its line.
    pub fn ok(line: impl Into<String>) -> Step {
        Step {
            ok: true,
            line: format!("ok: {}", line.into()),
        }
    }

    /// A failed step with its line.
    pub fn failed(line: impl Into<String>) -> Step {
        Step {
            ok: false,
            line: format!("FAILED: {}", line.into()),
        }
    }
}

/// Prepares the machine, in order, and returns one [`Step`] per step; the caller exits non-zero when
/// any is not `ok`.
///
/// 1. Creates the data directory `data` and its layout, mode 0700.
/// 2. Writes the default `policy.json` only when absent; an existing one is never touched. With
///    `adopt_from`, a directory this program used before, its `policy.json` is copied instead, byte
///    for byte and mode 0600, when `data` has none; a directory or policy that does not exist there
///    leaves the default, and a policy there that differs from the one kept is named. The step fails, and no default is written in its place, when `adopt_from`
///    is relative, or when its policy is a link, is not a regular file of the effective user, is
///    writable by group or others, is larger than 1 MiB, is not a valid policy, or cannot be copied.
/// 3. Signs the launchers from `launchers` (the unsigned builds of `scripts/build-launchers.sh`) with
///    `sign_launchers`. Without `launchers`, the ones of the app this executable is in are signed; in none, already signed ones are left alone and none is a skipped
///    step, not a failure: the default policy allows only the container backend.
/// 4. Says which `container` program is used and whether Apple signed it. It fails when there is none or its signature is
///    not valid, and the two steps after it then fail too.
/// 5. Checks the container system and the policy's default image; with `pull`, pulls the image first.
///    A system that is not running is reported, never started.
/// 6. Checks that the init image `container` boots every VM from (`vminit.image` of its system
///    properties) is present; with `pull`, pulls it when it is not. Without it the first container run
///    fetches it itself, which can outlast the run's timeout. Only with `pull`, like the default image:
///    a pull is a network fetch the user did not ask for.
///
/// A step that cannot run stops nothing before it; the steps after step 1 are skipped only when the
/// data directory could not be created, or when it, its `policy.json` or its `launchers/` belongs to
/// another user or is writable by group or others (the one failed step names the path).
pub fn setup(
    data: &Path,
    launchers: Option<&Path>,
    pull: bool,
    adopt_from: Option<&Path>,
) -> Vec<Step> {
    let data = match data::create_layout(data) {
        Ok(d) => d,
        Err(e) => {
            return vec![Step::failed(format!(
                "data directory {}: {e}",
                data.display()
            ))];
        }
    };
    // An existing directory keeps its mode, so a loose one must be caught here, before the policy and
    // the signed launchers are put in it.
    if let Err(refusal) = data::check_private(&data) {
        return vec![Step::failed(format!("data directory {}", refusal.reason))];
    }
    let mut steps = vec![Step::ok(format!("data directory {}", data.display()))];
    steps.push(policy(&data, adopt_from));
    steps.push(sign(&data, launchers));
    steps.push(program(installed_container()));
    steps.push(container(&data, pull));
    steps.push(init_image(pull));
    steps
}

/// The policy step: the one adopted from `adopt_from`, else the default, else the one already there.
fn policy(data: &Path, adopt_from: Option<&Path>) -> Step {
    match adopt_from.map(|from| adopt_policy(data, from)) {
        Some(Ok(Some(step))) => step,
        None => write_policy(data),
        Some(Ok(None)) => {
            let mut step = write_policy(data);
            if let Some(note) = adopt_from.and_then(|from| not_adopted(data, from)) {
                step.line.push_str(&note);
            }
            step
        }
        Some(Err(why)) => Step::failed(format!("policy not adopted: {why}")),
    }
}

/// Copies `from`'s `policy.json` into `data`. `None` when there is nothing to copy: `data` has a
/// policy, or `from` has none.
fn adopt_policy(data: &Path, from: &Path) -> Result<Option<Step>, String> {
    if !from.is_absolute() {
        return Err(format!(
            "--adopt-policy-from {} must be an absolute path",
            from.display()
        ));
    }
    let dest = data::policy_path(data);
    // [`not_adopted`] says what is in `from`.
    if dest.symlink_metadata().is_ok() {
        return Ok(None);
    }
    let source = data::policy_path(from);
    let refuse = |why: String| {
        format!(
            "{} {why}; fix or remove it and run setup again",
            source.display()
        )
    };
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    let Some(bytes) = data::read_private(&source, me, MAX_POLICY_BYTES).map_err(refuse)? else {
        return Ok(None);
    };
    serde_json::from_slice::<Policy>(&bytes)
        .map_err(|e| e.to_string())
        .and_then(|p| p.validate().map_err(|r| r.reason))
        .map_err(|e| refuse(format!("is not a valid policy: {e}")))?;
    match create_whole(&dest, &bytes) {
        Ok(()) => Ok(Some(Step::ok(format!(
            "adopted the policy {} into {}",
            source.display(),
            dest.display()
        )))),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(format!("{} cannot be written: {e}", dest.display())),
    }
}

/// What the user should know when nothing was copied from `from`: it holds a policy other than the one
/// in use, whose limits and masks therefore do not apply, or it holds none and a default was written.
/// `None` when the two are the same.
fn not_adopted(data: &Path, from: &Path) -> Option<String> {
    let source = data::policy_path(from);
    if source.symlink_metadata().is_err() {
        return Some(format!("; there is no policy in {}", from.display()));
    }
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    let read = |path: &Path| {
        data::read_private(path, me, MAX_POLICY_BYTES)
            .ok()
            .flatten()
    };
    let same = read(&source).is_some_and(|old| read(&data::policy_path(data)) == Some(old));
    (!same).then(|| {
        format!(
            "; {} is different and is NOT in use: copy by hand what you need from it",
            source.display()
        )
    })
}

/// Creates `path` holding `bytes`, mode 0600, whole or not at all: it fails with `AlreadyExists`
/// rather than replace a file, and a failure part way leaves nothing at `path`.
fn create_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // Written beside it and linked into place: a link, unlike a rename, never replaces its target.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let temp = path.with_file_name(format!(".policy.json.{}.{nanos}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    let linked = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::hard_link(&temp, path));
    // Best effort: a leftover temporary file is never read as a policy.
    let _ = std::fs::remove_file(&temp);
    linked
}

fn write_policy(data: &Path) -> Step {
    let path = data::policy_path(data);
    let text = serde_json::to_string_pretty(&Policy::default()).expect("a policy serializes");
    let created = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut f| writeln!(f, "{text}"));
    match created {
        Ok(()) => Step::ok(format!("wrote the default policy {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Step::ok(format!("policy {} kept as it is", path.display()))
        }
        Err(e) => Step::failed(format!("policy {}: {e}", path.display())),
    }
}

/// The launchers that came with the executable `exe`, a link or not: in an app, `Contents/Helpers/launchers`, beside the
/// `MacOS` it is in. `None` when there are none there, as for a binary built by Cargo.
fn bundled_launchers(exe: &Path) -> Option<PathBuf> {
    let exe = exe.canonicalize().ok()?;
    let contents = exe
        .parent()
        .filter(|d| d.file_name().is_some_and(|name| name == "MacOS"))?
        .parent()?;
    Some(contents.join("Helpers/launchers")).filter(|d| d.is_dir())
}

fn sign(data: &Path, launchers: Option<&Path>) -> Step {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| bundled_launchers(&exe));
    let Some(dir) = launchers.or(bundled.as_deref()) else {
        let present = data.join("launchers").join("offline").is_file();
        return Step::ok(if present {
            "launchers already signed; pass --launchers <dir> to sign them again"
        } else {
            "launchers skipped: no --launchers <dir> (build them with scripts/build-launchers.sh); the macos-native backend stays unavailable"
        });
    };
    let prefixes: Vec<PathBuf> = RUNTIME_PREFIXES.iter().map(PathBuf::from).collect();
    match sign_launchers(dir, data, &prefixes) {
        Ok(()) => Step::ok(format!(
            "signed the launchers from {} into {}",
            dir.display(),
            data.join("launchers").display()
        )),
        Err(r) => Step::failed(format!("launchers: {}", r.reason)),
    }
}

/// The step that says which `container` was `found`, or why none is used.
fn program(found: Result<Container, String>) -> Step {
    match found {
        Ok(c) if c.signed_by_apple => Step::ok(format!(
            "container program {}, signed by Apple",
            c.path.display()
        )),
        Ok(c) => Step::ok(format!(
            "container program {}, with a valid signature that is not Apple's",
            c.path.display()
        )),
        Err(why) => Step::failed(format!("container program: {why}")),
    }
}

fn container(data: &Path, pull: bool) -> Step {
    let image = Policy::load(&data::policy_path(data))
        .map(|p| p.images.default)
        .unwrap_or_else(|_| Policy::default().images.default);
    if pull {
        match container_cli(&["image", "pull", &image]) {
            Ok(o) if o.status.success() => {}
            Ok(o) => {
                return Step::failed(format!(
                    "pulling image {image}: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                ));
            }
            Err(e) => return Step::failed(format!("pulling image {image}: {e}")),
        }
    }
    match ContainerBackend::new(image.clone()).probe() {
        Ok(()) => Step::ok(format!("container system running, image {image} present")),
        Err(r) => Step::failed(format!(
            "container: {}{}",
            r.reason,
            pull_hint(pull, &r.reason)
        )),
    }
}

/// `--pull` fetches images; it cannot start a stopped container system, so it is offered only when
/// an image is what the probe found missing.
fn pull_hint(pull: bool, reason: &str) -> &'static str {
    if pull || !reason.starts_with("image ") {
        ""
    } else {
        " (or run setup --pull)"
    }
}

/// The init image the container system is configured to boot its VMs from, read from
/// `container system property list --format json` (`vminit.image`).
fn parse_init_image(properties: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(properties).ok()?;
    let image = v.get("vminit")?.get("image")?.as_str()?.trim();
    (!image.is_empty()).then(|| image.to_owned())
}

/// Runs `container <args>`; the error says what kept it from running.
fn container_cli(args: &[&str]) -> Result<std::process::Output, String> {
    container_command()?
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run `container {}`: {e}", args.join(" ")))
}

fn init_image(pull: bool) -> Step {
    init_image_with(pull, &container_cli)
}

/// [`init_image`] with `cli` standing for `container <args>`.
fn init_image_with(
    pull: bool,
    cli: &dyn Fn(&[&str]) -> Result<std::process::Output, String>,
) -> Step {
    let image = match cli(&["system", "property", "list", "--format", "json"]) {
        Ok(o) if o.status.success() => {
            match parse_init_image(&String::from_utf8_lossy(&o.stdout)) {
                Some(image) => image,
                None => {
                    return Step::failed(
                        "init image: `container system property list` names no vminit.image",
                    );
                }
            }
        }
        Ok(o) => {
            return Step::failed(format!(
                "init image: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ));
        }
        Err(e) => return Step::failed(format!("init image: {e}")),
    };
    // `image inspect` succeeds for an image the store holds (it prints nothing of an infrastructure
    // image like this one) and fails with "image not found" otherwise.
    let present = || cli(&["image", "inspect", &image]).is_ok_and(|o| o.status.success());
    if present() {
        return Step::ok(format!("init image {image} present"));
    }
    if !pull {
        return Step::failed(format!(
            "init image {image} is not present, and the first container run would fetch it: run setup --pull"
        ));
    }
    match cli(&["image", "pull", &image]) {
        Ok(o) if o.status.success() && present() => Step::ok(format!("pulled init image {image}")),
        Ok(o) => Step::failed(format!(
            "pulling init image {image}: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => Step::failed(format!("pulling init image {image}: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_step_says_which_one_and_who_signed_it() {
        let step = |signed_by_apple| {
            program(Ok(Container {
                path: "/somewhere/container".into(),
                signed_by_apple,
            }))
        };
        for (signed_by_apple, says) in [(true, "signed by Apple"), (false, "not Apple's")] {
            let step = step(signed_by_apple);
            assert!(step.ok && step.line.contains(says), "{step:?}");
            assert!(step.line.contains("/somewhere/container"), "{step:?}");
        }
        let failed = program(Err("its signature is not valid".into()));
        assert!(
            !failed.ok && failed.line.contains("not valid"),
            "{failed:?}"
        );
    }

    #[test]
    fn pull_is_offered_only_for_a_missing_image() {
        let missing =
            "image alpine is not present locally: pull it with `container image pull alpine`";
        let stopped = "the container system is not running (it stops at every logout and restart)";
        assert_eq!(pull_hint(false, missing), " (or run setup --pull)");
        assert_eq!(pull_hint(true, missing), "");
        assert_eq!(pull_hint(false, stopped), "");
    }

    #[test]
    fn the_policy_is_written_once_and_never_overwritten() {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("d")).unwrap();
        assert!(write_policy(&data).line.contains("wrote"));
        std::fs::write(data::policy_path(&data), "mine").unwrap();
        assert!(write_policy(&data).line.contains("kept"));
        assert_eq!(
            std::fs::read_to_string(data::policy_path(&data)).unwrap(),
            "mine"
        );
    }

    #[test]
    fn a_copy_never_replaces_a_file_and_leaves_no_temporary_one() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("policy.json");
        create_whole(&path, b"first").unwrap();
        let e = create_whole(&path, b"second").unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_default_policy_it_writes_loads() {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("d")).unwrap();
        write_policy(&data);
        Policy::load(&data::policy_path(&data)).unwrap();
    }

    #[test]
    fn the_init_image_is_read_from_the_system_properties() {
        let props = r#"{"kernel":{"url":"k"},"vminit":{"image":"ghcr.io/apple/containerization/vminit:0.54.0"}}"#;
        assert_eq!(
            parse_init_image(props).as_deref(),
            Some("ghcr.io/apple/containerization/vminit:0.54.0")
        );
        for bad in [
            "",
            "not json",
            "{}",
            r#"{"vminit":{}}"#,
            r#"{"vminit":{"image":""}}"#,
            r#"{"vminit":{"image":7}}"#,
        ] {
            assert_eq!(parse_init_image(bad), None, "{bad}");
        }
    }

    /// A fake `container`: the system properties name `vminit:1`, `image inspect` succeeds once the
    /// image is present, and `image pull` makes it present when `pull_works`. Records every call.
    struct FakeCli {
        present: std::cell::Cell<bool>,
        pull_works: bool,
        calls: std::cell::RefCell<Vec<String>>,
    }

    impl FakeCli {
        fn new(present: bool, pull_works: bool) -> FakeCli {
            FakeCli {
                present: std::cell::Cell::new(present),
                pull_works,
                calls: std::cell::RefCell::new(Vec::new()),
            }
        }

        fn run(&self, args: &[&str]) -> Result<std::process::Output, String> {
            use std::os::unix::process::ExitStatusExt;
            self.calls.borrow_mut().push(args.join(" "));
            let out = |ok: bool, stdout: &str| std::process::Output {
                status: std::process::ExitStatus::from_raw(if ok { 0 } else { 256 }),
                stdout: stdout.as_bytes().to_vec(),
                stderr: if ok {
                    Vec::new()
                } else {
                    b"it failed".to_vec()
                },
            };
            Ok(match args {
                ["system", "property", "list", ..] => {
                    out(true, r#"{"vminit":{"image":"vminit:1"}}"#)
                }
                ["image", "inspect", _] => out(self.present.get(), "[]"),
                ["image", "pull", _] => {
                    self.present.set(self.pull_works);
                    out(self.pull_works, "")
                }
                _ => out(false, ""),
            })
        }

        fn pulled(&self) -> bool {
            self.calls
                .borrow()
                .iter()
                .any(|c| c.starts_with("image pull"))
        }
    }

    #[test]
    fn a_present_init_image_is_never_pulled() {
        for pull in [false, true] {
            let cli = FakeCli::new(true, true);
            let step = init_image_with(pull, &|a| cli.run(a));
            assert!(
                step.ok && step.line.contains("vminit:1 present"),
                "{step:?}"
            );
            assert!(!cli.pulled());
        }
    }

    #[test]
    fn a_missing_init_image_is_pulled_only_with_pull() {
        let cli = FakeCli::new(false, true);
        let step = init_image_with(false, &|a| cli.run(a));
        assert!(!step.ok && step.line.contains("setup --pull"), "{step:?}");
        assert!(!cli.pulled());

        let cli = FakeCli::new(false, true);
        let step = init_image_with(true, &|a| cli.run(a));
        assert!(
            step.ok && step.line.contains("pulled init image vminit:1"),
            "{step:?}"
        );

        let cli = FakeCli::new(false, false);
        let step = init_image_with(true, &|a| cli.run(a));
        assert!(!step.ok && step.line.contains("it failed"), "{step:?}");
    }

    #[test]
    fn missing_launchers_are_skipped_not_failed() {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("d")).unwrap();
        let step = sign(&data, None);
        assert!(step.ok && step.line.contains("skipped"), "{step:?}");
    }

    #[test]
    fn an_app_has_its_launchers_beside_its_executable() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let macos = root.join("Some.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(macos.join("Some"), "").unwrap();
        std::os::unix::fs::symlink("Some", macos.join("explosive-sandbox")).unwrap();
        let outside = root.join("linked");
        std::os::unix::fs::symlink(macos.join("explosive-sandbox"), &outside).unwrap();
        assert_eq!(bundled_launchers(&outside), None, "none in the app");

        let launchers = root.join("Some.app/Contents/Helpers/launchers");
        std::fs::create_dir_all(&launchers).unwrap();
        for exe in [macos.join("explosive-sandbox"), outside] {
            assert_eq!(bundled_launchers(&exe), Some(launchers.clone()));
        }
        std::fs::write(root.join("plain"), "").unwrap();
        assert_eq!(bundled_launchers(&root.join("plain")), None);
    }

    #[test]
    fn launchers_that_cannot_be_signed_fail_the_step() {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("d")).unwrap();
        let step = sign(&data, Some(&t.path().join("no-such-dir")));
        assert!(!step.ok, "{step:?}");
    }
}
