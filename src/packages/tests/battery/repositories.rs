// SPDX-License-Identifier: Apache-2.0
//! The repositories in SwiftPM's cache as anybody can have written them, read by the real adapter: what a commit, a tag and the settings say to git is what
//! they say here, or they say nothing; and what is read costs little, whatever it is.

use std::os::unix::fs::symlink;
use std::time::Instant;

use super::super::commits::{BY, loose, object_at, said};
use super::super::swifts::{HOST, SWIFTS, place_of};
use super::readers::costs_little;
use super::*;
use crate::packages::swift::tests::config;
use crate::repo::{Repos, hex, id_of};
use crate::signed::Network;
use crate::stage::tree::Id;

const LOCK: &str = "Package.resolved";
const ONES: &str = "1111111111111111111111111111111111111111";
const EIGHT: [&str; 8] = ["za", "zb", "zc", "zd", "ze", "zf", "zg", "zh"];
const MANIFEST: &str = "Package.swift";

/// Clones with these names, each with a manifest alone, and for each a repository in the cache with SwiftPM's settings and nothing in it.
struct Cache(World);

impl Cache {
    fn new(names: &[&str]) -> Cache {
        let world = World::new(&[&Npms, &CARGOS, &SWIFTS]);
        for name in names {
            let at = place_of(name);
            let config = config(&format!("{HOST}{name}"));
            put(
                &world.rig,
                "swift",
                &format!("{at}/config"),
                config.as_bytes(),
            );
            std::fs::create_dir_all(world.rig.at("swift").join(at).join("objects")).unwrap();
            world.write(&clone(name, MANIFEST), &Body::File("m".into()));
        }
        Cache(world)
    }

    /// The folder of the repository of `name`.
    fn at(&self, name: &str) -> std::path::PathBuf {
        self.0.rig.at("swift").join(place_of(name))
    }

    fn object(&self, of: &str, kind: &str, content: &[u8]) -> Id {
        let (name, bytes) = loose(kind, content);
        let at = format!("{}/{}", place_of(of), object_at(&name));
        put(&self.0.rig, "swift", &at, &bytes);
        id_of(&name).unwrap()
    }

    /// An entry of a tree with the file `text`.
    fn file(&self, of: &str, name: &[u8], text: &str) -> Vec<u8> {
        entry("100644", name, &self.object(of, "blob", text.as_bytes()))
    }

    fn commit(&self, of: &str, tree: &[u8]) -> String {
        let tree = self.object(of, "tree", tree);
        let content = format!("tree {}\n{BY}", hex(&tree));
        hex(&self.object(of, "commit", content.as_bytes()))
    }

    /// Has the lockfile name these commits.
    fn lock(&self, all: &[(&str, &str)]) {
        let all: Vec<_> = { all.iter() }
            .map(|(name, commit)| (clone(name, ""), named(name, "1.0.0"), *commit))
            .collect();
        let all: Vec<_> = { all.iter() }
            .map(|(at, package, commit)| (&at[..], package, (*commit).to_owned()))
            .collect();
        self.0.lock(&SWIFTS, LOCK, &all);
    }

    /// Asks about a run whose host has the version's tag at `commit`.
    fn over(&self, commit: &str) -> Told {
        let text = said(&[("refs/tags/1.0.0", commit)]);
        let network = Network {
            ask: &|urls| { urls.iter().map(|_| Answer::Text(text.clone())) }.collect(),
            fetch: &|url| panic!("fetched {}", url.as_str()),
        };
        self.0.run_over(&[], Some(network))
    }
}

fn clone(name: &str, path: &str) -> String {
    let at = format!(".build/checkouts/{name}");
    match path {
        "" => at,
        path => format!("{at}/{path}"),
    }
}

fn entry(mode: &str, name: &[u8], id: &Id) -> Vec<u8> {
    [mode.as_bytes(), b" ", name, b"\0", id].concat()
}

fn has(told: &Told, what: &str, step: &str) {
    let want = json!({"swift": {step: 1}});
    assert_eq!(told.report["vouched"], want, "{what}: {}", told.report);
}

/// Class: a name in a commit that is no text, taken for the text that is shown in its place. No stage has such a name, so no folder is that commit's.
#[test]
fn a_commit_with_a_name_that_is_no_text_is_not_read() {
    let clean = Cache::new(&["zebra"]);
    let commit = clean.commit("zebra", &clean.file("zebra", MANIFEST.as_bytes(), "m"));
    clean.lock(&[("zebra", &commit)]);
    has(&clean.0.run(&[], true), "a plain one", "git-commit");
    for name in [&b"a\xff.swift"[..], b"\xed\xa0\x80", b"\xc3", b"\xc0\xaf"] {
        let shown = String::from_utf8_lossy(name);
        for mode in ["100644", "100755", "120000", "40000", "160000"] {
            for is_there in [true, false] {
                let what = format!("{shown:?} {mode} {is_there}");
                let cache = Cache::new(&["zebra"]);
                let own = cache.file("zebra", MANIFEST.as_bytes(), "m");
                let id = match mode {
                    "40000" => cache.object("zebra", "tree", &cache.file("zebra", b"x", "x")),
                    "160000" => [7; 20],
                    _ => cache.object("zebra", "blob", b"x"),
                };
                let commit = cache.commit("zebra", &[own, entry(mode, name, &id)].concat());
                let (path, body) = match mode {
                    "100755" => (shown.to_string(), Body::Exec("x".into())),
                    "120000" => (shown.to_string(), Body::Link("x".into())),
                    "100644" => (shown.to_string(), Body::File("x".into())),
                    _ => (format!("{shown}/x"), Body::File("x".into())),
                };
                if is_there {
                    cache.0.write(&clone("zebra", &path), &body);
                }
                cache.lock(&[("zebra", &commit)]);
                has(&cache.0.run(&[], true), &what, "none");
                let told = cache.over(&commit);
                has(&told, &what, "none");
                assert_eq!(told.report["result"], "unconfirmed", "{what}");
            }
        }
    }
}

/// Class: a contradiction that is known and is not told. A submodule says nothing of what is below its path; a file or a link at that path is no submodule.
#[test]
fn only_what_is_below_a_submodule_can_be_as_both_of_two_commits() {
    let all = [
        ("a file", "Sub", Body::File("x".into()), "contradicted"),
        ("a command", "Sub", Body::Exec("x".into()), "contradicted"),
        ("a link", "Sub", Body::Link("x".into()), "contradicted"),
        ("a file in it", "Sub/x", Body::File("x".into()), "none"),
        (
            "a file beside it",
            "Sub2/x",
            Body::File("x".into()),
            "contradicted",
        ),
    ];
    for (what, path, body, want) in all {
        let cache = Cache::new(&["zebra"]);
        let own = cache.file("zebra", MANIFEST.as_bytes(), "m");
        let (mode, name) = match (&body, path.split_once('/')) {
            (_, Some((folder, _))) => ("40000", folder),
            (Body::Exec(_), None) => ("100755", path),
            (Body::Link(_), None) => ("120000", path),
            (Body::File(_), None) => ("100644", path),
        };
        let id = match mode {
            "40000" => cache.object("zebra", "tree", &cache.file("zebra", b"x", "x")),
            _ => cache.object("zebra", "blob", b"x"),
        };
        let before = [own.clone(), entry(mode, name.as_bytes(), &id)].concat();
        let before = cache.commit("zebra", &before);
        let now = [own, entry("160000", b"Sub", &[7; 20])].concat();
        let now = cache.commit("zebra", &now);
        let tag = format!("{}/refs/tags/1.0.0", place_of("zebra"));
        put(
            &cache.0.rig,
            "swift",
            &tag,
            format!("{before}\n").as_bytes(),
        );
        cache.0.write(&clone("zebra", path), &body);
        cache.lock(&[("zebra", &before)]);
        has(&cache.over(&before), what, "published");
        has(&cache.over(&now), what, want);
    }
}

/// Class: a package told by its host's name through another reference than the tag that SwiftPM took. A tag is what is at its own name, and the first that is
/// there decides, also when it cannot be read.
#[test]
fn a_version_has_the_commit_of_its_first_tag_that_is_there_or_none() {
    enum At<'a> {
        Loose(&'a str, &'a [u8]),
        Packed(&'a [u8]),
        Folder(&'a str),
        Link(&'a str),
    }
    use At::{Folder, Link, Loose, Packed};
    let cache = Cache::new(&["zebra"]);
    let commit = cache.commit("zebra", &cache.file("zebra", MANIFEST.as_bytes(), "m"));
    let tag = format!("object {commit}\ntype commit\ntag 1.0.0\n");
    let annotated = hex(&cache.object("zebra", "tag", tag.as_bytes()));
    cache.lock(&[("zebra", &commit)]);
    let at = cache.at("zebra");
    let own = commit.as_bytes();
    let line = |id: &str, name: &[u8]| [id.as_bytes(), b" ", name, b"\n"].concat();
    let head = b"# pack-refs with: peeled fully-peeled sorted \n".to_vec();
    let good = [head, line(&commit, b"refs/tags/1.0.0")].concat();
    let long = [line(&commit, b"refs/tags/v1.0.0"), vec![b'x'; 5000]].concat();
    let one = "refs/tags/1.0.0";
    let v = "refs/tags/v1.0.0";
    for (what, all, want) in [
        ("none", vec![], false),
        ("its tag", vec![Loose(one, own)], true),
        (
            "an annotated one",
            vec![Loose(one, annotated.as_bytes())],
            true,
        ),
        ("a packed one", vec![Packed(&good)], true),
        ("the second", vec![Loose(v, own)], true),
        (
            "the second, and packed",
            vec![Packed(&line(&commit, v.as_bytes()))],
            true,
        ),
        (
            "an empty folder at the first",
            vec![Folder(one), Loose(v, own)],
            true,
        ),
        (
            "its own over a packed one",
            vec![Loose(one, own), Packed(&line(ONES, one.as_bytes()))],
            true,
        ),
        (
            "its own beside a file that is not read",
            vec![Loose(one, own), Packed(&long)],
            true,
        ),
        // Under another name.
        (
            "one in other letters",
            vec![Loose("refs/tags/V1.0.0", own)],
            false,
        ),
        (
            "a folder in other letters",
            vec![Loose("refs/Tags/1.0.0", own)],
            false,
        ),
        (
            "one in other letters, over a packed one",
            vec![Loose("refs/tags/V1.0.0", own), Packed(&good)],
            true,
        ),
        (
            "one in other letters, over a packed one that is not there, and the second",
            vec![
                Loose("refs/Tags/1.0.0", own),
                Packed(&[line(ONES, one.as_bytes()), line(&commit, v.as_bytes())].concat()),
            ],
            false,
        ),
        (
            "a branch",
            vec![Loose("refs/heads/refs/tags/1.0.0", own)],
            false,
        ),
        (
            "a tag of a tag",
            vec![Loose("refs/tags/refs/tags/1.0.0", own)],
            false,
        ),
        (
            "a remote's",
            vec![Loose("refs/remotes/refs/tags/1.0.0", own)],
            false,
        ),
        (
            "a branch, packed",
            vec![Packed(&line(&commit, b"refs/heads/refs/tags/1.0.0"))],
            false,
        ),
        (
            "one that ends in a space that is not git's",
            vec![Packed(&line(&commit, "refs/tags/1.0.0\u{a0}".as_bytes()))],
            false,
        ),
        // The first is there, and is no commit that can be read.
        (
            "not there",
            vec![Loose(one, ONES.as_bytes()), Loose(v, own)],
            false,
        ),
        (
            "not there, and packed",
            vec![Packed(
                &[line(ONES, one.as_bytes()), line(&commit, v.as_bytes())].concat(),
            )],
            false,
        ),
        (
            "no name, and packed",
            vec![Packed(
                &[line("x", one.as_bytes()), line(&commit, v.as_bytes())].concat(),
            )],
            false,
        ),
        ("empty", vec![Loose(one, b""), Loose(v, own)], false),
        (
            "another reference's name",
            vec![Loose(one, b"ref: refs/tags/v1.0.0"), Loose(v, own)],
            false,
        ),
        ("no text", vec![Loose(one, b"\xff"), Loose(v, own)], false),
        ("a link", vec![Link(one), Loose(v, own)], false),
        (
            "a link, and a packed one",
            vec![Link(one), Packed(&good)],
            false,
        ),
        (
            "a file of references that is not read",
            vec![Loose(v, own), Packed(&long)],
            false,
        ),
        (
            "a file of references that is a link",
            vec![Loose(v, own), Link("packed-refs")],
            false,
        ),
    ] {
        let _ = std::fs::remove_dir_all(at.join("refs"));
        let _ = std::fs::remove_file(at.join("packed-refs"));
        for one in all {
            let path = at.join(match one {
                Loose(name, _) | Folder(name) | Link(name) => name,
                Packed(_) => "packed-refs",
            });
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            match one {
                Loose(_, text) | Packed(text) => std::fs::write(path, text).unwrap(),
                Folder(_) => std::fs::create_dir(path).unwrap(),
                Link(_) => symlink("v1.0.0", path).unwrap(),
            }
        }
        let told = cache.0.run(&[], true);
        has(&told, what, "git-commit");
        let sets = told.line["sets"].to_string();
        let is = sets.contains("ref:pkg:swift/swift.example/zebra@1.0.0;");
        assert_eq!(is, want, "{what}: {sets}");
    }
}

/// What a file of references can be besides git's own: `long` with a line that no reference has, and `many` with lines that say nothing.
fn hostile_references(size: usize) -> [(&'static str, Vec<u8>); 5] {
    [
        ("one line", vec![b'x'; size]),
        ("line ends alone", vec![b'\n'; size]),
        ("short lines", b"a b\n".repeat(size / 4)),
        ("spaces", vec![b' '; size]),
        ("tags of others", {
            format!("{ONES} refs/tags/1.0.0-x\n")
                .repeat(size / 60)
                .into_bytes()
        }),
    ]
}

/// Class: gigabytes held of the references of the repositories in a cache, read for eight packages at once.
#[test]
fn the_references_of_many_repositories_cost_little_together() {
    let cache = Cache::new(&EIGHT);
    cache.lock(&EIGHT.map(|name| (name, ONES)));
    let mut all = hostile_references(16 << 20).to_vec();
    all.push(("nothing on the disk", Vec::new()));
    for (what, text) in all {
        for name in EIGHT {
            let file = std::fs::File::create(cache.at(name).join("packed-refs")).unwrap();
            match text.is_empty() {
                true => file.set_len(1 << 40).unwrap(),
                false => std::io::Write::write_all(&mut &file, &text).unwrap(),
            }
        }
        costs_little(what, &cache.0.rig.at(""));
    }
}

/// Class: a file read on once the time is out.
#[test]
fn the_references_are_read_no_longer_than_there_is_time() {
    let cache = Cache::new(&["zebra"]);
    let host = SWIFTS.adapter().host().unwrap();
    let at = cache.at("zebra").join("packed-refs");
    for (what, text) in hostile_references(32 << 20) {
        std::fs::write(&at, text).unwrap();
        for left in [0, 30] {
            let start = Instant::now();
            let end = start + Duration::from_millis(left);
            let repos = Repos::until(end);
            let files = cache.0.managers.get("swift").unwrap().files(&repos);
            let one = named("swift.example/zebra", "1.0.0");
            assert_eq!(host.cached_as(&files, &one), None, "{what}");
            let over = Instant::now().saturating_duration_since(end);
            assert!(over < Duration::from_millis(100), "{what}: {over:?}");
        }
    }
}

/// Class: a tree made a list before its bounds are looked at, or an object of any size held for each of eight packages at once.
#[test]
fn the_trees_of_many_commits_cost_little_together() {
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let many = |count: usize| -> Vec<u8> {
        let name = |n: usize| [46656, 1296, 36, 1].map(|by| digits[n / by % 36]);
        let each = (0..count).map(|n| entry("100644", &name(n), &[7; 20]));
        each.collect::<Vec<_>>().concat()
    };
    // Of any bytes, so that it takes as much room as it is kept.
    let long = |size: usize| {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u8
        };
        let any = (0..size).map(|_| match next() {
            0 | b'/' => 1,
            byte => byte,
        });
        entry("100644", &any.collect::<Vec<_>>(), &[7; 20])
    };
    for (what, tree) in [
        ("a million files", many(1_000_000)),
        ("a long name", long(30 << 20)),
        (
            "a long name to the bound of an object",
            long((2 << 20) - 2000),
        ),
    ] {
        let cache = Cache::new(&EIGHT);
        let all = EIGHT.map(|name| (name, cache.commit(name, &tree)));
        cache.lock(&all.each_ref().map(|(name, commit)| (*name, &commit[..])));
        costs_little(what, &cache.0.rig.at(""));
    }
}
