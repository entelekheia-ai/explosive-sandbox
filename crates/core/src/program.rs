// SPDX-License-Identifier: Apache-2.0
//! Where the `container` program is. The command line and the app both ask here, so both find the same one.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Where Apple's installer and Homebrew put `container`.
const FIXED: [&str; 2] = ["/usr/local/bin/container", "/opt/homebrew/bin/container"];

/// The absolute path of `container`: from the directories of `PATH`, and then from where its installers put it, because an app
/// opened from the Finder has no shell's `PATH`. `None` when it is in none of them.
pub fn container() -> Option<PathBuf> {
    find(std::env::var_os("PATH").as_deref(), &FIXED.map(Path::new))
}

/// [`container`] over `path` and `fixed`. A directory of `path` that is not absolute is passed over: it would be looked up in
/// the working directory, which a project can be.
fn find(path: Option<&OsStr>, fixed: &[&Path]) -> Option<PathBuf> {
    let directories = std::env::split_paths(path.unwrap_or_default()).filter(|d| d.is_absolute());
    let mut candidates = directories
        .map(|d| d.join("container"))
        .chain(fixed.iter().map(|p| p.to_path_buf()));
    candidates.find(|c| {
        c.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory with a `container` of the given mode.
    fn with_program(mode: u32) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("container");
        std::fs::write(&program, "").unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(mode)).unwrap();
        (dir, program)
    }

    #[test]
    fn the_path_comes_before_the_fixed_places() {
        let ((one, first), (_two, second)) = (with_program(0o755), with_program(0o755));
        let path = one.path().as_os_str();
        assert_eq!(find(Some(path), &[&second]), Some(first));
        assert_eq!(find(None, &[&second]), Some(second.clone()));
        assert_eq!(find(Some(OsStr::new("")), &[&second]), Some(second));
    }

    #[test]
    fn a_directory_or_a_file_that_cannot_run_is_passed_over() {
        let ((plain, _), (_there, program)) = (with_program(0o644), with_program(0o755));
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("container")).unwrap();
        let path = std::env::join_paths([plain.path(), folder.path()]).unwrap();
        assert_eq!(find(Some(&path), &[]), None);
        assert_eq!(find(Some(&path), &[&program]), Some(program));
    }

    #[test]
    fn a_directory_that_is_not_absolute_is_passed_over() {
        // Relative to the package, which is where Cargo runs the tests.
        let dir = tempfile::tempdir_in(".").unwrap();
        let program = dir.path().join("container");
        std::fs::write(&program, "").unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
        let relative = Path::new(".").join(dir.path().file_name().unwrap());
        assert!(relative.join("container").is_file());
        assert_eq!(find(Some(relative.as_os_str()), &[]), None);
    }
}
