// SPDX-License-Identifier: Apache-2.0
//! `container` is started from where it is installed, whatever the `PATH` of the caller says. The image the
//! policy names does not exist, so no run here starts a container, with or without `container` installed.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use common::{Rig, bin, policy};
use serde_json::{Value, json};

/// A directory with another program named `container`, which leaves the file `started` when it runs and answers as
/// a container system that is up would.
struct Other {
    rig: Rig,
    dir: PathBuf,
}

const PROGRAM: &str = r#"#!/bin/sh
: > "${0%/*}/started"
case "$1 $2" in
"system status") echo "status running" ;;
"image ls") printf 'NAME TAG DIGEST\nno-such-image latest abc\n' ;;
esac
"#;

impl Other {
    fn new() -> Other {
        let rig = Rig::new();
        rig.write_policy(&policy(&rig.root, &[], "no-such-image"));
        std::fs::set_permissions(&rig.data, std::fs::Permissions::from_mode(0o700)).unwrap();
        let dir = rig.root.join("other");
        std::fs::create_dir(&dir).unwrap();
        let program = dir.join("container");
        std::fs::write(&program, PROGRAM).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        Other { rig, dir }
    }

    /// The binary with `args`, working in the rig's root, with `first` before the system's directories in its `PATH`.
    fn call(&self, first: &Path, args: &[&str]) -> Output {
        bin()
            .arg("--data")
            .arg(&self.rig.data)
            .args(args)
            .current_dir(&self.rig.root)
            .env("PATH", format!("{}:/usr/bin:/bin", first.display()))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// Whether the program ran since this was last asked.
    fn started(&self) -> bool {
        std::fs::remove_file(self.dir.join("started")).is_ok()
    }
}

/// Class: every command that asks `container` something, with an absolute and a relative directory first in the
/// `PATH`.
#[test]
fn a_program_named_container_in_the_path_is_not_started() {
    let other = Other::new();
    let spec = other.rig.root.join("spec.json");
    let text = json!({"argv": ["true"], "files": {"a": "b"}}).to_string();
    std::fs::write(&spec, text).unwrap();
    let spec = spec.to_str().unwrap();
    let mut started = Vec::new();
    for first in [other.dir.clone(), PathBuf::from("other")] {
        for args in [&["run", "--spec", spec][..], &["status"], &["setup"]] {
            let out = other.call(&first, args);
            let said = String::from_utf8_lossy(&out.stdout);
            if other.started() {
                started.push(format!("{first:?} {}", args[0]));
                continue;
            }
            match args[0] {
                "run" => {
                    let verdict: Value = serde_json::from_str(&said).unwrap();
                    assert_eq!(verdict["verdict"], "refused", "{verdict}");
                    assert_eq!(verdict["enforced"]["memory"], "hard", "{verdict}");
                }
                "setup" => assert!(said.contains("FAILED: container: "), "{said}"),
                _ => assert_eq!(out.status.code(), Some(0), "{said}"),
            }
        }
    }
    assert!(started.is_empty(), "{started:#?}");
}
