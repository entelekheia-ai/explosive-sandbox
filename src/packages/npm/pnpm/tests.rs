// SPDX-License-Identifier: Apache-2.0
//! What pnpm writes, as it writes it and as a project could.

use std::os::unix::fs::{PermissionsExt, symlink};

use super::*;
use crate::compose::tests::Rig;
use crate::packages::npm::tests::{Npm, integrity};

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
    let lock = format!(
        "lockfileVersion: '9.0'\n\npackages:\n\n  a@1.0.0:\n    resolution: {{integrity: {of}}}\n\n  '@s/b@1.0.0':\n    \
         resolution: {{integrity: {of}}}\n"
    );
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
    let lock = format!(
        "lockfileVersion: '9.0'\n\npackages:\n\n  '@s/a@1.0.0':\n    resolution: {{integrity: {of}}}\n"
    );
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
