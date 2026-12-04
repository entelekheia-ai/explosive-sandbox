// SPDX-License-Identifier: Apache-2.0
//! `setup` and `run` refuse a data directory, `policy.json` or `launchers/` that group or others can
//! write, naming the path. They need no backend: both refuse before one is probed. (The owner check
//! cannot be exercised without another user, so only the mode is tested here; see `data::check_private`.)

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use common::{Rig, policy};
use serde_json::json;

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The rig's data directory laid out by a first `setup`, with a policy of its own.
fn laid_out() -> Rig {
    let rig = Rig::new();
    let first = rig.cmd().arg("setup").output().unwrap();
    assert!(
        String::from_utf8_lossy(&first.stdout).contains("data directory"),
        "{first:?}"
    );
    std::fs::write(
        rig.data.join("policy.json"),
        policy(&rig.root, &[], "alpine").to_string(),
    )
    .unwrap();
    rig
}

const LOOSE: [(&str, u32); 3] = [("", 0o775), ("policy.json", 0o666), ("launchers", 0o707)];

#[test]
fn setup_refuses_a_part_open_to_group_or_others_naming_it() {
    for (part, mode) in LOOSE {
        let rig = laid_out();
        let path = if part.is_empty() {
            rig.data.clone()
        } else {
            rig.data.join(part)
        };
        chmod(&path, mode);
        let out = rig.cmd().arg("setup").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(1), "{part}: {text}");
        assert!(text.contains(&path.display().to_string()), "{part}: {text}");
        assert!(
            text.contains("writable by group or others"),
            "{part}: {text}"
        );
        assert_eq!(
            text.lines().count(),
            1,
            "nothing ran after the refusal: {text}"
        );
    }
}

#[test]
fn run_refuses_a_part_open_to_group_or_others_naming_it() {
    for (part, mode) in LOOSE {
        let rig = laid_out();
        let path = if part.is_empty() {
            rig.data.clone()
        } else {
            rig.data.join(part)
        };
        chmod(&path, mode);
        let verdict = rig.run_cli(&json!({"argv": ["true"], "files": {"a": "b"}}));
        assert_eq!(verdict["verdict"], "refused", "{part}: {verdict}");
        let reason = verdict["refusal"]["reason"].as_str().unwrap();
        assert!(
            reason.contains(&path.display().to_string()),
            "{part}: {reason}"
        );
        assert!(
            verdict["backend"].is_null(),
            "refused before a backend: {verdict}"
        );
    }
}

#[test]
fn a_private_layout_is_not_refused_for_its_permissions() {
    let rig = laid_out();
    let verdict = rig.run_cli(&json!({"argv": ["true"], "files": {"a": "b"}}));
    let reason = verdict["refusal"]["reason"].as_str().unwrap_or("");
    assert!(!reason.contains("writable by group or others"), "{verdict}");
}
