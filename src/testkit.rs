// SPDX-License-Identifier: Apache-2.0
//! Helpers the integration tests share. Compiled only for `cargo test --features integration`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A small APFS volume of its own, from a sparse disk image attached under a temporary directory and
/// hidden from the Finder: for a test that needs a path on another volume than the temporary
/// directory's. Detached when dropped, a panic's unwinding included; the image goes with the
/// directory after that.
pub struct SparseVolume {
    // Holds the image and the mount point; removed after `drop` detached the volume.
    _dir: tempfile::TempDir,
    mount: PathBuf,
}

impl SparseVolume {
    /// Creates a 32 MiB sparse APFS image, attaches it with `-nobrowse`, and returns the volume.
    ///
    /// Panics when `hdiutil` cannot create or attach it: the test that asked for it cannot run.
    pub fn attach() -> SparseVolume {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let image = dir.path().join("volume");
        let mount = dir.path().join("mnt");
        std::fs::create_dir(&mount).expect("the mount point");
        let hdiutil = |args: &[&std::ffi::OsStr]| {
            Command::new("/usr/bin/hdiutil")
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        assert!(
            hdiutil(&[
                "create".as_ref(),
                "-size".as_ref(),
                "32m".as_ref(),
                "-fs".as_ref(),
                "APFS".as_ref(),
                "-type".as_ref(),
                "SPARSE".as_ref(),
                "-volname".as_ref(),
                "es-test".as_ref(),
                "-quiet".as_ref(),
                image.as_os_str(),
            ]),
            "hdiutil create failed"
        );
        let sparse = image.with_extension("sparseimage");
        assert!(
            hdiutil(&[
                "attach".as_ref(),
                "-nobrowse".as_ref(),
                "-quiet".as_ref(),
                "-mountpoint".as_ref(),
                mount.as_os_str(),
                sparse.as_os_str(),
            ]),
            "hdiutil attach failed"
        );
        SparseVolume { _dir: dir, mount }
    }

    /// Where the volume is mounted.
    pub fn path(&self) -> &Path {
        &self.mount
    }
}

impl Drop for SparseVolume {
    fn drop(&mut self) {
        let detached = Command::new("/usr/bin/hdiutil")
            .args(["detach", "-quiet"])
            .arg(&self.mount)
            .status()
            .is_ok_and(|s| s.success());
        if !detached {
            let _ = Command::new("/usr/bin/hdiutil")
                .args(["detach", "-force", "-quiet"])
                .arg(&self.mount)
                .status();
        }
    }
}
