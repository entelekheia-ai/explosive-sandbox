// SPDX-License-Identifier: Apache-2.0
//! The disk image a `hard` disk run works in: a sparse APFS image of `diskMiB`, created with
//! `hdiutil` inside the run directory and attached `-nobrowse` at a mount point beside it, so the
//! kernel refuses a write past the image's size. Detached when the stage is dropped; an image a dead
//! host left attached is found through `hdiutil info` (the kernel's list, never a path read inside a
//! run directory) and detached by the next container run's sweep.
//!
//! Layout inside `<work_root>/<run_id>/`: [`IMAGE_FILE`] (the image's backing file) and [`MOUNT_DIR`]
//! (its mount point), whose `project/` subdirectory is the stage's clone.

// Stubs of the RED commit: the implementer wires them in and removes this allowance.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use crate::policy::Refusal;

/// The image's backing file, a direct child of the run directory.
pub(crate) const IMAGE_FILE: &str = "disk.sparseimage";
/// The image's mount point, a direct child of the run directory.
pub(crate) const MOUNT_DIR: &str = "disk";

/// One image the kernel has attached, as `hdiutil info` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attached {
    /// The image's backing file (`image-path`).
    pub image_path: PathBuf,
    /// The image's own whole disk (the first `dev-entry`, e.g. `/dev/disk13`); detaching it detaches
    /// every volume of the image.
    pub device: String,
    /// Every `mount-point` of the image's volumes.
    pub mount_points: Vec<PathBuf>,
}

/// Parses `hdiutil info -plist` converted to JSON (`plutil -convert json`) into the attached images.
/// An entry without an `image-path` or a `dev-entry` is skipped; text that is not that JSON is an
/// error.
pub(crate) fn parse_info_json(json: &str) -> Result<Vec<Attached>, String> {
    let _ = json;
    unimplemented!("RED stub: parse_info_json")
}

/// The images attached now, from `hdiutil info -plist`. An error when `hdiutil` or `plutil` fails or
/// times out.
pub(crate) fn attached() -> Result<Vec<Attached>, String> {
    unimplemented!("RED stub: attached")
}

/// Detaches the image whose whole disk is `device`, forcing it when a plain detach fails.
pub(crate) fn detach_device(device: &str) -> Result<(), String> {
    let _ = device;
    unimplemented!("RED stub: detach_device")
}

/// An image this process created and attached; dropping it detaches it.
#[derive(Debug)]
pub(crate) struct DiskImage {
    device: String,
    mount_point: PathBuf,
}

impl DiskImage {
    /// Creates a sparse APFS image of `size_mib` at `image` and attaches it `-nobrowse` at the
    /// existing empty directory `mount_point`. Refuses when `hdiutil` fails or times out; a refused
    /// call leaves nothing attached.
    pub(crate) fn create_attached(
        image: &Path,
        mount_point: &Path,
        size_mib: u64,
    ) -> Result<DiskImage, Refusal> {
        let _ = (image, mount_point, size_mib);
        unimplemented!("RED stub: create_attached")
    }

    /// The mount point the image was attached at.
    pub(crate) fn mount_point(&self) -> &Path {
        &self.mount_point
    }

    /// The image's whole disk.
    pub(crate) fn device(&self) -> &str {
        &self.device
    }
}

#[cfg(test)]
mod tests;
