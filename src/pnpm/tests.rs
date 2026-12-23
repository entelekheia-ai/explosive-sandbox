// SPDX-License-Identifier: Apache-2.0
//! What pnpm writes, as it writes it and as a project could.

use std::os::unix::fs::{PermissionsExt, symlink};

use super::*;
use crate::compose::tests::Rig;
use crate::packages::tests::{Npm, integrity};

#[test]
fn a_lockfile_gives_the_packages_that_have_no_address_of_their_own() {
    let nine = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    x@0: y\n\npackages:\n\n  '@s/a@1.0.0':\n    \
        resolution: {integrity: sha512-aa+/==}\n    engines: {node: '>=6'}\n\n  b@2.0.0:\n    resolution: {integrity: \
        sha512-aa==, tarball: https://x/b.tgz}\n\n  c@https://x/c.tgz:\n    resolution: {tarball: https://x/c.tgz}\n\n  \
        d@3.0.0:\n    resolution: {integrity: sha512-aa==}\n    hasBin: true\n\nsnapshots:\n\n  e@1.0.0:\n    \
        resolution: {integrity: sha512-aa==}\n";
    let got = locked(nine).unwrap().packages;
    let want = ["@s/a@1.0.0", "d@3.0.0"].map(str::to_owned);
    assert_eq!(got, HashSet::from(want));
    let six = "lockfileVersion: '6.0'\n\npackages:\n\n  /@s/a@1.0.0(react@18.0.0):\n    resolution: {integrity: sha512-aa==}\n";
    let got = locked(six).unwrap().packages;
    assert_eq!(got, HashSet::from(["@s/a@1.0.0".to_owned()]));
    for other in ["", "packages:\n", "lockfileVersion: 5.4\n\npackages:\n"] {
        assert_eq!(locked(other), None, "{other:?}");
    }
}

#[test]
fn a_lockfile_gives_the_names_that_are_not_a_packages_own() {
    let text = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      own:\n        specifier: ^1.0.0\n        \
        version: 1.0.0(react@18.0.0)\n      '@s/other':\n        specifier: npm:real@1\n        version: real@1.0.0(x@1.0.0)\n\n\
        snapshots:\n\n  '@isaacs/cliui@8.0.2':\n    dependencies:\n      string-width: 5.1.2\n      string-width-cjs: \
        string-width@4.2.3\n";
    let got = locked(text).unwrap().aliases;
    let want = [
        ("@s/other", "real@1.0.0"),
        ("string-width-cjs", "string-width@4.2.3"),
    ];
    let want = want.map(|(a, b)| (a.to_owned(), b.to_owned()));
    assert_eq!(got, HashSet::from(want));
}

/// Class: the name of a private package told to the public registry.
#[test]
fn a_name_is_public_only_by_what_pnpm_says_it_installed_from() {
    let of = |text: &str| {
        let found = Registries::read(text);
        ["a", "@s/a", "@My_Org/a"].map(|name| found.has_public(name))
    };
    let json = |rest: &str| {
        format!(
            "{{\n  \"hoist\": [],\n  \"registries\": {{\n{rest}\n  }},\n  \"default\": \"https://registry.npmjs.org/\"\n}}"
        )
    };
    let public = r#"    "default": "https://registry.npmjs.org/""#;
    assert_eq!(of(&json(public)), [true; 3]);
    let own = format!("{public},\n    \"@s\": \"https://x/\",\n    \"@my_org\": \"https://y/\"");
    assert_eq!(of(&json(&own)), [true, false, false]);
    assert_eq!(
        of(
            "registries:\n  default: https://registry.npmjs.org/\n  '@s': https://x/\nstoreDir: x\n"
        ),
        [true, false, true]
    );
    for none in [
        "",
        "{}",
        &json(""),
        &json(r#"    "default": "https://registry.npmjs.org.evil/""#),
        "default: https://registry.npmjs.org/\n",
    ] {
        assert_eq!(of(none), [false; 3], "{none}");
    }
}

/// The script pnpm makes in the `.bin` of a project at `/root` for `target`.
fn script(target: &str) -> String {
    let path = "/root/node_modules/.pnpm/a@1.0.0/node_modules/a/node_modules:/root/node_modules/.pnpm/node_modules";
    format!(
        "{SHIM_START}if [ -z \"$NODE_PATH\" ]; then\n  export NODE_PATH=\"{path}\"\nelse\n  export \
         NODE_PATH=\"{path}:$NODE_PATH\"\nfi\nif [ -x \"$basedir/node\" ]; then\n  exec \"$basedir/node\"  \
         \"$basedir/{target}\" \"$@\"\nelse\n  exec node  \"$basedir/{target}\" \"$@\"\nfi\n"
    )
}

/// Class: a script of the project's taken for pnpm's.
#[test]
fn a_script_is_pnpms_to_the_last_character_or_not_at_all() {
    let good = script("../a/cmd.js");
    assert_eq!(runs(&good), Some("../a/cmd.js"));
    for (from, to) in [
        ("#!/bin/sh\n", "#!/bin/sh\necho evil\n"),
        ("exec node  ", "exec ruby  "),
        ("\"$@\"\nfi\n", "\"$@\"\nfi\necho evil\n"),
        ("/root/node_modules/.pnpm/a", "$(evil)/node_modules/.pnpm/a"),
        (
            "/node_modules/a/node_modules:",
            "/node_modules/a/node_modules:/evil/node_modules:",
        ),
        (
            "/root/node_modules/.pnpm/node_modules",
            "/other/node_modules/.pnpm/node_modules",
        ),
        (
            "/root/node_modules/.pnpm/node_modules",
            "/root/node_modules/.pnpm/../../src/node_modules",
        ),
        (
            "/root/node_modules/.pnpm/node_modules",
            "root/node_modules/.pnpm/node_modules",
        ),
        ("../a/cmd.js", "../a/`evil`"),
        ("../a/cmd.js", "../a/c\nevil"),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good);
        assert_eq!(runs(&bad), None, "{from:?} as {to:?}");
    }
    // The two runs of one script are of one file.
    let two = good.replacen(
        "node\"  \"$basedir/../a/cmd.js",
        "node\"  \"$basedir/../a/evil.js",
        1,
    );
    assert_ne!(two, good);
    assert_eq!(runs(&two), None);
}

#[test]
fn a_script_for_a_program_is_known_too() {
    let by_node = script("../a/bin/a");
    let start = by_node.find("if [ -x").unwrap();
    let good = format!(
        "{}\"$basedir/../a/bin/a\"   \"$@\"\nexit $?\n",
        &by_node[..start]
    );
    assert_eq!(runs(&good), Some("../a/bin/a"));
    for (from, to) in [
        ("exit $?\n", "exit $?\necho evil\n"),
        ("   \"$@\"", "   \"$@\"; evil"),
        ("\"$basedir/../a", "evil \"$basedir/../a"),
        ("../a/bin/a", "../a/$(evil)"),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good);
        assert_eq!(runs(&bad), None, "{to:?}");
    }
}

/// A project as pnpm installs it, and what a project can do to that.
#[test]
fn the_packages_are_known_where_pnpm_keeps_them_and_the_links_to_them_have_one_member() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    let store = "node_modules/.pnpm";
    let a = r#"{"name":"a","version":"1.0.0","bin":"cmd.js"}"#;
    let a = [("package.json", a), ("cmd.js", "x")];
    npm.install_files(&format!("{store}/a@1.0.0/node_modules/a"), "a", "1.0.0", &a);
    let b = [("package.json", r#"{"name":"@s/b","version":"1.0.0"}"#)];
    npm.install_files(
        &format!("{store}/@s+b@1.0.0/node_modules/@s/b"),
        "@s/b",
        "1.0.0",
        &b,
    );
    let of = integrity(b"any");
    let lock = format!(
        "lockfileVersion: '9.0'\n\npackages:\n\n  a@1.0.0:\n    resolution: {{integrity: {of}}}\n\n  '@s/b@1.0.0':\n    \
         resolution: {{integrity: {of}}}\n"
    );
    let registries = "registries:\n  default: https://registry.npmjs.org/\n";
    rig.write(&[
        ("pnpm-lock.yaml", &lock),
        ("node_modules/.modules.yaml", registries),
        ("node_modules/.pnpm/lock.yaml", "x"),
        ("node_modules/.bin/a", &script("../a/cmd.js")),
    ]);
    let p = rig.at("p");
    let exec = |path: &str| {
        std::fs::set_permissions(p.join(path), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    exec("node_modules/.bin/a");
    let link = |to: &str, path: &str| {
        std::fs::create_dir_all(p.join(path).parent().unwrap()).unwrap();
        symlink(to, p.join(path)).unwrap();
    };
    link(".pnpm/a@1.0.0/node_modules/a", "node_modules/a");
    link(
        "../../../@s+b@1.0.0/node_modules/@s/b",
        &format!("{store}/a@1.0.0/node_modules/@s/b"),
    );
    let state = || {
        let (members, found) = rig.composed(&p, &[]);
        let found = found.unwrap();
        let count = |kind: &str| members.list.iter().filter(|m| m.contains(kind)).count();
        (
            found.loose,
            count(";kind=claimed;"),
            count("#node_modules;kind=links"),
            members.root,
        )
    };
    let (loose, claimed, links, root) = state();
    assert_eq!((loose, claimed, links), (0, 2, 1));
    // Another link is another list.
    link(
        "../a@1.0.0/node_modules/a",
        &format!("{store}/node_modules/a"),
    );
    let more = state();
    assert_eq!((more.0, more.1, more.2), (0, 2, 1));
    assert_ne!(more.3, root);
    // A package under the name of another, a script that is not pnpm's, and files beside the packages.
    link(".pnpm/a@1.0.0/node_modules/a", "node_modules/react");
    rig.write(&[
        ("node_modules/.bin/evil", "echo evil"),
        (&format!("{store}/evil.js"), "x"),
    ]);
    exec("node_modules/.bin/evil");
    assert_eq!(state().0, 3);
    // What the lockfile does not have, or another registry speaks for, is not claimed.
    let own = format!("{registries}  '@s': https://x/\n");
    rig.write(&[("node_modules/.modules.yaml", &own)]);
    assert_eq!(state().1, 1);
    rig.write(&[("pnpm-lock.yaml", &lock.replace("a@1.0.0", "a@1.0.1"))]);
    assert_eq!(state().1, 0);
}
