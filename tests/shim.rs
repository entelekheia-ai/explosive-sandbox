// SPDX-License-Identifier: Apache-2.0
//! The committed shim, `bin/explosive-sandbox`, starts the system's tools from where macOS has them, whatever the
//! `PATH` says, and leaves the `PATH` as it is for the binary.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

fn program(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn the_shim_starts_no_tool_found_in_the_path() {
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    let (tools, data) = (root.join("tools"), root.join("data"));
    #[rustfmt::skip]
    let names = [
        "awk", "basename", "codesign", "curl", "dirname", "grep", "ln", "mkdir", "mktemp", "readlink", "rm",
        "shasum", "spctl", "tar",
    ];
    for name in names {
        program(
            &tools.join(name),
            "#!/bin/sh\necho \"${0##*/}\" >> \"${0%/*}/started\"\n",
        );
    }
    // A release whose binary nobody signed, with its own pin: the repository has none for a version that is not
    // released yet.
    let version = env!("CARGO_PKG_VERSION");
    program(&root.join("tree/bin/explosive-sandbox"), "#!/bin/sh\n");
    let release = root.join("release.tar.gz");
    let packed = Command::new("/usr/bin/tar")
        .arg("-czf")
        .arg(&release)
        .arg("-C")
        .arg(root.join("tree"))
        .arg("bin")
        .status()
        .unwrap();
    assert!(packed.success());
    let sum = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(&release)
        .output()
        .unwrap();
    let sum = String::from_utf8(sum.stdout).unwrap();
    let sum = sum.split_whitespace().next().unwrap();
    let text = include_str!("../bin/explosive-sandbox");
    program(&root.join("plugin/bin/explosive-sandbox"), text);
    let pin = format!("{version} {sum} ABCDE12345\n");
    std::fs::write(root.join("plugin/bin/release.sha256"), pin).unwrap();
    // Through a link, as `install.sh` leaves it.
    let shim = root.join("explosive-sandbox");
    symlink("plugin/bin/explosive-sandbox", &shim).unwrap();
    let path = format!("{}:/usr/bin:/bin:/usr/sbin", tools.display());
    let home = root.join("home");
    std::fs::create_dir(&home).unwrap();
    std::fs::write(home.join(".curlrc"), "write-out = \"CURLRC\"\n").unwrap();
    let call = || {
        let out = Command::new(&shim)
            .arg("--data")
            .arg(&data)
            .env("PATH", &path)
            // Settings of the user's own, which would change what the tools do.
            .env("HOME", &home)
            .env("PERL5OPT", "-MNoSuchModule")
            .env(
                "EXPLOSIVE_SANDBOX_RELEASE_URL",
                format!("file://{}", release.display()),
            )
            .output()
            .unwrap();
        let started = std::fs::read_to_string(tools.join("started")).unwrap_or_default();
        assert_eq!(started, "", "{out:?}");
        out
    };

    let refused = call();
    assert_eq!(refused.status.code(), Some(126), "{refused:?}");
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("no valid Developer ID signature"), "{said}");
    let printed = String::from_utf8_lossy(&refused.stdout);
    assert_eq!(printed, "", "a setting was read");

    let binary = data.join(format!("release/{version}/bin/explosive-sandbox"));
    program(&binary, "#!/bin/sh\necho \"$PATH\"\n");
    let ran = call();
    assert_eq!(String::from_utf8_lossy(&ran.stdout).trim(), path, "{ran:?}");
}

/// `install.sh` downloads from the network, so it is only read here.
#[test]
fn every_curl_of_the_scripts_reads_no_setting() {
    for text in [
        include_str!("../install.sh"),
        include_str!("../bin/explosive-sandbox"),
    ] {
        let calls: Vec<_> = text.split("/usr/bin/curl").skip(1).collect();
        assert!(!calls.is_empty());
        assert!(calls.iter().all(|c| c.starts_with(" -q ")), "{calls:?}");
    }
}
