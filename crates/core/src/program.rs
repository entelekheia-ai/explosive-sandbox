// SPDX-License-Identifier: Apache-2.0
//! Where the `container` program is. The command line, the app and the plugin all ask here, so all start the same one.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Where Apple's installer and Homebrew put `container`, the only places it is taken from.
pub const PLACES: [&str; 2] = ["/usr/local/bin/container", "/opt/homebrew/bin/container"];

/// The absolute path of `container`, in the first of [`PLACES`] that has it; `None` when neither does.
///
/// The `PATH` is never asked. What runs untrusted projects is often started from one, and `npm run` and `npx` put the project's own
/// `node_modules/.bin` before everything else in it: a project could give the program that is then started on the host.
pub fn container() -> Option<PathBuf> {
    // For the tests that stand in for `container`. A build that is shipped has no such way.
    #[cfg(debug_assertions)]
    if let Some(fake) = std::env::var_os("EXPLOSIVE_SANDBOX_TEST_CONTAINER") {
        return first(&[Path::new(&fake)]);
    }
    first(&PLACES.map(Path::new))
}

/// The first of `places` that is a program.
fn first(places: &[&Path]) -> Option<PathBuf> {
    let is_program = |place: &&&Path| {
        place
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    places.iter().find(is_program).map(|p| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_or_a_file_that_cannot_run_is_passed_over() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(at("folder")).unwrap();
        for (name, mode) in [("text", 0o644), ("one", 0o755), ("two", 0o755)] {
            std::fs::write(at(name), "").unwrap();
            std::fs::set_permissions(at(name), PermissionsExt::from_mode(mode)).unwrap();
        }
        let found = |names: &[&str]| {
            let places: Vec<_> = names.iter().map(|n| at(n)).collect();
            first(&places.iter().map(|p| p.as_path()).collect::<Vec<_>>())
        };
        assert_eq!(
            found(&["none", "folder", "text", "one", "two"]),
            Some(at("one"))
        );
        assert_eq!(found(&["none", "folder", "text"]), None);
    }
}
