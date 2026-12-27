// SPDX-License-Identifier: Apache-2.0
//! What pnpm writes, as it writes it and as a project could.

use std::os::unix::fs::{PermissionsExt, symlink};

use super::*;
use crate::compose::tests::Rig;
use crate::packages::npm::tests::{Npm, integrity, pnpm_lock};

fn locked(text: &str) -> Option<Lock> {
    super::locked(text, &mut MAX_ENTRIES.clone())
}

#[test]
fn a_lockfile_gives_the_packages_that_have_no_address_of_their_own() {
    let nine = "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    x@0: y\n\npackages:\n\n  '@s/a@1.0.0':\n    \
        resolution: {integrity: sha512-aa+/==}\n    engines: {node: '>=6'}\n\n  b@2.0.0:\n    resolution: {integrity: \
        sha512-aa==, tarball: https://x/b.tgz}\n\n  c@https://x/c.tgz:\n    resolution: {tarball: https://x/c.tgz}\n\n  \
        d@3.0.0:\n    resolution: {integrity: sha512-aa==}\n    hasBin: true\n\nsnapshots:\n\n  e@1.0.0:\n    \
        resolution: {integrity: sha512-aa==}\n";
    let got = locked(nine)
        .unwrap()
        .packages
        .into_keys()
        .collect::<HashSet<_>>();
    let want = ["@s/a@1.0.0", "d@3.0.0"].map(str::to_owned);
    assert_eq!(got, HashSet::from(want));
    let six = "lockfileVersion: '6.0'\n\npackages:\n\n  /@s/a@1.0.0(react@18.0.0):\n    resolution: {integrity: sha512-aa==}\n";
    let got = locked(six)
        .unwrap()
        .packages
        .into_keys()
        .collect::<HashSet<_>>();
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

/// A lockfile of version 9 whose packages are `packages`, as they are written.
fn nine(packages: &str) -> String {
    format!(
        "lockfileVersion: '9.0'\n\nimporters:\n\n  .: {{}}\n\npackages:\n\n{packages}\nsnapshots:\n\n  a@1.0.0: {{}}\n"
    )
}

/// What the lockfile `text` says of `package`: `None` when it vouches for nothing at all, and `Some(None)` when it has it and names no archive.
fn archive_of(text: &str, package: &str) -> Option<Option<String>> {
    let all = locked(text).unwrap().archives?;
    Some(all.get(package).expect("it has the package").clone())
}

/// Class: a package named by what is no entry of its own in the lockfile: the words of another's author, or a field of another.
#[test]
fn a_package_is_named_by_its_own_entry_alone() {
    let own = "  a@1.0.0:\n    resolution: {integrity: sha512-good==}\n";
    let good = Some(Some("sha512-good==".to_owned()));
    assert_eq!(archive_of(&nine(own), "a@1.0.0"), good);
    let entry = "a@1.0.0:\n      resolution: {integrity: sha512-evil==}";
    for head in ["|-", "|", "|+", ">-", ">", "|2-", ">2"] {
        let text = nine(&format!(
            "{own}\n  z@1.0.0:\n    deprecated: {head}\n      gone\n      {entry}\n\n        a@1.0.0:\n    hasBin: true\n"
        ));
        assert_eq!(archive_of(&text, "a@1.0.0"), good, "{head}");
    }
    // As a field of another entry, pnpm takes it for nothing.
    let field = "\n  z@1.0.0:\n    a@1.0.0:\n    resolution: {integrity: sha512-evil==}\n";
    let text = nine(&format!("{own}{field}"));
    assert_eq!(archive_of(&text, "a@1.0.0"), good);
    assert!(
        !locked(&nine(field))
            .unwrap()
            .packages
            .contains_key("a@1.0.0")
    );
    // The same in what is not read by its shape: it vouches for nothing.
    for bad in [
        "\n  z@1.0.0:\n    deprecated: \"gone\n  a@1.0.0:\n    resolution: {integrity: sha512-evil==}\n    x: \"\n",
        "\n  z@1.0.0:\n    deprecated: 'gone\n  a@1.0.0:\n    resolution: {integrity: sha512-evil==}\n    x: '\n",
        "\n  a@1.0.0:\n    resolution: {integrity: sha512-evil==}\n",
        "\n  'a@1.0.0':\n    resolution: {integrity: sha512-evil==}\n",
        "\n  \"\\x61@1.0.0\":\n    resolution: {integrity: sha512-evil==}\n",
        "    resolution: {integrity: sha512-evil==}\n",
        "\n  z@1.0.0: {resolution: {integrity: x}\n",
        "\n  <<:\n    a@1.0.0:\n      resolution: {integrity: sha512-evil==}\n",
        "\n  # a comment\n",
        "...\n",
        "---\npackages:\n",
        "\npackages:\n  a@1.0.0:\n    resolution: {integrity: sha512-evil==}\n",
        "\n  b@1.0.0:\r    resolution: x\n",
    ] {
        let text = nine(&format!("{own}{bad}"));
        assert_eq!(archive_of(&text, "a@1.0.0"), None, "{bad:?}");
        // What it says to compare with and to ask about is still there.
        assert!(
            locked(&text).unwrap().packages.contains_key("a@1.0.0"),
            "{bad:?}"
        );
    }
    for whole in [
        nine(own).replace('\n', "\r\n"),
        nine(own).replace("'9.0'", "9.0 "),
        nine(own).replace("packages:\n", "packages:\n\n\tx: 1\n"),
        "lockfileVersion: '9.0'\npackages: {a@1.0.0: {}}\n".to_owned(),
    ] {
        assert_eq!(locked(&whole).unwrap().archives, None, "{whole:?}");
    }
    assert_eq!(locked(&format!("\u{feff}{}", nine(own))), None);
    assert_eq!(locked(&format!("---\n{}", nine(own))), None);
}

/// Class: an entry that is of another package, or of another archive, than its key says.
#[test]
fn an_entry_that_says_more_or_is_there_twice_names_no_archive() {
    let of = |key: &str, more: &str| {
        let text = nine(&format!(
            "  {key}:\n    resolution: {{integrity: sha512-good==}}\n{more}"
        ));
        archive_of(&text, "a@1.0.0")
    };
    assert!(
        of("a@1.0.0", "    engines: {node: '>=6'}\n")
            .unwrap()
            .is_some()
    );
    for (key, more) in [
        ("a@1.0.0", "    version: 2.0.0\n"),
        ("a@1.0.0", "    name: b\n"),
        ("/a@1.0.0", ""),
        ("a@1.0.0(b@1.0.0)", ""),
        (
            "a@1.0.0",
            "\n  a@1.0.0(b@1.0.0):\n    resolution: {integrity: sha512-evil==}\n",
        ),
    ] {
        assert_eq!(of(key, more), Some(None), "{key} {more:?}");
    }
    for resolution in [
        "",
        " {integrity: sha1-good=}",
        " {tarball: https://x/a.tgz}",
        " {integrity: sha512-good==, tarball: https://x/a.tgz}",
        " {integrity: sha512-good==, integrity: sha512-evil==}",
        " '{integrity: sha512-good==}'",
        "\n      integrity: sha512-good==",
    ] {
        let text = nine(&format!("  a@1.0.0:\n    resolution:{resolution}\n"));
        assert_eq!(archive_of(&text, "a@1.0.0"), Some(None), "{resolution:?}");
    }
    // Version 6 has one for each set of peers, with the same archive.
    let six = |other: &str| {
        let entry = |key: &str, hash: &str| {
            format!("\n  {key}:\n    resolution: {{integrity: sha512-{hash}==}}\n    dev: false\n")
        };
        let (one, two) = (
            entry("/a@1.0.0(b@1.0.0)", "good"),
            entry("/a@1.0.0(b@2.0.0)", other),
        );
        let text = format!("lockfileVersion: '6.1'\n\npackages:\n{one}{two}");
        archive_of(&text, "a@1.0.0").unwrap()
    };
    assert_eq!(six("good").as_deref(), Some("sha512-good=="));
    assert_eq!(six("evil"), None);
    let text = "lockfileVersion: '6.0'\n\npackages:\n\n  a@1.0.0:\n    resolution: {integrity: sha512-good==}\n";
    assert_eq!(archive_of(text, "a@1.0.0"), Some(None));
}

/// Class: a package named by half an entry: version 9 has the hash of a package in `packages`, and that it is installed in `snapshots`.
#[test]
fn an_entry_of_version_9_with_no_snapshot_names_no_archive() {
    let with = |snapshots: &str| {
        let text = nine("  a@1.0.0:\n    resolution: {integrity: sha512-good==}\n");
        let (head, _) = text.split_once("snapshots:").unwrap();
        archive_of(&format!("{head}{snapshots}"), "a@1.0.0")
    };
    let good = Some(Some("sha512-good==".to_owned()));
    for one in [
        "snapshots:\n\n  a@1.0.0: {}\n",
        "snapshots:\n\n  a@1.0.0(b@1.0.0):\n    dependencies:\n      b: 1.0.0\n",
        "snapshots:\n\n  'a@1.0.0':\n    optional: true\n",
    ] {
        assert_eq!(with(one), good, "{one}");
    }
    for none in [
        "",
        "snapshots: {}\n",
        "snapshots:\n",
        "snapshots:\n\n  a@1.0.1: {}\n",
        "snapshots:\n\n  /a@1.0.0: {}\n",
        "snapshots:\n\n  b@1.0.0:\n    a@1.0.0: {}\n",
        "settings:\n\n  a@1.0.0: {}\n",
    ] {
        assert_eq!(with(none), Some(None), "{none}");
    }
}

/// Class: a package named by the lockfile of other folders than the one it is in.
#[test]
fn a_lockfile_is_of_the_folders_it_has_and_of_no_other() {
    let of = |version: &str, importers: &str| {
        let text = format!(
            "lockfileVersion: '{version}'\n\n{importers}packages:\n\n  x@1.0.0:\n    dev: true\n"
        );
        let lock = locked(&text).unwrap();
        ["", "sub", "SUB", "sub/in", "other"].map(|folder| lock.is_of(folder))
    };
    let [root, sub] = [
        [true, false, false, false, false],
        [true, true, false, false, false],
    ];
    let none = [false; 5];
    for version in ["9.0", "6.0"] {
        assert_eq!(of(version, "importers:\n\n  .: {}\n\n"), root);
        let own = "importers:\n\n  sub:\n    dependencies:\n      x:\n        specifier: 1.0.0\n        version: 1.0.0\n\n";
        assert_eq!(of(version, own), sub);
        assert_eq!(of(version, "importers: {}\n\n"), none);
        // Which of the two it is of cannot be told on a disk that ignores case.
        assert_eq!(
            of(version, "importers:\n\n  sub: {}\n\n  SUB: {}\n\n")[1..3]
                .iter()
                .filter(|is| **is)
                .count(),
            1
        );
    }
    assert_eq!(of("9.0", ""), none);
    // Version 6 has none for a project with no workspaces.
    assert_eq!(of("6.0", ""), root);
    assert_eq!(
        of(
            "6.1",
            "dependencies:\n  x:\n    specifier: 1.0.0\n    version: 1.0.0\n\n"
        ),
        root
    );
}

/// Class: a lockfile that costs the host much more than its size.
#[test]
fn a_lockfile_with_more_packages_than_are_told_apart_vouches_for_nothing() {
    for (count, is_read) in [(MAX_ENTRIES, true), (MAX_ENTRIES + 1, false)] {
        let all: String = (0..count).map(|n| format!("  a@{n}:\n")).collect();
        let small = "packages:\n  a@1:\n";
        let needs: String = (0..count).map(|n| format!("      a{n}: 1\n")).collect();
        for text in [
            format!("patchedDependencies:\n{all}packages:\n{all}"),
            format!("{small}snapshots:\n{all}"),
            format!("importers:\n{all}{small}"),
            format!("{small}snapshots:\n  b@1:\n    dependencies:\n{needs}"),
        ] {
            let lock = locked(&format!("lockfileVersion: '9.0'\n{text}")).unwrap();
            assert_eq!(lock.archives.is_some(), is_read, "{count}, {}", &text[..20]);
        }
    }
}

/// Class: a key of any length whose every line below it is remembered. The holder's key is held once, and read once.
#[test]
fn what_a_long_key_needs_costs_no_more_than_its_lines() {
    let (key, count) = ("k".repeat(4 << 20), 200_000);
    let needs: String = (0..count).map(|n| format!("      a{n}: 1.0.0\n")).collect();
    let start = std::time::Instant::now();
    for (above, group) in [("snapshots", "dependencies"), ("importers", "dependencies")] {
        let needs = match above {
            "importers" => needs.replace(": 1.0.0\n", ":\n        version: 1.0.0\n"),
            _ => needs.clone(),
        };
        let text =
            format!("lockfileVersion: '9.0'\n{above}:\n  {key}@1.0.0:\n    {group}:\n{needs}");
        let lock = locked(&text).unwrap();
        assert_eq!(lock.needs.len(), 1, "{above}");
        assert_eq!(lock.needs.values().next().unwrap().len(), count);
    }
    let fields: String = (0..count).map(|n| format!("    f{n}: 1\n")).collect();
    let hashes = "    resolution: {integrity: sha512-a}\n".repeat(count);
    for (under, has_archives) in [(fields, true), (hashes, false)] {
        let text = format!("lockfileVersion: '9.0'\npackages:\n  {key}@1.0.0:\n{under}");
        assert_eq!(locked(&text).unwrap().archives.is_some(), has_archives);
    }
    // One read of the key for each line is 800 GB in each.
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// Class: many lockfiles that each have as much as one may.
#[test]
fn the_lockfiles_of_a_project_share_what_they_may_need() {
    let text = "lockfileVersion: '9.0'\nsnapshots:\n  a@1.0.0:\n    dependencies:\n      b: 1.0.0\n      c: 1.0.0\n";
    let mut room = 3;
    let mut read = || super::locked(text, &mut room).unwrap().archives.is_some();
    assert!(read());
    assert!(!read());
}

/// Class: a package without the patch that the lockfile asks for, called the one it asks for.
#[test]
fn a_package_that_is_patched_has_no_archive() {
    for (key, is_patched) in [
        ("a@1.0.0", true),
        ("a", true),
        ("a@^1", true),
        ("a@2.0.0", true),
        ("ab@1.0.0", false),
        ("'@a/a'", false),
    ] {
        for value in [" abc", "\n    hash: abc\n    path: patches/a.patch"] {
            let text = nine("  a@1.0.0:\n    resolution: {integrity: sha512-good==}\n");
            let patches = format!("patchedDependencies:\n  {key}:{value}\n\npackages:");
            let text = text.replacen("packages:", &patches, 1);
            let own = archive_of(&text, "a@1.0.0").unwrap();
            assert_eq!(own.is_none(), is_patched, "{key}{value}");
            assert!(locked(&text).unwrap().packages.contains_key("a@1.0.0"));
        }
    }
    let package = Package {
        name: "a".to_owned(),
        version: "1.0.0".to_owned(),
    };
    for (step, is_kept) in [
        ("a@1.0.0", true),
        ("a@1.0.0_b@1.0.0", true),
        ("a@1.0.0_patch_hash=abc", false),
        ("a@1.0.0_patch_hash=abc_b@1.0.0", false),
        ("a@1.0.0_b@1.0.0_patch_hash=abc", false),
    ] {
        assert_eq!(is_kept_in(step, &package), is_kept, "{step}");
    }
}

/// Class: another package than the one of its name put in its place, by a name that the lockfile does not have.
#[test]
fn a_name_that_is_not_a_packages_own_is_told_where_pnpm_writes_one() {
    let of = |text: &str| {
        let text = format!("lockfileVersion: '9.0'\n\n{text}");
        let mut all: Vec<_> = locked(&text).unwrap().aliases.into_iter().collect();
        all.sort_unstable();
        all.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
    };
    assert_eq!(
        of(
            "importers:\n\n  .:\n    devDependencies:\n      a:\n        specifier: x@1\n        version: b@1.0.0\n\npackages:\n\n  \
            z@1.0.0:\n    resolution: {integrity: sha512-aa==}\n    deprecated: |-\n      c: evil@1.0.0\n\nsnapshots:\n\n  z@1.0.0:\n    \
            optionalDependencies:\n      d: b@1.0.0\n    transitivePeerDependencies:\n      - e\n"
        ),
        ["a", "d"]
    );
    assert_eq!(
        of("dependencies:\n  a:\n    specifier: x\n    version: /b@1.0.0(c@1.0.0)\n"),
        ["a"]
    );
    for none in [
        "overrides:\n  a: npm:b@1.0.0\n",
        "settings:\n  a: b@1.0.0\n",
        "snapshots:\n  z@1.0.0:\n    a: b@1.0.0\n",
        "snapshots:\n  z@1.0.0:\n    dependencies:\n      a: b@1.0.0\n# not as pnpm writes it\n",
    ] {
        assert_eq!(of(none).len(), 0, "{none:?}");
    }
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

/// The start of the script of pnpm 10.10 to 11.6.
const START: &str = r#"#!/bin/sh
basedir=$(dirname "$(echo "$0" | sed -e 's,\\,/,g')")

case `uname` in
    *CYGWIN*|*MINGW*|*MSYS*)
        if command -v cygpath > /dev/null 2>&1; then
            basedir=`cygpath -w "$basedir"`
        fi
    ;;
esac

"#;

fn runs(text: &str) -> Option<&str> {
    script(text).map(|script| script.target)
}

/// The script pnpm makes in the `.bin` of a project at `/root` for `target`.
fn by_ten(target: &str) -> String {
    let path = "/root/node_modules/.pnpm/a@1.0.0/node_modules/a/node_modules:/root/node_modules/.pnpm/node_modules";
    format!(
        "{START}if [ -z \"$NODE_PATH\" ]; then\n  export NODE_PATH=\"{path}\"\nelse\n  export \
         NODE_PATH=\"{path}:$NODE_PATH\"\nfi\nif [ -x \"$basedir/node\" ]; then\n  exec \"$basedir/node\"  \
         \"$basedir/{target}\" \"$@\"\nelse\n  exec node  \"$basedir/{target}\" \"$@\"\nfi\n"
    )
}

/// Class: a script of the project's taken for pnpm's.
#[test]
fn a_script_is_pnpms_to_the_last_character_or_not_at_all() {
    let good = by_ten("../a/cmd.js");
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
    let by_node = by_ten("../a/bin/a");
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
    let lock = pnpm_lock(&[("a@1.0.0", &of), ("@s/b@1.0.0", &of)]);
    let registries = "registries:\n  default: https://registry.npmjs.org/\n";
    rig.write(&[
        ("pnpm-lock.yaml", &lock),
        ("node_modules/.modules.yaml", registries),
        ("node_modules/.pnpm/lock.yaml", "x"),
        ("node_modules/.bin/a", &by_ten("../a/cmd.js")),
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
        let found = &found.unwrap()["npm"];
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

/// Class: a link that leads to a package of the lockfile, and to another than the lockfile has there: for a folder of the project, and for a
/// package that needs one.
#[test]
fn a_link_in_or_to_pnpms_store_to_another_version_leaves_a_doubt() {
    let of = integrity(b"any");
    let nine = |b_needs: &str| {
        let kept = |name: &str| format!("  {name}:\n    resolution: {{integrity: {of}}}\n\n");
        let needs = |version: &str| format!("    dependencies:\n      a: {version}\n");
        format!(
            "lockfileVersion: '9.0'\n\nimporters:\n\n  .:\n    dependencies:\n      a:\n        specifier: ^2.0.0\n        \
             version: 2.0.0\n\n  in/w:\n    devDependencies:\n      a:\n        specifier: ^1.0.0\n        version: 1.0.0(b@1.0.0)\n\n\
             packages:\n\n{}{}{}snapshots:\n\n  a@1.0.0: {{}}\n\n  a@2.0.0: {{}}\n\n  b@1.0.0(c@1.0.0):\n{}\n  b@1.0.0(c@2.0.0):\n{}",
            kept("a@1.0.0"),
            kept("a@2.0.0"),
            kept("b@1.0.0"),
            needs(b_needs),
            needs("1.0.0"),
        )
    };
    let six = "lockfileVersion: '6.0'\n\ndependencies:\n  a:\n    specifier: ^2.0.0\n    version: 2.0.0\n\npackages:\n\n  \
               /b@1.0.0(c@1.0.0):\n    resolution: {integrity: sha512-aa==}\n    dependencies:\n      a: 1.0.0\n";
    // Where the folder of `b` is, and the versions the links of the project, of its folder `in/w` and of `b` lead to.
    let doubted = |lock: &str, versions: [&str; 3]| -> Vec<String> {
        let rig = Rig::bare();
        let npm = Npm::new(&rig);
        let store = "node_modules/.pnpm";
        for (name, version, step) in [
            ("a", "1.0.0", "a@1.0.0"),
            ("a", "2.0.0", "a@2.0.0"),
            ("b", "1.0.0", "b@1.0.0_c@1.0.0"),
        ] {
            let at = format!("{store}/{step}/node_modules/{name}");
            let manifest = format!(r#"{{"name":"{name}","version":"{version}"}}"#);
            npm.install_files(&at, name, version, &[("package.json", &manifest)]);
        }
        rig.write(&[("pnpm-lock.yaml", lock)]);
        let [own, inner, of_b] = versions.map(|v| format!("a@{v}/node_modules/a"));
        for (to, path) in [
            (format!(".pnpm/{own}"), "node_modules/a".to_owned()),
            (
                format!("../../../node_modules/.pnpm/{inner}"),
                "in/w/node_modules/a".to_owned(),
            ),
            (
                format!("../../{of_b}"),
                format!("{store}/b@1.0.0_c@1.0.0/node_modules/a"),
            ),
        ] {
            let path = rig.at("p").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            symlink(to, path).unwrap();
        }
        let found = rig.composed(&rig.at("p"), &[]).1.unwrap()["npm"].clone();
        assert_eq!(found.loose, 0, "{:?}", found.loose_list);
        let doubted = found.doubted_list.unwrap();
        let is_so = |one: &crate::state::PackageDoubted| {
            one.why == [crate::state::PackageDoubt::OtherVersion]
        };
        assert!(doubted.iter().all(is_so), "{doubted:?}");
        let claims = doubted.into_iter().map(|one| one.claims.unwrap());
        claims.collect()
    };
    let lock = nine("1.0.0");
    assert_eq!(doubted(&lock, ["2.0.0", "1.0.0", "1.0.0"]), [""; 0]);
    assert_eq!(doubted(&lock, ["1.0.0", "1.0.0", "1.0.0"]), ["a@1.0.0"]);
    assert_eq!(doubted(&lock, ["2.0.0", "2.0.0", "1.0.0"]), ["a@2.0.0"]);
    assert_eq!(doubted(&lock, ["2.0.0", "1.0.0", "2.0.0"]), ["a@2.0.0"]);
    // With other peers it has the other one, and the folder's name does not tell the two apart for good.
    let either = nine("2.0.0");
    assert_eq!(doubted(&either, ["2.0.0", "1.0.0", "2.0.0"]), [""; 0]);
    // Of what has no version nothing is told, nor of a folder the lockfile does not have.
    let linked = lock.replace("version: 1.0.0(b@1.0.0)", "version: link:../../a");
    assert_eq!(doubted(&linked, ["2.0.0", "2.0.0", "1.0.0"]), [""; 0]);
    assert_eq!(doubted(six, ["2.0.0", "2.0.0", "1.0.0"]), [""; 0]);
    assert_eq!(doubted(six, ["1.0.0", "1.0.0", "1.0.0"]), ["a@1.0.0"]);
    assert_eq!(doubted(six, ["2.0.0", "1.0.0", "2.0.0"]), ["a@2.0.0"]);
}

/// Class: a script that makes a package's command look among the test files, which no answer compares.
#[test]
fn a_script_that_looks_among_the_test_files_is_a_file_like_any_other() {
    let good = by_ten("../a/cmd.js");
    let whole = "/root/node_modules/.pnpm/";
    for place in [
        "/root/.explosive-sandbox/tests/node_modules/.pnpm/",
        "/root/.explosive-sandbox/tests/deep/node_modules/.pnpm/",
        "/root/.Explosive-Sandbox/te\u{17f}ts/node_modules/.pnpm/",
        "/root/.explosive-sandbox//./tests/node_modules/.pnpm/",
        "/root/node_modules/.pnpm/.explosive-sandbox/tests/",
    ] {
        assert_eq!(runs(&good.replace(whole, place)), None, "{place}");
    }
    let beside = good.replace(
        whole,
        "/root/.explosive-sandbox/tests-2/node_modules/.pnpm/",
    );
    assert_eq!(runs(&beside), Some("../a/cmd.js"));
}

/// The later forms, whose folders are from the script's own: known by what is left of them too.
#[test]
fn the_folders_of_a_later_script_are_given_to_be_judged() {
    let later = |folders: &str, target: &str| {
        format!(
            "#!/bin/sh\nif [ -z \"$NODE_PATH\" ]; then\n  export NODE_PATH={folders}\nelse\n  export NODE_PATH={folders}:\"$NODE_PATH\"\nfi\n\
             exec node  \"$basedir_win\"/'{target}' \"$@\"\nexec node  \"$basedir_abs\"/'{target}' \"$@\"\n# cmd-shim-target={target}\n"
        )
    };
    let folders =
        "\"$basedir_abs\"/'../.pnpm/a@1/node_modules':\"$basedir_abs\"/'../.pnpm/node_modules'";
    let good = later(folders, "../a/cmd.js");
    let hash = std::cell::RefCell::new(String::new());
    script_of(&good, &|found| {
        *hash.borrow_mut() = found.to_owned();
        true
    });
    let hash = hash.into_inner();
    let read = |text: &str| {
        let script = script_of(text, &|found| found == hash)?;
        Some((script.target.to_owned(), script.folders.join(" ")))
    };
    let both = "../.pnpm/a@1/node_modules ../.pnpm/node_modules";
    assert_eq!(read(&good), Some(("../a/cmd.js".into(), both.into())));
    // Another package has the same script, and the project's folders are given as they are.
    assert_eq!(read(&later(folders, "../b/x.js")).unwrap().0, "../b/x.js");
    let out = folders.replace("../.pnpm/node_modules", "../../src");
    assert!(
        read(&later(&out, "../a/cmd.js"))
            .unwrap()
            .1
            .ends_with("../../src")
    );
    for (from, to) in [
        ("#!/bin/sh\n", "#!/bin/sh\nevil\n"),
        (
            "$basedir_win\"/'../a/cmd.js'",
            "$basedir_win\"/'../a/evil.js'",
        ),
        ("target=../a/cmd.js\n", "target=../a/cmd.js\nevil\n"),
        ("target=../a/cmd.js", "target=$(evil)"),
        (":\"$NODE_PATH\"", ":\"$NODE_PATH\";evil"),
        ("'../.pnpm/node_modules'", "\"../.pnpm/node_modules\""),
        ("../.pnpm/a@1/node_modules", "../.pnpm/$(evil)/node_modules"),
        ("../a/cmd.js", "../a/c\u{2}"),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good, "{from:?}");
        assert_eq!(read(&bad), None, "{from:?} as {to:?}");
    }
}

/// Class: a registry of the user's for every name, of which pnpm 12 leaves no trace in the project.
#[test]
fn a_name_is_public_when_the_public_registrys_word_on_the_archive_is_at_hand() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    let a = [("package.json", r#"{"name":"@s/a","version":"1.0.0"}"#)];
    npm.install_files(
        "node_modules/.pnpm/@s+a@1.0.0/node_modules/@s/a",
        "@s/a",
        "1.0.0",
        &a,
    );
    let of = integrity(b"a");
    let lock = pnpm_lock(&[("@s/a@1.0.0", &of)]);
    rig.write(&[
        ("pnpm-lock.yaml", &lock),
        ("node_modules/.modules.yaml", "{\n  \"hoistPattern\": []\n}"),
    ]);
    let claimed = || {
        let (members, _) = rig.composed(&rig.at("p"), &[]);
        members.list.iter().any(|m| m.contains(";kind=claimed;"))
    };
    let word = |folder: &str, hash: &str| {
        let path = rig.at("pnpm").join(folder);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!(r#"{{"dist":{{"integrity":"{hash}"}}}}"#)).unwrap();
        let is = claimed();
        std::fs::remove_file(path).unwrap();
        is
    };
    assert!(!claimed());
    for folder in [
        "metadata-v1.3/registry.npmjs.org/@s/a.json",
        "v11/metadata/registry.npmjs.org/@s/a.jsonl",
        "v12/metadata/https%3A+registry.npmjs.org/@s/a.jsonl",
        "v12/metadata-full/https%3A+registry.npmjs.org/@s/a.jsonl",
    ] {
        assert!(word(folder, &of), "{folder}");
        assert!(!word(folder, &integrity(b"another")), "{folder}");
    }
    for other in [
        "v12/metadata/https%3A+x.example/@s/a.jsonl",
        "v12/metadata/https%3A+registry.npmjs.org/a.jsonl",
    ] {
        assert!(!word(other, &of), "{other}");
    }
}

/// What a shell reads of `text` as more than words: without its comments and what is between its quotes. Between double quotes what follows a `$`
/// or a backquote is kept.
fn skeleton(text: &str) -> String {
    let mut out = String::new();
    let mut all = text.chars().peekable();
    let mut start = true;
    while let Some(c) = all.next() {
        match c {
            '#' if start => while all.next_if(|c| *c != '\n').is_some() {},
            '\'' => {
                while all.next().is_some_and(|c| c != '\'') {}
                out.push('q');
            }
            '"' => {
                out.push('Q');
                let mut read = false;
                while let Some(c) = all.next().filter(|c| *c != '"') {
                    read |= matches!(c, '$' | '`' | '\\');
                    if read {
                        out.push(c);
                    }
                }
            }
            c => out.push(c),
        }
        start = c == '\n';
    }
    out
}

/// Class: a command put in a script that still counts as pnpm's. Whatever is put wherever, a script that is let through is to a shell what
/// it was, but for words between quotes and comments.
#[test]
fn nothing_put_anywhere_in_a_script_is_read_by_a_shell() {
    let own = |path: &str| format!("\"$basedir_abs\"/'{path}'");
    let (one, two) = (
        "/r/node_modules/.pnpm/a@1/node_modules",
        "/r/node_modules/.pnpm/node_modules",
    );
    let forms = [
        (
            format!("\"{one}:{two}\""),
            format!("\"{one}:{two}:$NODE_PATH\""),
        ),
        (
            format!("'{one}:{two}'"),
            format!("'{one}:{two}':\"$NODE_PATH\""),
        ),
        (
            own("../a/node_modules"),
            format!("{}:\"$NODE_PATH\"", own("../a/node_modules")),
        ),
    ];
    for (first, second) in forms {
        let good = format!(
            "#!/bin/sh\nif [ -z \"$NODE_PATH\" ]; then\n  export NODE_PATH={first}\nelse\n  export NODE_PATH={second}\nfi\n\
             exec node  \"$basedir_abs\"/'../a/cmd.js' \"$@\"\n# cmd-shim-target=../a/cmd.js\n"
        );
        let hash = std::cell::RefCell::new(String::new());
        let keep = |found: &str| {
            *hash.borrow_mut() = found.to_owned();
            true
        };
        assert!(script_of(&good, &keep).is_some(), "{good}");
        let hash = hash.into_inner();
        let is_read = |text: &str| script_of(text, &|found| found == hash).is_some();
        let want = skeleton(&good);
        let judge = |text: &str| assert!(!is_read(text) || skeleton(text) == want, "{text}");
        let puts = [
            ";evil;",
            "$(evil)",
            "`evil`",
            "\nevil\n",
            "'",
            "\"",
            "\\",
            " evil ",
            "&evil&",
            "|evil",
            ">x",
            ":",
            "/",
            "#",
            "$basedir_abs/",
            "';evil;'",
            "\";evil;\"",
        ];
        for at in 0..=good.len() {
            for put in puts {
                judge(&format!("{}{put}{}", &good[..at], &good[at..]));
            }
        }
        // The same in both lines, as one who knows the form would do.
        for folder in [
            ";evil;",
            "/x;evil;/node_modules/.pnpm/node_modules",
            "$basedir_abs;evil;/node_modules",
            "$basedir_abs/;evil;/node_modules",
            "$(evil)/node_modules/.pnpm/node_modules",
            "/$(evil)/node_modules/.pnpm/node_modules",
        ] {
            for quote in ["", "'", "\""] {
                // As the first form has it, with those set before between the same quotes. A folder from the script's own is let through so.
                if !folder.starts_with("$basedir_abs/") {
                    let more = format!("{quote}{folder}:$NODE_PATH{quote}");
                    let word = format!("{quote}{folder}{quote}");
                    judge(&good.replace(&second, &more).replace(&first, &word));
                }
                let word = format!("{quote}{folder}{quote}");
                judge(
                    &good
                        .replace(&second, &format!("{word}:\"$NODE_PATH\""))
                        .replace(&first, &word),
                );
                let more = format!("{first}:{word}");
                judge(
                    &good
                        .replace(&second, &format!("{more}:\"$NODE_PATH\""))
                        .replace(&first, &more),
                );
            }
        }
    }
}
