// SPDX-License-Identifier: Apache-2.0
//! Class: a step given by a lockfile that does not govern the folder, that has no archive for the package, or that is read here otherwise than its tool
//! reads it. `locked` says that a lockfile of the commit that governs the folder has the hash of this archive for this package. That is told from lockfiles alone,
//! and says nothing of what the tool would install today. What npm and pnpm make of each lockfile was seen with npm 11.20.0 and pnpm 10.33.0.

use super::*;

const LOCK: &str = "package-lock.json";
const SHRINKWRAP: &str = "npm-shrinkwrap.json";

/// What npm's lockfile says of zebra at its folder, with `more` in the place of what it has.
fn entry(s: &Sample, more: Value) -> Value {
    let own: Value = serde_json::from_str(&s.own()).unwrap();
    let mut entry = own["packages"][&s.at()].clone();
    let all = entry.as_object_mut().unwrap();
    all.extend(more.as_object().unwrap().clone());
    all.retain(|_, value| !value.is_null());
    entry
}

/// The text of one of npm's lockfiles.
fn lockfile(packages: Value) -> String {
    json!({"lockfileVersion": 3, "packages": packages}).to_string()
}

/// Zebra as it was published at `at` below `folder`, whose lockfile has `packages`.
fn npms(w: &World, s: &Sample, folder: &str, at: &str, packages: Value) {
    w.install(s.tool, &join(folder, at), &s.good);
    track(w, &join(folder, LOCK), &lockfile(packages));
}

type Does<'a> = &'a dyn Fn(&World, &Sample);
type Case<'a> = (&'a str, bool, Does<'a>);

/// Fails unless a lockfile names zebra in just the cases that say so. In each it is as its archive: that is still told, and its registry still
/// vouches for it.
fn check(cases: &[Case]) {
    for (what, is_locked, make) in cases {
        let world = World::new(&[&Npms]);
        let sample = sample(&world, &Npms);
        make(&world, &sample);
        let id = world.start(&[], "");
        let told = world.ask(&id, "", None, None);
        let what = format!("{what}\n{}\n{}", told.report, told.line["sets"]);
        let step = if *is_locked { "locked" } else { "none" };
        assert_eq!(told.report["vouched"], json!({"npm": {step: 1}}), "{what}");
        assert_eq!(told.report["result"] == "verified", *is_locked, "{what}");
        let sets = told.line["sets"].to_string();
        assert_eq!(sets.contains(";lock="), *is_locked, "{what}");
        assert_eq!(told.line["data"]["packages"]["npm"]["intact"], 1, "{what}");
        let told = world.ask_signer(&world.rig.at("npm"), &id, "", None);
        let what = format!("{what}\n{}", told.report);
        assert_eq!(
            told.report["vouched"],
            json!({"npm": {"signed": 1}}),
            "{what}"
        );
        let outside = if *is_locked {
            json!({})
        } else {
            json!({"npm": 1})
        };
        assert_eq!(told.report["outsideLockfile"], outside, "{what}");
    }
}

#[test]
fn a_lockfile_beside_or_nearer_leaves_the_other_no_word() {
    // In the folder `sub`, with the lockfile above it.
    let above = |w: &World, s: &Sample| {
        let at = format!("sub/{}", s.at());
        // Or all of the folder is one member.
        track(w, "sub/x", "1");
        npms(w, s, "", &at, json!({at.clone(): entry(s, json!({}))}));
    };
    let with = |path: &'static str, body: Body| {
        move |w: &World, s: &Sample| {
            above(w, s);
            w.write(path, &body);
            w.track(path);
        }
    };
    let text = || Body::File(lockfile(json!({})));
    let link = || Body::Link("src/x".to_owned());
    check(&[
        ("none", true, &above),
        ("beside", false, &with(SHRINKWRAP, text())),
        (
            "beside, in other letters",
            false,
            &with("NPM-ShrinkWrap.json", text()),
        ),
        ("beside, a link", false, &with(SHRINKWRAP, link())),
        (
            "beside, a folder",
            false,
            &with("npm-shrinkwrap.json/x", text()),
        ),
        ("nearer", false, &with("sub/npm-shrinkwrap.json", text())),
        (
            "nearer, in other letters",
            false,
            &with("sub/Package-Lock.json", text()),
        ),
        (
            "nearer, with a letter that a disk takes for another",
            false,
            &with("sub/pac\u{212a}age-loc\u{212a}.j\u{17f}on", text()),
        ),
        // Not on the way to the package.
        ("elsewhere", true, &with("src/npm-shrinkwrap.json", text())),
        ("of pnpm", true, &with("pnpm-lock.yaml", text())),
        (
            "of another name",
            true,
            &with("npm-shrinkwrap.json.bak", text()),
        ),
    ]);
}

#[test]
fn a_lockfile_vouches_only_where_no_outer_one_says_another_thing() {
    let over = |of: fn(&Sample) -> Value| {
        move |w: &World, s: &Sample| {
            npms(w, s, "sub", &s.at(), json!({s.at(): entry(s, json!({}))}));
            let packages = json!({format!("sub/{}", s.at()): of(s)});
            track(w, LOCK, &lockfile(packages));
        }
    };
    let file = |path: &'static str, text: &'static str| {
        move |w: &World, s: &Sample| {
            npms(w, s, "sub", &s.at(), json!({s.at(): entry(s, json!({}))}));
            if !text.is_empty() {
                track(w, path, text);
            }
        }
    };
    let link = |w: &World, s: &Sample| {
        file("", "")(w, s);
        w.write(LOCK, &Body::Link("src/x".to_owned()));
        w.track(LOCK);
    };
    let beside = |w: &World, s: &Sample| {
        over(|s| entry(s, json!({})))(w, s);
        track(w, SHRINKWRAP, r#"{"packages":{}}"#);
    };
    let two = |w: &World, s: &Sample| {
        // The one between says the same, and the outermost another thing.
        let at = format!("in/sub/{}", s.at());
        npms(
            w,
            s,
            "in/sub",
            &s.at(),
            json!({s.at(): entry(s, json!({}))}),
        );
        let own = json!({format!("sub/{}", s.at()): entry(s, json!({}))});
        track(w, "in/package-lock.json", &lockfile(own));
        let other = entry(s, json!({"version": "2.0.0"}));
        track(w, LOCK, &lockfile(json!({at: other})));
    };
    check(&[
        ("none", true, &file("", "")),
        ("the same", true, &over(|s| entry(s, json!({})))),
        (
            "the same with no address",
            true,
            &over(|s| entry(s, json!({"resolved": null}))),
        ),
        (
            "no entry",
            true,
            &file(LOCK, r#"{"packages":{"":{},"node_modules/a":{}}}"#),
        ),
        (
            "another version",
            false,
            &over(|s| entry(s, json!({"version": "2.0.0"}))),
        ),
        (
            "another name",
            false,
            &over(|s| entry(s, json!({"name": "quagga"}))),
        ),
        (
            "another hash",
            false,
            &over(|s| entry(s, json!({"integrity": integrity(b"another")}))),
        ),
        (
            "no hash",
            false,
            &over(|s| entry(s, json!({"integrity": null}))),
        ),
        (
            "the same, from the archive of another package",
            false,
            &over(|s| entry(s, json!({"inBundle": true}))),
        ),
        ("no version", false, &over(|_| json!({}))),
        ("a link", false, &over(|s| entry(s, json!({"link": true})))),
        ("the outermost of three", false, &two),
        (
            "the same, with one beside it that npm goes by",
            false,
            &beside,
        ),
        (
            "another version, of the folder in other letters",
            false,
            &file(
                LOCK,
                r#"{"packages":{"SUB/node_modules/zebra":{"version":"2.0.0"}}}"#,
            ),
        ),
        ("no JSON", false, &file(LOCK, "{")),
        ("no packages", false, &file(LOCK, r#"{"dependencies":{}}"#)),
        (
            "packages twice",
            false,
            &file(LOCK, r#"{"packages":{},"packages":{}}"#),
        ),
        (
            "a folder that is not plain",
            false,
            &file(LOCK, r#"{"packages":{"./a":{}}}"#),
        ),
        (
            "in other letters",
            false,
            &file("Package-lock.json", r#"{"packages":{}}"#),
        ),
        ("a folder", false, &file("package-lock.json/x", "1")),
        ("a link to another file", false, &link),
        (
            "one that npm goes by in its place",
            false,
            &file(SHRINKWRAP, r#"{"packages":{}}"#),
        ),
    ]);
}

/// npm takes the folder of an entry as a path, and so what is not plain is a second name for another.
#[test]
fn a_lockfile_with_a_folder_written_in_another_way_vouches_for_nothing() {
    let with = |folder: &'static str| {
        move |w: &World, s: &Sample| {
            let mut packages = json!({s.at(): entry(s, json!({}))});
            packages[folder] = json!({"version": "2.0.0"});
            npms(w, s, "", &s.at(), packages);
        }
    };
    check(&[
        ("the project", true, &with("")),
        ("another folder", true, &with("node_modules/zebras")),
        ("a step that stays", false, &with("./node_modules/zebra")),
        ("one of another", false, &with("./node_modules/quagga")),
        (
            "a step that goes up",
            false,
            &with("node_modules/x/../zebra"),
        ),
        ("out of the project", false, &with("../x")),
        ("an empty step", false, &with("node_modules//zebra")),
        ("a slash at its end", false, &with("node_modules/zebra/")),
        ("a slash at its start", false, &with("/node_modules/zebra")),
        ("a backslash", false, &with("node_modules\\zebra")),
        ("other letters", false, &with("node_modules/ZEBRA")),
        ("other letters above", false, &with("Node_Modules/zebra")),
    ]);
}

/// npm takes these from the archive of the package they are in, or by the lockfile in that one.
#[test]
fn an_entry_of_what_comes_with_another_package_vouches_for_nothing() {
    let in_quagga = |outer: Value, own: Value, more: Option<&'static str>| {
        move |w: &World, s: &Sample| {
            let quagga = "packages/quagga/node_modules/quagga";
            let at = format!("{quagga}/{}", s.at());
            track(w, "packages/quagga/x", "1");
            // Quagga is not there as a package but as the folder of one, tracked.
            if let Some(more) = more {
                write(w, &format!("{quagga}/{more}"), "{}");
            }
            npms(
                w,
                s,
                "",
                &at,
                json!({quagga: outer, at.clone(): entry(s, own.clone())}),
            );
        }
    };
    // With the folder of the outer package a package too, nothing vouches for that one, so its own count is told apart.
    let judge = |what: &str, is_locked: bool, make: &dyn Fn(&World, &Sample)| {
        let world = World::new(&[&Npms]);
        let sample = sample(&world, &Npms);
        make(&world, &sample);
        let told = world.run(&[], true);
        let sets = told.line["sets"]["over"].as_array().unwrap().iter();
        let mut own = sets.filter(|m| m.as_str().unwrap().contains("zebra"));
        let own = own.next().unwrap().as_str().unwrap();
        assert_eq!(own.contains(";lock="), is_locked, "{what}: {own}");
    };
    let none = || json!({});
    judge("plain", true, &in_quagga(none(), none(), None));
    for no in [json!(false), json!([]), Value::Null] {
        let own = json!({"inBundle": no});
        judge(
            "no bundle",
            true,
            &in_quagga(json!({"bundleDependencies": no}), own, None),
        );
    }
    judge(
        "in a bundle",
        false,
        &in_quagga(none(), json!({"inBundle": true}), None),
    );
    let bundles = json!({"bundleDependencies": ["any"]});
    judge(
        "in one with a bundle",
        false,
        &in_quagga(bundles, none(), None),
    );
    let has = json!({"hasShrinkwrap": true});
    judge(
        "in one that says it has a lockfile",
        false,
        &in_quagga(has, none(), None),
    );
    judge(
        "in one with a lockfile",
        false,
        &in_quagga(none(), none(), Some(SHRINKWRAP)),
    );
    // npm does not read this one there.
    judge(
        "in one with the other lockfile",
        true,
        &in_quagga(none(), none(), Some(LOCK)),
    );
}

/// Both tools go by the lockfile above also when they are run in the folder of the workspace, and take away or replace what that one does not have.
#[test]
fn a_lockfile_in_a_workspace_of_the_one_above_vouches_for_nothing() {
    let npm = |packages: Value| {
        move |w: &World, s: &Sample| {
            npms(w, s, "sub", &s.at(), json!({s.at(): entry(s, json!({}))}));
            // A link that the lockfile can have to the folder.
            w.write("node_modules/sub", &Body::Link("../sub".to_owned()));
            w.track("node_modules/sub");
            track(w, "sub/package.json", r#"{"name":"sub"}"#);
            track(w, LOCK, &lockfile(packages.clone()));
        }
    };
    let link = |to: &str| json!({"node_modules/sub": {"resolved": to, "link": true}});
    check(&[
        (
            "nothing of it",
            true,
            &npm(json!({"": {}, "sub2": {}, "su": {}})),
        ),
        (
            "the workspace",
            false,
            &npm(json!({"sub": {"version": "1.0.0"}})),
        ),
        ("in other letters", false, &npm(json!({"SUB": {}}))),
        ("a link to it", false, &npm(link("sub"))),
        ("a link to it, in another way", false, &npm(link("./sub/"))),
    ]);
    let pnpm = |importers: &'static str, package: &'static str| {
        move |w: &World, s: &Sample| {
            kept(w, s, "sub", "zebra@1.0.0");
            track(w, "sub/pnpm-lock.yaml", &pnpms(s, &s.hash));
            let text = format!(
                "lockfileVersion: '9.0'\n\nimporters:\n\n{importers}\npackages:\n\n  {package}:\n    resolution: {{integrity: {}}}\n\nsnapshots:\n\n  {package}: {{}}\n",
                s.hash
            );
            track(w, "pnpm-lock.yaml", &text);
        }
    };
    let (own, quagga) = ("  .: {}\n", "quagga@1.0.0");
    for (what, want, make) in [
        ("nothing of it", true, pnpm(own, quagga)),
        ("another one", true, pnpm("  .: {}\n\n  sub2: {}\n", quagga)),
        (
            "the workspace",
            false,
            pnpm("  .: {}\n\n  sub: {}\n", quagga),
        ),
        (
            "the workspace, with what it has",
            false,
            pnpm(
                "  sub:\n    dependencies:\n      quagga:\n        version: 1.0.0\n",
                quagga,
            ),
        ),
        // It asks for the same archive.
        ("the package too", true, pnpm("  sub: {}\n", "zebra@1.0.0")),
    ] {
        assert_eq!(is_named(&make), (want, json!(1)), "{what}");
    }
}

/// `locked` is decided from lockfiles alone: what the project tells its tool to do with them takes no step away, and gives none.
#[test]
fn no_setting_changes_what_a_lockfile_names() {
    for (path, text) in [
        (".npmrc", "package-lock=false\nshrinkwrap=false\n"),
        (".npmrc", "lockfile=false\nlockfile-dir=x\n"),
        (
            "pnpm-workspace.yaml",
            "useLockfile: false\nlockfileDir: x\n",
        ),
        ("package.json", r#"{"dependencies":{"zebra":"2.0.0"}}"#),
        (".pnpmfile.cjs", "module.exports = {}\n"),
    ] {
        for is_pnpms in [false, true] {
            let make = |w: &World, s: &Sample| {
                if is_pnpms {
                    kept(w, s, "", "zebra@1.0.0");
                    track(w, "pnpm-lock.yaml", &pnpms(s, &s.hash));
                } else {
                    npms(w, s, "", &s.at(), json!({s.at(): entry(s, json!({}))}));
                }
                track(w, path, text);
            };
            assert_eq!(is_named(&make), (true, json!(1)), "{path}, {is_pnpms}");
        }
    }
}

/// Class: a package called locked by an entry that is of no archive: npm passes over the hash of what it takes from git, and a folder has none. Each address was
/// given to npm-package-arg 14, as npm 11.20.0 has it.
#[test]
fn an_entry_with_an_address_that_is_no_archives_names_nothing() {
    let named = |to: Value| {
        let make = |w: &World, s: &Sample| {
            let own = entry(s, json!({"resolved": to}));
            npms(w, s, "", &s.at(), json!({s.at(): own}));
        };
        let (is_named, intact) = is_named(&make);
        // It is still compared.
        assert_eq!(intact, 1, "{to}");
        is_named
    };
    assert!(named(Value::Null), "none");
    for to in [
        "https://registry.npmjs.org/zebra/-/zebra-1.0.0.tgz",
        "http://localhost:4873/zebra/-/zebra-1.0.0.tgz",
        "https://npm.example/download/@s/zebra/1.0.0/0a1b2c",
        "https://npm.example/zebra.tgz?x=1#y",
        "https://codeload.github.com/x/zebra/tar.gz/v1",
        "https://github.com/x/zebra/archive/v1.tar.gz",
        "https://github.com/x/zebra/releases/download/v1/zebra.tgz",
        "https://bitbucket.org/x/zebra/get/v1.tar.gz",
        "https://gitlab.com/x/zebra/-/archive/v1/zebra.tar.gz",
        "https://gitlab.com/api/v4/projects/1/packages/npm/zebra/-/zebra-1.0.0.tgz",
        "https://gist.github.com/x/zebra/raw/zebra.tgz",
        "https://git.sr.ht/~x/zebra/archive/v1.tar.gz",
        "file:zebra.tgz",
        "file:../a b/zebra-1.0.0.tar.gz",
        "file:///x/zebra.TAR",
    ] {
        assert!(named(json!(to)), "{to}");
    }
    for to in [
        "",
        "zebra.tgz",
        "./zebra.tgz",
        "1.0.0",
        "npm:zebra@1.0.0",
        "git+https://git.example/zebra.git#0a1b2c",
        "git+ssh://git@github.com/x/zebra.git#0a1b2c",
        "git+file:///x/zebra.tgz",
        "git://git.example/zebra.tgz",
        "git@github.com:x/zebra.git",
        "ssh://git@git.example/zebra.tgz",
        "github:x/zebra",
        "x/zebra",
        "gist:0a1b2c",
        "https://github.com/x/zebra",
        "https://github.com/x/zebra.git#0a1b2c",
        "https://github.com/x/zebra.tgz",
        "https://github.com/x/zebra/tree/zebra.tgz",
        "https://github.com/x/zebra/",
        "https://github.com/x/zebra#/archive/v1.tar.gz",
        "https://github.com/x/zebra?/archive/v1.tar.gz",
        "https://www.github.com/x/zebra",
        "https://GitHub.com/x/zebra.tgz",
        "https://gith%75b.com/x/zebra.tgz",
        "https://\u{ff47}ithub.com/x/zebra.tgz",
        "https://u:p@github.com/x/zebra.tgz",
        "https://github.com:443/x/zebra.tgz",
        "https://github.com:99999/x/tree/zebra.tgz",
        "https://github.com:/x/tree/zebra.tgz",
        "https://github.com/x/zebra/archive/../../zebra.tgz",
        "https://github.com/x/zebra/archive/%2E./../zebra.tgz",
        "https://github.com\\x/zebra/archive/x.tgz",
        "https://github.com/x/zebra/arc\thive",
        "https:/github.com/x/zebra/a.tgz",
        "https://bitbucket.org/x/zebra/downloads/zebra.tgz",
        "https://gitlab.com/x/zebra.tgz",
        "https://gist.github.com/x/zebra.tgz",
        "https://git.sr.ht/~x/zebra.tgz",
        "https://npm.example",
        "https://npm.example/",
        "https://npm.example/zebra/",
        "https:///zebra.tgz",
        " https://npm.example/zebra.tgz",
        "HTTPS://npm.example/zebra.tgz",
        "ftp://npm.example/zebra.tgz",
        "file:../zebra",
        "file:zebra.tgz/",
        "file:zebra.zip",
        "file:",
    ] {
        assert!(!named(json!(to)), "{to}");
    }
}

/// An outer lockfile with such an entry says another thing of the folder.
#[test]
fn an_outer_entry_with_an_address_of_gits_takes_the_word_of_the_inner_one() {
    for (to, want) in [
        ("https://npm.example/zebra.tgz", true),
        ("git+https://git.example/zebra.git#0a1b2c", false),
    ] {
        let make = |w: &World, s: &Sample| {
            npms(w, s, "sub", &s.at(), json!({s.at(): entry(s, json!({}))}));
            let outer = entry(s, json!({"resolved": to}));
            track(
                w,
                LOCK,
                &lockfile(json!({format!("sub/{}", s.at()): outer})),
            );
        };
        assert_eq!(is_named(&make), (want, json!(1)), "{to}");
    }
}

/// Zebra where pnpm keeps it, in the store folder `step` below `folder`.
pub(super) fn kept(w: &World, s: &Sample, folder: &str, step: &str) {
    let at = format!("node_modules/.pnpm/{step}/node_modules/zebra");
    w.install(s.tool, &join(folder, &at), &s.good);
}

pub(super) fn pnpms(s: &Sample, hash: &str) -> String {
    pnpm_lock(&[(&s.good.package.to_string(), hash)])
}

/// Whether a lockfile names zebra, and how many paths a package with nothing at hand to compare with has.
fn is_named(make: &dyn Fn(&World, &Sample)) -> (bool, Value) {
    let world = World::new(&[&Npms]);
    let sample = sample(&world, &Npms);
    make(&world, &sample);
    let told = world.run(&[], true);
    let is_named = told.line["sets"].to_string().contains(";lock=");
    let is_locked = told.report["vouched"] == json!({"npm": {"locked": 1}});
    assert_eq!(is_named, is_locked, "{}", told.report);
    let intact = told.line["data"]["packages"]["npm"]["intact"].clone();
    (is_named, intact)
}

#[test]
fn pnpms_lockfile_vouches_only_when_it_governs_the_folder() {
    fn own(s: &Sample) -> String {
        pnpms(s, &s.hash)
    }
    fn other(s: &Sample) -> String {
        pnpms(s, &integrity(b"another"))
    }
    let step = "zebra@1.0.0";
    let with = |path: &'static str, text: fn(&Sample) -> String| {
        move |w: &World, s: &Sample| {
            kept(w, s, "sub", step);
            track(w, "sub/pnpm-lock.yaml", &own(s));
            track(w, path, &text(s));
        }
    };
    let branch = |w: &World, s: &Sample| {
        with("pnpm-lock.yaml", own)(w, s);
        track(w, "pnpm-lock.main.yaml", &own(s));
    };
    let empty = |_: &Sample| "lockfileVersion: '9.0'\n\npackages: {}\n".to_owned();
    let (at, near) = ("pnpm-lock.yaml", "sub/pnpm-lock.main.yaml");
    let cases: [Case; 10] = [
        ("the same above", true, &with(at, own)),
        ("no such package above", true, &with(at, empty)),
        ("another hash above", false, &with(at, other)),
        (
            "no hash above",
            false,
            &with(at, |s| {
                own(s).replace("integrity: ", "tarball: https://x/, integrity: ")
            }),
        ),
        ("a comment above", false, &with(at, |s| own(s) + "# x\n")),
        (
            "another version of the form above",
            false,
            &with(at, |_| "lockfileVersion: 5.4\n".to_owned()),
        ),
        ("one of a branch beside", false, &with(near, own)),
        ("one of a branch beside the same above", false, &branch),
        (
            "in other letters above",
            false,
            &with("PNPM-lock.yaml", own),
        ),
        ("one of npm's above", true, &with(LOCK, |_| "{".to_owned())),
    ];
    for (what, want, make) in cases {
        assert_eq!(is_named(make), (want, json!(1)), "{what}");
    }
}

/// Class: a package that pnpm's lockfile names where it is of another folder, or has the package without installing it.
#[test]
fn pnpms_lockfile_names_only_what_it_has_a_folder_and_a_snapshot_for() {
    let with = |folder: &'static str, from: &'static str, to: &'static str| {
        move |w: &World, s: &Sample| {
            // Or all of the folder is one member.
            track(w, &join(folder, "x"), "1");
            kept(w, s, folder, "zebra@1.0.0");
            let own = pnpms(s, &s.hash);
            assert!(own.contains(from), "{own}");
            track(w, "pnpm-lock.yaml", &own.replace(from, to));
        }
    };
    let own = "  .: {}\n";
    let snapshots = "snapshots:\n\n  zebra@1.0.0: {}\n";
    for (what, want, make) in [
        ("as pnpm writes it", true, with("", own, own)),
        (
            "in a folder that it does not have",
            false,
            with("sub", own, own),
        ),
        (
            "in one that it has",
            true,
            with("sub", own, "  .: {}\n\n  sub: {}\n"),
        ),
        (
            "in one below it",
            false,
            with("sub/in", own, "  .: {}\n\n  sub: {}\n"),
        ),
        (
            // As pnpm writes it for a workspace whose root has no manifest: the packages are beside the lockfile.
            "in its own, when it has another alone",
            true,
            with("", own, "  sub: {}\n"),
        ),
        (
            "in one that it does not have, when it has another alone",
            false,
            with("sub/in", own, "  sub: {}\n"),
        ),
        (
            "with no folder",
            false,
            with("", "importers:\n\n  .: {}\n\n", ""),
        ),
        ("with no snapshot", false, with("", snapshots, "")),
        (
            "with that of another",
            false,
            with("", snapshots, "snapshots:\n\n  zebra@2.0.0: {}\n"),
        ),
    ] {
        assert_eq!(is_named(&make), (want, json!(1)), "{what}");
    }
    // Version 6 has neither for a project with no workspaces.
    for (folder, want) in [("", true), ("sub", false)] {
        let make = |w: &World, s: &Sample| {
            // Or all of the folder is one member.
            track(w, &join(folder, "x"), "1");
            kept(w, s, folder, "zebra@1.0.0");
            let text = format!(
                "lockfileVersion: '6.0'\n\ndependencies:\n  zebra:\n    specifier: 1.0.0\n    version: 1.0.0\n\npackages:\n\n  /zebra@1.0.0:\n    resolution: {{integrity: {}}}\n    dev: false\n",
                s.hash
            );
            track(w, "pnpm-lock.yaml", &text);
        };
        assert_eq!(is_named(&make), (want, json!(1)), "6.0 in {folder:?}");
    }
}

/// A text that pnpm would write as one, the fields of another entry, and the same in what is no entry of either.
#[test]
fn what_is_no_entry_in_pnpms_lockfile_names_no_package() {
    let good = integrity(b"good");
    for (what, more) in [
        (
            "a field",
            "\n  quagga@1.0.0:\n    zebra@1.0.0:\n    resolution: {integrity: HASH}\n",
        ),
        (
            "a text",
            "\n  quagga@1.0.0:\n    deprecated: >\n      zebra@1.0.0:\n      resolution: {integrity: HASH}\n",
        ),
        (
            "twice",
            "\n  'zebra@1.0.0':\n    resolution: {integrity: HASH}\n",
        ),
        (
            "a text with quotes",
            "\n  quagga@1.0.0:\n    deprecated: \"\n  zebra@1.0.0:\n    resolution: {integrity: HASH}\n    x: \"\n",
        ),
    ] {
        let make = |w: &World, s: &Sample| {
            kept(w, s, "", "zebra@1.0.0");
            let more = format!("{}\nsnapshots:", more.replace("HASH", &s.hash));
            let text = pnpms(s, &good).replace("\nsnapshots:", &more);
            track(w, "pnpm-lock.yaml", &text);
        };
        let world = World::new(&[&Npms]);
        make(&world, &sample(&world, &Npms));
        let told = world.run(&[], true);
        let none = json!({"npm": {"none": 1}});
        assert_eq!(told.report["vouched"], none, "{what}: {}", told.report);
    }
}

#[test]
fn a_package_without_the_patch_that_pnpms_lockfile_asks_for_is_not_locked() {
    let patches = "patchedDependencies:\n  zebra@1.0.0:\n    hash: abc\n    path: x\n\npackages:";
    for (step, is_patched, want) in [
        ("zebra@1.0.0", false, (true, json!(1))),
        ("zebra@1.0.0_quagga@1.0.0", false, (true, json!(1))),
        // It is still told that the files are those of the archive.
        ("zebra@1.0.0", true, (false, json!(1))),
        // This folder is not the archive's.
        ("zebra@1.0.0_patch_hash=abc", true, (false, json!(0))),
        ("zebra@1.0.0_patch_hash=abc", false, (false, json!(0))),
    ] {
        let make = |w: &World, s: &Sample| {
            kept(w, s, "", step);
            let text = pnpms(s, &s.hash);
            let text = match is_patched {
                true => text.replace("packages:", patches),
                false => text,
            };
            track(w, "pnpm-lock.yaml", &text);
        };
        assert_eq!(is_named(&make), want, "{step}, {is_patched}");
    }
    // One of npm's does not name what is in pnpm's store.
    let make = |w: &World, s: &Sample| {
        kept(w, s, "", "zebra@1.0.0");
        let at = "node_modules/.pnpm/zebra@1.0.0/node_modules/zebra";
        track(w, LOCK, &lockfile(json!({at: entry(s, json!({}))})));
    };
    assert_eq!(is_named(&make), (false, json!(1)));
}

/// Class: a name told that was not before. npm's index says that this machine asked for the archive, and only of a package that was compared with it.
#[test]
fn a_package_is_asked_about_by_npms_index_only_when_it_was_compared() {
    let world = World::new(&[&Npms]);
    let sample = sample(&world, &Npms);
    sample.install(&world, "");
    track(&world, LOCK, &sample.own());
    track(&world, ".npmrc", "registry=https://npm.example/\n");
    let kind = || {
        let sets = world.run(&[], true).line["sets"].to_string();
        let kinds = ["ref:pkg:npm/zebra", "kind=claimed", "kind=unconfirmed"];
        let mut kinds = kinds.into_iter().filter(|kind| sets.contains(kind));
        (kinds.next(), kinds.next())
    };
    assert_eq!(kind(), (Some("ref:pkg:npm/zebra"), None));
    let place = Npms.place(&sample.good.package, &sample.bytes);
    let at = world.rig.at("npm").join(place);
    for bytes in [&b"cut"[..], &sample.bytes[..sample.bytes.len() - 9], b""] {
        std::fs::write(&at, bytes).unwrap();
        assert_eq!(kind(), (Some("kind=unconfirmed"), None));
    }
    std::fs::remove_file(&at).unwrap();
    assert_eq!(kind(), (Some("kind=unconfirmed"), None));
}

/// Class: a contradiction that the same answer has, not told. The project sends npm elsewhere, so only what npm's index has may be asked about; the lockfile has
/// two folders with one public address, and in one another archive.
#[test]
fn what_npm_signed_for_one_folder_is_held_against_the_other_with_its_address() {
    let inner = "node_modules/quagga/node_modules/zebra";
    let of = |to: Value, is_evil: bool, is_cached: bool| {
        let world = World::new(&[&Npms]);
        let s = sample(&world, &Npms);
        let evil = release(&Npms, s.good.package.clone(), "evil");
        let bytes = Npms.pack(&evil);
        let one = if is_evil { &evil } else { &s.good };
        // Quagga is the folder of a package, as the lockfile has it, and nothing more.
        let quagga = release(&Npms, named("quagga", "1.0.0"), "1");
        let quagga_bytes = Npms.pack(&quagga);
        world.publish(&Npms, &quagga.package, &quagga_bytes);
        world.install(&Npms, "node_modules/quagga", &quagga);
        s.install(&world, "");
        world.install(&Npms, inner, one);
        let hash = if is_evil {
            integrity(&bytes)
        } else {
            s.hash.clone()
        };
        if is_cached && is_evil {
            let at = world.rig.at("npm").join(Npms.place(&evil.package, &bytes));
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, &bytes).unwrap();
        }
        track(
            &world,
            LOCK,
            &lockfile(json!({
                s.at(): entry(&s, json!({})),
                "node_modules/quagga": {"version": "1.0.0", "resolved": url_of(&quagga.package), "integrity": integrity(&quagga_bytes)},
                inner: entry(&s, json!({"resolved": to, "integrity": hash})),
            })),
        );
        track(&world, ".npmrc", "registry=https://npm.example/\n");
        let id = world.start(&[], "");
        let offline = world.ask(&id, "", None, None);
        let online = world.ask_signer(&world.rig.at("npm"), &id, "", None);
        let sets = online.line["sets"].to_string();
        assert_eq!(
            sets.contains(";address=host"),
            to == json!(url_of(&s.good.package)) && is_evil,
            "{sets}"
        );
        [offline.report, online.report]
            .map(|report| (report["result"].clone(), report["vouched"]["npm"].clone()))
    };
    let public = json!(url_of(&named("zebra", "1.0.0")));
    let elsewhere = json!("https://npm.example/zebra.tgz");
    let verified = |vouched: Value| (json!("verified"), vouched);
    // The archive is at hand, by its hash alone.
    let [offline, online] = of(public.clone(), true, true);
    assert_eq!(offline, verified(json!({"locked": 3})));
    assert_eq!(
        online,
        (json!("differs"), json!({"signed": 2, "contradicted": 1}))
    );
    // It is not, so nothing vouches for it, and npm's word is against it all the same.
    let [offline, online] = of(public.clone(), true, false);
    assert_eq!(
        offline,
        (json!("unconfirmed"), json!({"locked": 2, "none": 1}))
    );
    assert_eq!(
        online,
        (json!("differs"), json!({"signed": 2, "contradicted": 1}))
    );
    // Of another address it is another package.
    let [_, online] = of(elsewhere.clone(), true, true);
    assert_eq!(online, verified(json!({"signed": 2, "locked": 1})));
    let [_, online] = of(elsewhere, true, false);
    assert_eq!(
        online,
        (json!("unconfirmed"), json!({"signed": 2, "none": 1}))
    );
    // The very archive that npm's index has may be asked about.
    let [_, online] = of(public, false, true);
    assert_eq!(online, verified(json!({"signed": 3})));
}
