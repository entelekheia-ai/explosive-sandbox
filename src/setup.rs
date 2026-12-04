// SPDX-License-Identifier: Apache-2.0
//! `setup`: prepares a machine to run the sandbox. Idempotent; each step reports one line.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::backend::Backend;
use crate::backend::container::ContainerBackend;
use crate::backend::native::sign_launchers;
use crate::data;
use crate::policy::Policy;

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
/// 2. Writes the default `policy.json` only when absent; an existing one is never touched.
/// 3. Signs the launchers from `launchers` (the unsigned builds of `scripts/build-launchers.sh`) with
///    `sign_launchers`. Without `launchers`, already signed ones are left alone and none is a skipped
///    step, not a failure: the default policy allows only the container backend.
/// 4. Checks the container system and the policy's default image; with `pull`, pulls the image first.
///    A system that is not running is reported, never started.
///
/// A step that cannot run stops nothing before it; the steps after step 1 are skipped only when the
/// data directory could not be created, or when it, its `policy.json` or its `launchers/` belongs to
/// another user or is writable by group or others (the one failed step names the path).
pub fn setup(data: &Path, launchers: Option<&Path>, pull: bool) -> Vec<Step> {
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
    steps.push(write_policy(&data));
    steps.push(sign(&data, launchers));
    steps.push(container(&data, pull));
    steps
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

fn sign(data: &Path, launchers: Option<&Path>) -> Step {
    let Some(dir) = launchers else {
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

fn container(data: &Path, pull: bool) -> Step {
    let image = Policy::load(&data::policy_path(data))
        .map(|p| p.images.default)
        .unwrap_or_else(|_| Policy::default().images.default);
    if pull {
        let pulled = Command::new("container")
            .args(["image", "pull", &image])
            .stdin(Stdio::null())
            .output();
        match pulled {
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
            if pull { "" } else { " (or run setup --pull)" }
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_default_policy_it_writes_loads() {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("d")).unwrap();
        write_policy(&data);
        Policy::load(&data::policy_path(&data)).unwrap();
    }

    #[test]
    fn missing_launchers_are_skipped_not_failed() {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("d")).unwrap();
        let step = sign(&data, None);
        assert!(step.ok && step.line.contains("skipped"), "{step:?}");
    }

    #[test]
    fn launchers_that_cannot_be_signed_fail_the_step() {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("d")).unwrap();
        let step = sign(&data, Some(&t.path().join("no-such-dir")));
        assert!(!step.ok, "{step:?}");
    }
}
