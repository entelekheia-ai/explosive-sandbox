// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the image lifecycle's pure parts: what `hdiutil info` says is attached.

use std::path::PathBuf;

use super::*;

/// `hdiutil info -plist | plutil -convert json -o - -`, trimmed, as `hdiutil` 2026 on macOS 27 prints
/// it: one image attached and mounted (four entities, the volume's mount point on the last), one
/// attached but not mounted, and one entry without an `image-path`.
const INFO: &str = r#"{
  "framework": "700.0",
  "revision": "700.0",
  "vendor": "Apple",
  "images": [
    {
      "image-path": "/data/work/container/r1-a-0/disk.sparseimage",
      "image-type": "sparse disk image",
      "writeable": true,
      "owner-uid": 501,
      "system-entities": [
        { "content-hint": "GUID_partition_scheme", "dev-entry": "/dev/disk13" },
        { "content-hint": "7C3457EF-0000-11AA-AA11-00306543ECAC", "dev-entry": "/dev/disk13s1" },
        { "content-hint": "EF57347C-0000-11AA-AA11-00306543ECAC", "dev-entry": "/dev/disk14" },
        {
          "content-hint": "41504653-0000-11AA-AA11-00306543ECAC",
          "dev-entry": "/dev/disk14s1",
          "mount-point": "/data/work/container/r1-a-0/disk"
        }
      ]
    },
    {
      "image-path": "/Users/u/Downloads/app.dmg",
      "system-entities": [
        { "content-hint": "GUID_partition_scheme", "dev-entry": "/dev/disk20" },
        { "content-hint": "Apple_HFS", "dev-entry": "/dev/disk20s1" }
      ]
    },
    {
      "system-entities": [
        { "content-hint": "GUID_partition_scheme", "dev-entry": "/dev/disk30" }
      ]
    }
  ]
}"#;

/// Each attached image comes back with its backing file, its own whole disk (the first entity, so a
/// detach takes every volume with it) and every mount point; an entry without an `image-path` is
/// skipped rather than guessed at.
#[test]
fn info_lists_each_image_with_its_whole_disk_and_mount_points() {
    let got = parse_info_json(INFO).unwrap();
    assert_eq!(
        got,
        vec![
            Attached {
                image_path: PathBuf::from("/data/work/container/r1-a-0/disk.sparseimage"),
                device: "/dev/disk13".into(),
                mount_points: vec![PathBuf::from("/data/work/container/r1-a-0/disk")],
            },
            Attached {
                image_path: PathBuf::from("/Users/u/Downloads/app.dmg"),
                device: "/dev/disk20".into(),
                mount_points: vec![],
            },
        ]
    );
}

/// No images attached is an empty list, not an error; text that is not `hdiutil info` JSON is an
/// error, so the sweep never mistakes a failed listing for "nothing attached" silently.
#[test]
fn an_empty_listing_is_empty_and_garbage_is_an_error() {
    assert_eq!(parse_info_json(r#"{"images": []}"#).unwrap(), vec![]);
    assert_eq!(parse_info_json(r#"{"framework": "1"}"#).unwrap(), vec![]);
    assert!(parse_info_json("hdiutil: info failed").is_err());
}
