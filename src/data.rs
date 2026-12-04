// SPDX-License-Identifier: Apache-2.0
//! The data directory: where the policy, the signed launchers, the run directories and the queue live.
//!
//! Layout under the directory, all created mode 0700: `policy.json`, `launchers/`, `work/native/` (the
//! launchers' read-write exception), `work/container/` and `queue/`. The queue is never under `work/`,
//! which a native workload can write.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use crate::policy::Refusal;

/// Where the data directory is, from the two environment values.
///
/// `data` (`EXPLOSIVE_SANDBOX_DATA`) wins; else `<home>/Library/Application Support/explosive-sandbox`.
/// Refuses with key `setup` when a value that is set is empty or not absolute, or when neither is
/// set, so the path is never relative to the working directory, where an attacker-planted policy could
/// sit. The path is returned as given: see [`canonical`].
pub fn data_dir_from(data: Option<OsString>, home: Option<OsString>) -> Result<PathBuf, Refusal> {
    let absolute = |name: &str, v: &OsStr| -> Result<PathBuf, Refusal> {
        let p = PathBuf::from(v);
        if p.is_absolute() {
            Ok(p)
        } else {
            Err(Refusal::keyed(
                "setup",
                format!("{name} must be an absolute path; pass --policy or fix it"),
            ))
        }
    };
    if let Some(dir) = data {
        return absolute("EXPLOSIVE_SANDBOX_DATA", &dir);
    }
    match home {
        Some(h) => Ok(absolute("HOME", &h)?.join("Library/Application Support/explosive-sandbox")),
        None => Err(Refusal::keyed(
            "setup",
            "neither EXPLOSIVE_SANDBOX_DATA nor HOME is set; pass --policy",
        )),
    }
}

/// [`data_dir_from`] over this process's environment.
pub fn data_dir() -> Result<PathBuf, Refusal> {
    data_dir_from(
        std::env::var_os("EXPLOSIVE_SANDBOX_DATA"),
        std::env::var_os("HOME"),
    )
}

/// The policy file of the data directory this process's environment names; see [`data_dir_from`] for
/// the refusals.
pub fn policy_path_from_env() -> Result<PathBuf, Refusal> {
    data_dir().map(|d| policy_path(&d))
}

/// `dir` with symlinks resolved when it exists, else as given. The native sandbox matches its
/// read-write exception against real paths (`/private/var`, not `/var`), so the launchers are signed
/// for, and the native backend is given, the canonical path.
pub fn canonical(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned())
}

/// The policy file under `data`.
pub fn policy_path(data: &Path) -> PathBuf {
    data.join("policy.json")
}

/// The queue directory under `data`.
pub fn queue_dir(data: &Path) -> PathBuf {
    data.join("queue")
}

/// The root container runs work under, `<data>/work/container/`.
pub fn container_root(data: &Path) -> PathBuf {
    data.join("work").join("container")
}

/// Creates `data` and the directories of the layout, mode 0700 (an existing directory keeps its
/// mode), and returns the canonical path of `data`.
pub fn create_layout(data: &Path) -> std::io::Result<PathBuf> {
    let dir = |p: &Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(p)
    };
    dir(data)?;
    let data = canonical(data);
    for sub in [
        data.join("launchers"),
        crate::backend::native::native_root(&data),
        container_root(&data),
        queue_dir(&data),
    ] {
        dir(&sub)?;
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_wins_and_the_default_sits_under_home() {
        assert_eq!(
            data_dir_from(Some("/d".into()), Some("/h".into())).unwrap(),
            PathBuf::from("/d")
        );
        assert_eq!(
            data_dir_from(None, Some("/h".into())).unwrap(),
            PathBuf::from("/h/Library/Application Support/explosive-sandbox")
        );
    }

    #[test]
    fn a_relative_or_missing_environment_refuses_naming_setup() {
        for (d, h) in [
            (Some(""), Some("/h")),
            (Some("rel"), Some("/h")),
            (None, Some("")),
            (None, None),
        ] {
            let e = data_dir_from(d.map(Into::into), h.map(Into::into)).unwrap_err();
            assert_eq!(e.key.as_deref(), Some("setup"), "{d:?} {h:?}");
        }
    }

    #[test]
    fn the_layout_is_private_and_returned_canonical() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let data = create_layout(&t.path().join("d")).unwrap();
        assert_eq!(data, std::fs::canonicalize(t.path()).unwrap().join("d"));
        for sub in ["", "launchers", "work/native", "work/container", "queue"] {
            let mode = std::fs::metadata(data.join(sub))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700, "{sub}");
        }
    }
}
