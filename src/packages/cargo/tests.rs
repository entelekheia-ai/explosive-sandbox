// SPDX-License-Identifier: Apache-2.0
//! Crates as cargo vendors them, from archives in a home as cargo keeps it, and what a project does to them.

use sha2::{Digest, Sha256};

use super::written::Locked;
use super::*;
use crate::compose::tests::Rig;
use crate::packages::archive;
use crate::packages::compare::{Compared, Installed, Published};
use crate::packages::npm::tests::archive as packed;
use crate::packages::{Found, Managers};
use crate::stage::Stage;

const INDEX_FOLDER: &str = "index.crates.io-1949cf8c6b5b557f";

fn package(name: &str, version: &str) -> Package {
    Package {
        name: name.to_owned(),
        version: version.to_owned(),
    }
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The archive of `files`, below the folder that cargo has there.
fn crate_of(files: &[(&str, &str)]) -> Vec<u8> {
    let named: Vec<_> = files
        .iter()
        .map(|(path, text)| (format!("a-1.0.0/{path}"), text.as_bytes()))
        .collect();
    let entries = named.iter();
    let entries: Vec<_> = entries
        .map(|(path, text)| (&path[..], tar::EntryType::Regular, 0o644, *text))
        .collect();
    packed(&entries)
}

fn manifest(name: &str, version: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\n")
}

/// The entry of a lockfile for a crate of crates.io.
fn entry(name: &str, version: &str, sum: &[u8; 32]) -> String {
    entry_from(name, version, CRATES_IO, sum)
}

fn entry_from(name: &str, version: &str, source: &str, sum: &[u8; 32]) -> String {
    let sum = hex_of(sum);
    format!(
        "[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"{source}\"\nchecksum = \"{sum}\"\n\n"
    )
}

/// The line of the index for one version.
fn line(name: &str, version: &str, sum: &[u8; 32], yanked: bool) -> String {
    let sum = hex_of(sum);
    format!(
        r#"{{"name":"{name}","vers":"{version}","deps":[],"cksum":"{sum}","features":{{}},"yanked":{yanked}}}"#
    )
}

/// A file of cargo's cached index with these versions.
fn indexed(all: &[(&str, String)]) -> Vec<u8> {
    let mut file = [FORM_NOW, b"etag: \"x\"\0"].concat();
    for (version, line) in all {
        file.extend([version.as_bytes(), b"\0", line.as_bytes(), b"\0"].concat());
    }
    file
}

const FORM_NOW: &[u8] = &[3, 2, 0, 0, 0];

/// A project with crates in `vendor`, and cargo's home beside it.
struct World {
    rig: Rig,
}

impl World {
    fn new() -> World {
        World { rig: Rig::bare() }
    }

    fn write(&self, path: &str, text: &str) {
        self.rig.write(&[(path, text)]);
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.rig.at("p").join(path)).unwrap();
    }

    /// Writes a file of cargo's home.
    fn keep(&self, path: &str, bytes: &[u8]) {
        let path = self.rig.at("home").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// Leaves the crate at `folder` as cargo does now, its archive in the registry `from`, and gives the hash of that.
    fn vendor(&self, folder: &str, from: &str, one: &Package, text: &str) -> [u8; 32] {
        let manifest = manifest(&one.name, &one.version);
        let files = [("Cargo.toml", &manifest[..]), ("src/lib.rs", text)];
        let bytes = crate_of(&files);
        let Package { name, version } = one;
        let path = format!("registry/cache/{from}/{name}-{version}.crate");
        self.keep(&path, &bytes);
        for (path, text) in files {
            self.write(&format!("{folder}/{path}"), text);
        }
        let each = files
            .map(|(path, text)| format!("\"{path}\":\"{}\"", hex_of(&sha256(text.as_bytes()))));
        let sum = sha256(&bytes);
        let list = format!(
            r#"{{"files":{{{}}},"package":"{}"}}"#,
            each.join(","),
            hex_of(&sum)
        );
        self.write(&format!("{folder}/{SUMS}"), &list);
        sum
    }

    /// The crate `a` 1.0.0 at `vendor/a`, with a lockfile that names it.
    fn good() -> (World, [u8; 32]) {
        let world = World::new();
        let sum = world.vendor("vendor/a", INDEX_FOLDER, &package("a", "1.0.0"), "1");
        world.write(LOCK, &entry("a", "1.0.0", &sum));
        (world, sum)
    }

    fn found(&self) -> Found {
        let managers = Managers::new([(
            &CARGO as &'static dyn Adapter,
            vec![Some(self.rig.at("home"))],
        )]);
        let none = BTreeMap::new();
        let project = self.rig.at("p");
        let stage = Stage::create(&self.rig.at("w"), "r", Some(&project), &none, None).unwrap();
        let contents = stage.hash(&managers, &|| false);
        assert_eq!(contents.gap, None);
        contents.packages[0].clone()
    }

    fn one(&self) -> Installed {
        let found = self.found();
        assert_eq!(found.packages.len(), 1, "{:?}", found.packages.keys());
        found.packages.into_values().next().unwrap()
    }
}

/// Whether it is as its archive, whether the lockfile names it, and whether it may be asked about.
fn says(one: &Installed) -> (Compared, bool, bool) {
    (one.standing.is(), one.lock.is_some(), one.may_be_asked)
}

const INTACT: (Compared, bool, bool) = (Compared::Intact, true, false);
const NOTHING: (Compared, bool, bool) = (Compared::Unconfirmed, false, false);

fn why(one: &Installed) -> &[PackageDoubt] {
    one.doubted.as_ref().map_or(&[], |doubted| &doubted.why)
}

/// Each version of the lockfile, as cargo writes it.
#[test]
fn a_lockfile_of_each_version_says_the_same() {
    let sum = sha256(b"a");
    let hash = hex_of(&sum);
    let head = "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\n# Ours.\n";
    let own = "[[package]]\nname = \"own\"\nversion = \"0.1.0\"\ndependencies = [\n \"a\",\n \"g 0.1.0 (git+https://x.example/g#1)\",\n]\n\n";
    let git = "[[package]]\nname = \"g\"\nversion = \"0.1.0\"\nsource = \"git+https://x.example/g#1\"\n\n";
    let unused = "[[patch.unused]]\nname = \"u\"\nversion = \"1.0.0\"\n\n";
    let bare = entry("a", "1.0.0", &sum).replace(&format!("checksum = \"{hash}\"\n"), "");
    let first = format!(
        "{head}{bare}{git}{own}{unused}[metadata]\n\"checksum a 1.0.0 ({CRATES_IO})\" = \"{hash}\"\n\"checksum g 0.1.0 (git+https://x.example/g#1)\" = \"<none>\"\n"
    );
    let with = format!(
        "{}{git}{own}{unused}[metadata]\nour-key = \"x\"\n",
        entry("a", "1.0.0", &sum)
    );
    let [third, fourth] = [3, 4].map(|n| format!("{head}version = {n}\n\n{with}"));
    for text in [first, format!("{head}{with}"), third, fourth] {
        let lock = Lock::read(&text).unwrap_or_else(|| panic!("{text}"));
        let of = |name, version| lock.get(&package(name, version)).cloned();
        let want = |source, sum| Some(Locked { source, sum });
        assert_eq!(
            of("a", "1.0.0"),
            want(Source::CratesIo, Some(sum)),
            "{text}"
        );
        assert_eq!(of("g", "0.1.0"), want(Source::Elsewhere, None));
        assert_eq!(of("own", "0.1.0"), want(Source::Local, None));
        assert!(lock.has_local("own") && !lock.has_local("a"));
        assert_eq!(of("u", "1.0.0"), None);
    }
}

/// Class: a text in `Cargo.lock` that looks like an entry, or an entry in another way than cargo writes it. Each time the entry would be right.
#[test]
fn what_is_no_entry_in_a_lockfile_names_no_crate() {
    let (world, sum) = World::good();
    assert_eq!(says(&world.one()), INTACT);
    let good = entry("a", "1.0.0", &sum);
    let hash = hex_of(&sum);
    let source = format!("source = \"{CRATES_IO}\"\n");
    let bare = good.replace(&format!("checksum = \"{hash}\"\n"), "");
    let sums = format!("[metadata]\n\"checksum a 1.0.0 ({CRATES_IO})\" = \"{hash}\"\n");
    for (what, text) in [
        (
            "in a long text",
            format!("[metadata]\nx = \"\"\"\n{good}\"\"\"\n"),
        ),
        (
            "in a long plain text",
            format!("[metadata]\nx = '''\n{good}'''\n"),
        ),
        (
            "in a long text of an entry",
            format!("[[package]]\nname = \"b\"\nversion = \"\"\"\n{good}\"\"\"\n"),
        ),
        (
            "in comments",
            good.replace("\n", "\n#").replacen("[[", "#[[", 1),
        ),
        (
            "a comment after a value",
            good.replace("\"1.0.0\"", "\"1.0.0\" # x"),
        ),
        ("a comment below an entry", format!("{good}# x\n")),
        ("an escape", good.replace("\"a\"", "\"\\u0061\"")),
        ("other quotes", good.replace("\"a\"", "'a'")),
        (
            "a map on one line",
            format!("package = [{{ name = \"a\", version = \"1.0.0\", checksum = \"{hash}\" }}]\n"),
        ),
        (
            "a key with a dot",
            good.replace("name = \"a\"", "name = \"a\"\nx.name = \"b\""),
        ),
        ("a key in quotes", good.replace("name =", "\"name\" =")),
        ("a key with no blank", good.replace("name = ", "name=")),
        (
            "a key twice",
            good.replace("name = \"a\"", "name = \"b\"\nname = \"a\""),
        ),
        (
            "a key that is not known",
            good.replace("name", "x = \"1\"\nname"),
        ),
        ("a CR", good.replace('\n', "\r\n")),
        ("a mark of byte order", format!("\u{feff}{good}")),
        ("a tab", good.replace("name = ", "name =\t")),
        (
            "a tab in a text",
            format!("[metadata]\nx = \"\t\"\n\n{good}"),
        ),
        (
            "a table of another kind",
            good.replace("[[package]]", "[package]"),
        ),
        (
            "a table with a blank",
            good.replace("[[package]]", "[[ package ]]"),
        ),
        (
            "one that is not used",
            good.replace("[[package]]", "[[patch.unused]]"),
        ),
        (
            "a list that does not end",
            good.replace("\n\n", "\ndependencies = [\n \"b\",\n"),
        ),
        (
            "a list with another in it",
            good.replace("\n\n", "\ndependencies = [\n [\"b\"],\n]\n"),
        ),
        (
            "a list on one line",
            good.replace("\n\n", "\ndependencies = [\"b\"]\n"),
        ),
        ("a later version", format!("version = 5\n\n{good}")),
        (
            "a version twice",
            format!("version = 4\nversion = 4\n\n{good}"),
        ),
        ("a version below", format!("{good}version = 4\n")),
        (
            "no version of the crate",
            format!("{good}[[package]]\nname = \"b\"\n"),
        ),
        ("twice", format!("{good}{good}")),
        (
            "from two places",
            format!(
                "{good}{}",
                good.replace(
                    "registry+https://github.com/",
                    "registry+https://x.example/"
                )
            ),
        ),
        (
            "from git",
            good.replace(CRATES_IO, "git+https://x.example/a#1"),
        ),
        ("from a path", good.replace(&source, "")),
        ("no hash", bare.clone()),
        (
            "a hash in capitals",
            good.replace(&hash, &hash.to_uppercase()),
        ),
        ("a short hash", good.replace(&hash, &hash[..40])),
        (
            "the hash of a later form in the table of the first",
            format!("version = 4\n\n{bare}{sums}"),
        ),
        ("hashes in both places", format!("{good}{sums}")),
        (
            "a hash twice",
            format!("{bare}{sums}{}", sums.replace("[metadata]\n", "")),
        ),
        ("two tables of hashes", format!("{bare}{sums}{sums}")),
        (
            "the hash of another place",
            format!("{bare}{}", sums.replace("github.com", "x.example")),
        ),
        ("a conflict of git's", format!("<<<<<<< HEAD\n{good}")),
        ("nothing", String::new()),
    ] {
        world.write(LOCK, &text);
        assert_eq!(says(&world.one()), NOTHING, "{what}");
    }
    // As the first versions had it.
    world.write(LOCK, &format!("{bare}{sums}"));
    assert_eq!(says(&world.one()), INTACT);
}

/// Class: a text in a manifest that looks like the name of the crate.
#[test]
fn what_is_no_name_in_a_manifest_is_none() {
    let good = "# Written by cargo.\n\n[package]\nedition = \"2021\"\nname = \"a\"\nversion = \"1.0.0\"\nauthors = [\n    \"X <x@y.example>\",\n    'y',\n]\nbuild = false\ndescription = \"\"\"\nLong,\nname = \"b\"\n[lib]\"\"\"\nreadme = \"README.md\"\nlicense-file = \"LICENSE\"\nresolver = \"2\"\n\n[package.metadata.docs.rs]\nname = \"c\"\n";
    let want = Manifest {
        name: Some("a"),
        version: Some("1.0.0"),
        readme: Some("README.md"),
        license_file: Some("LICENSE"),
    };
    assert_eq!(Manifest::read(good).as_ref(), Some(&want));
    assert_eq!(declared(good), Some(package("a", "1.0.0")));
    let name = "name = \"a\"";
    for (what, text) in [
        (
            "a key twice",
            good.replace(name, "name = \"b\"\nname = \"a\""),
        ),
        ("a table twice", format!("{good}[package]\nname = \"b\"\n")),
        ("a long text", good.replace(name, "name = \"\"\"a\"\"\"")),
        ("other quotes", good.replace(name, "name = 'a'")),
        ("an escape", good.replace(name, "name = \"\\u0061\"")),
        ("a key in quotes", good.replace(name, "\"name\" = \"a\"")),
        (
            "a key with a dot",
            good.replace(name, "name = \"a\"\nx.y = 1"),
        ),
        (
            "the workspace's",
            good.replace(name, "name.workspace = true"),
        ),
        (
            "another table first",
            format!("[lib]\nname = \"b\"\n{good}"),
        ),
        (
            "a key before the table",
            format!("package.name = \"b\"\n{good}"),
        ),
        (
            "a table with a blank",
            good.replace("[package]\n", "[ package ]\n"),
        ),
        ("a CR", good.replace('\n', "\r\n")),
        ("a mark of byte order", format!("\u{feff}{good}")),
        (
            "a long text that does not end",
            good.replace("[lib]\"\"\"", "[lib]\"\""),
        ),
        (
            "a long text with its end in an escape",
            format!(
                "{}long = \"\"\"\nx\\\"\"\"\n{name}\nx = \"\"\"\n# \"\"\"\n",
                manifest("", "1.0.0").replace("name = \"\"\n", "")
            ),
        ),
        (
            "a long text in a list",
            good.replace("'y',", "\"\"\"\n]\nname = \"c\"\n\"\"\","),
        ),
        (
            "a list that does not end",
            good.replace("    'y',\n]\n", ""),
        ),
        (
            "a comment after a value",
            good.replace(name, "name = \"a\" # b"),
        ),
        ("no version", good.replace("version = \"1.0.0\"\n", "")),
        (
            "a map",
            "package = { name = \"a\", version = \"1.0.0\" }\n".to_owned(),
        ),
        ("nothing", String::new()),
    ] {
        assert_eq!(declared(&text), None, "{what}");
    }
    let long = "a".repeat(MAX_CLAIM + 1);
    assert_eq!(declared(&manifest(&long, "1.0.0")), None);
}

/// Class: a crate that is taken for a folder like any other, or a folder that is taken for a crate.
#[test]
fn a_crate_is_a_folder_beside_one_with_cargos_list() {
    let (world, _) = World::good();
    // One with no list is a crate all the same.
    world.write("vendor/b/Cargo.toml", "x");
    world.write("vendor/c/x", "1");
    world.write("vendor/d", "1");
    // Not a folder of crates: what is in a crate, one with no list in it, and the project itself.
    world.write("vendor/a/deep/e/.cargo-checksum.json", "{}");
    world.write("other/f/Cargo.toml", "x");
    world.write(".cargo-checksum.json", "{}");
    world.write("g/.cargo-checksum.json", "{}");
    world.write("sub/crates/h/.cargo-checksum.json", "{}");
    let found = world.found();
    let names: Vec<_> = found.packages.keys().collect();
    assert_eq!(names, ["sub/crates/h", "vendor/a", "vendor/b"]);
    assert_eq!(found.loose, ["vendor/c", "vendor/d"]);
    let holds = HashSet::from(["sub/crates", "vendor"].map(str::to_owned));
    assert_eq!(found.holds, holds);
    assert!(found.placed.is_empty() && found.linked.is_empty());

    let world = World::new();
    world.write("vendor/a/Cargo.toml", &manifest("a", "1.0.0"));
    world.write("vendor/a/index.js", "1");
    let found = world.found();
    assert!(found.packages.is_empty() && found.loose.is_empty() && found.holds.is_empty());
}

/// Class: a crate that cargo would build and that is not the published one. Cargo goes by the list, which is the project's to write.
#[test]
fn a_crate_is_compared_with_its_archive_and_not_with_cargos_list() {
    type Spoil = fn(&World, &[u8; 32]);
    let cases: [(&str, Spoil); 6] = [
        (
            "another content, with its hash in the list",
            |world, sum| {
                let path = "vendor/a/.cargo-checksum.json";
                world.write("vendor/a/src/lib.rs", "2");
                let list = std::fs::read_to_string(world.rig.at("p").join(path)).unwrap();
                let [before, after] = [b"1", b"2"].map(|text| hex_of(&sha256(text)));
                assert!(list.contains(&before) && list.contains(&hex_of(sum)));
                world.write(path, &list.replace(&before, &after));
            },
        ),
        ("a list with no file", |world, sum| {
            let list = format!(r#"{{"files":{{}},"package":"{}"}}"#, hex_of(sum));
            world.write("vendor/a/.cargo-checksum.json", &list);
        }),
        ("no list, beside a crate with one", |world, _| {
            world.remove("vendor/a/.cargo-checksum.json");
            world.write("vendor/b/.cargo-checksum.json", "{}");
        }),
        ("a blank in the list", |world, _| {
            let path = "vendor/a/.cargo-checksum.json";
            let list = std::fs::read_to_string(world.rig.at("p").join(path)).unwrap();
            world.write(path, &format!("{list}\n"));
        }),
        ("a file more", |world, _| {
            world.write("vendor/a/build.rs", "1")
        }),
        ("a file less", |world, _| {
            world.remove("vendor/a/src/lib.rs")
        }),
    ];
    for (what, spoil) in cases {
        let (world, sum) = World::good();
        spoil(&world, &sum);
        let found = world.found();
        assert_eq!(
            says(&found.packages["vendor/a"]),
            (Compared::Altered, false, false),
            "{what}"
        );
    }
}

/// The paths of each layout.
fn layouts(files: &[(&str, &str)]) -> Vec<Vec<String>> {
    let archive = opened(files);
    let layouts = CARGO.layouts(&archive);
    layouts
        .map(|layout| layout.0.into_keys().collect())
        .collect()
}

fn opened(files: &[(&str, &str)]) -> Archive {
    let bytes = crate_of(files);
    let hash = Hash::Sha256(sha256(&bytes));
    archive::unpack(&bytes[..], &hash, &CARGO.wants(), &|| false).unwrap()
}

/// What each version of cargo leaves out of an archive.
#[test]
fn a_crate_is_as_a_version_of_cargo_leaves_it() {
    let manifest = "[package]\nname = \"a\"\nversion = \"1.0.0\"\nreadme = \"./README\"\nlicense-file = \"LEGAL\"\n";
    let all = [
        ("Cargo.toml", manifest),
        (".cargo-ok", "1"),
        (".cargo_vcs_info.json", "1"),
        (".git/x", "1"),
        (".gitattributes", "1"),
        (".gitignore", "1"),
        (".github/x", "1"),
        ("Cargo.lock", "1"),
        ("Cargo.toml.orig", "1"),
        ("LEGAL", "1"),
        ("README", "1"),
        ("in/.gitattributes", "1"),
        ("in/.gitignore", "1"),
        ("inner/Cargo.toml", "1"),
        ("inner/src/x", "1"),
        ("src/target/x", "1"),
        ("src/x.rej", "1"),
        ("target/x", "1"),
    ];
    let found = layouts(&all);
    let without = |out: &[&str]| {
        let kept = all.iter().map(|(path, _)| *path).chain([SUMS]);
        let kept = kept.filter(|path| *path != ".cargo-ok" && !out.contains(path));
        let kept: BTreeSet<String> = kept.map(str::to_owned).collect();
        kept.into_iter().collect::<Vec<_>>()
    };
    let deep = ["in/.gitattributes", "in/.gitignore"];
    let root = [".gitattributes", ".gitignore"];
    let latest = without(&[&root[..], &deep, &[".git/x"]].concat());
    assert_eq!(found[0], latest);
    assert_eq!(found[1], without(&root));
    let listed = [
        &root[..],
        &[
            "Cargo.toml.orig",
            "inner/Cargo.toml",
            "inner/src/x",
            "src/x.rej",
            "target/x",
        ],
    ]
    .concat();
    let with = |more: &[&str]| without(&[&listed[..], more].concat());
    let dots = [&deep[..], &[".cargo_vcs_info.json", ".git/x", ".github/x"]].concat();
    let vcs = ".cargo_vcs_info.json";
    for more in [
        &[][..],
        &["Cargo.lock"],
        &[vcs],
        &[vcs, "Cargo.lock"],
        &[vcs, "README"],
        &[vcs, "LEGAL", "Cargo.lock"],
        &[vcs, "README", "LEGAL"],
        &dots,
        &[&dots[..], &["Cargo.lock"]].concat(),
    ] {
        assert!(found.contains(&with(more)), "{more:?}");
    }
    // Nothing else is ever left out.
    let kept = ["Cargo.toml", "src/target/x", SUMS];
    for one in &found {
        assert!(kept.iter().all(|path| one.iter().any(|is| is == path)));
    }
    let distinct: HashSet<_> = found.iter().collect();
    assert_eq!(distinct.len(), found.len());
    // Where the versions do not differ there is one, and no more.
    assert_eq!(
        layouts(&[("Cargo.toml", "x"), ("src/lib.rs", "1")]).len(),
        1
    );
}

/// Class: a file taken out of a crate, changed or added, with the list made anew to match, so that cargo would build it. Of what can be taken out alone there
/// are the two files that an old cargo left out itself.
#[test]
fn with_a_list_to_match_only_what_an_old_cargo_left_out_can_be_missing() {
    let manifest = "[package]\nname = \"a\"\nversion = \"1.0.0\"\nreadme = \"README.md\"\nlicense-file = \"LEGAL\"\n";
    let both = [
        ("Cargo.toml", manifest),
        ("Cargo.lock", "l"),
        ("README.md", "r"),
        ("LEGAL", "l"),
        (".cargo_vcs_info.json", "{}"),
        ("src/lib.rs", "1"),
        ("build.rs", "b"),
        (".cargo/config.toml", "c"),
        ("in/x", "k"),
    ];
    let only_latest = [
        ("Cargo.toml.orig", "o"),
        ("a.rej", "j"),
        ("sub/Cargo.toml", "s"),
        ("sub/src/lib.rs", "s"),
        ("target/x", "t"),
    ];
    let only_old = [("in/.gitattributes", "g")];
    let bytes = crate_of(&[&both[..], &only_latest, &only_old, &[(".gitignore", "g")]].concat());
    let sum = sha256(&bytes);
    let judge = |files: &[(&str, &str)]| {
        let world = World::new();
        let path = format!("registry/cache/{INDEX_FOLDER}/a-1.0.0.crate");
        world.keep(&path, &bytes);
        world.write(LOCK, &entry("a", "1.0.0", &sum));
        let mut sums = BTreeMap::new();
        for (path, text) in files {
            world.write(&format!("vendor/a/{path}"), text);
            sums.insert(*path, hex_of(&sha256(text.as_bytes())));
        }
        let list = serde_json::json!({"files": sums, "package": hex_of(&sum)});
        world.write(&format!("vendor/a/{SUMS}"), &list.to_string());
        world.one().standing.is()
    };
    let old: &[&str] = &["Cargo.lock", ".cargo_vcs_info.json"];
    for (whole, can_miss) in [
        ([&both[..], &only_latest].concat(), &[][..]),
        ([&both[..], &only_old].concat(), old),
    ] {
        assert_eq!(judge(&whole), Compared::Intact);
        for n in 0..whole.len() {
            let path = whole[n].0;
            let mut less = whole.clone();
            less.remove(n);
            let want = match can_miss.contains(&path) {
                true => Compared::Intact,
                false => Compared::Altered,
            };
            assert_eq!(judge(&less), want, "without {path}");
            let mut other = whole.clone();
            other[n].1 = "evil";
            assert_eq!(judge(&other), Compared::Altered, "another {path}");
        }
        let more = [&whole[..], &[("more", "1")]].concat();
        assert_eq!(judge(&more), Compared::Altered, "one more");
    }
}

/// The list to the byte, as cargo 1.96.1 wrote it for these names.
#[test]
fn the_list_of_a_crate_is_as_cargo_writes_it() {
    let archive = opened(&[
        ("b/\u{e9}", "1"),
        ("b/z\"q", "1"),
        ("b/a\\c", "1"),
        ("b.x", "1"),
        ("Z", "1"),
        ("b/\u{1f}\t\u{7f}", "1"),
    ]);
    let whole = sha256(b"whole");
    let one = hex_of(&sha256(b"1"));
    let files: Kept = { archive.files().iter() }
        .map(|(p, f)| (&p[..], f))
        .collect();
    let layout = with_sums(&files, &whole).unwrap();
    let names = [
        "Z",
        "b.x",
        "b/\\u001f\\t\u{7f}",
        "b/a/c",
        "b/z\\\"q",
        "b/\u{e9}",
    ];
    let names = names.map(|name| format!("\"{name}\":\"{one}\""));
    let want = format!(
        r#"{{"files":{{{}}},"package":"{}"}}"#,
        names.join(","),
        hex_of(&whole)
    );
    let sums = layout.0[SUMS].sha256().unwrap();
    assert_eq!(*sums, sha256(want.as_bytes()), "{want}");
    // The file keeps the name that it has.
    assert!(layout.0.contains_key("b/a\\c"));

    // Two files of one name in the list: which one cargo has there is not known.
    let both = crate_of(&[("b/a\\c", "1"), ("b/a/c", "2")]);
    let hash = Hash::Sha256(sha256(&both));
    assert!(Published::read(&CARGO, &both[..], &hash, &|| false).is_none());
}

/// Class: a name told to a host that did not ask for it before. Only cargo's own index of crates.io, in the user's home, says that it did.
#[test]
fn only_what_cargo_asked_crates_io_for_may_be_asked_about() {
    let (world, sum) = World::good();
    let good = indexed(&[("1.0.0", line("a", "1.0.0", &sum, false))]);
    let index = |folder: &str| format!("registry/index/{folder}/.cache/1/a");
    let ask = |world: &World| {
        let one = world.one();
        assert_eq!(
            (one.standing.is(), one.lock.is_some()),
            (Compared::Intact, true)
        );
        (one.may_be_asked, one.from_host)
    };
    assert_eq!(ask(&world), (false, false));
    for folder in [
        "github.com-1ecc6299db9ec823",
        // As cargo 1.96.1 has it for `sparse+http://index.crates.io/`.
        "index.crates.io-deac96403afad92b",
        "index.crates.io-0000000000000000",
        "mirror.example-1949cf8c6b5b557f",
        "index.crates.io.mirror.example-1949cf8c6b5b557f",
        "x-index.crates.io-1949cf8c6b5b557f",
        "index.crates.io",
        "index.crates.io-",
        "index.crates.io-1949cf8c6b5b557",
        "index.crates.io-1949cf8c6b5b557ff",
        "index.crates.io-ABCDEF0123456789",
        "index.crates.io-1949cf8c6b5b557g",
        "index.crates.io-x-1949cf8c6b5b557f",
        "index.crates.io-1949cf8c6b5b557f-shallow",
    ] {
        world.keep(&index(folder), &good);
        assert_eq!(ask(&world), (false, false), "{folder}");
    }
    // What the project has is no evidence.
    let own = std::str::from_utf8(&good).unwrap();
    world.write(&index(INDEX_FOLDER), own);
    world.write(&format!(".cargo/{}", index(INDEX_FOLDER)), own);
    assert_eq!(ask(&world), (false, false));

    let own = |versions: &[(&str, String)]| world.keep(&index(INDEX_FOLDER), &indexed(versions));
    own(&[("1.0.1", line("a", "1.0.1", &sum, false))]);
    assert_eq!(ask(&world), (false, false), "another version");
    // That it is another archive is for crates.io to say.
    own(&[("1.0.0", line("a", "1.0.0", &[0; 32], false))]);
    assert_eq!(ask(&world), (true, false), "another hash");
    world.keep(&index(INDEX_FOLDER), &good);
    assert_eq!(ask(&world), (true, true));
    // An older cargo, which has a folder of its own.
    let older = "index.crates.io-6f17d22bba15001f";
    std::fs::remove_dir_all(world.rig.at("home/registry/index")).unwrap();
    world.keep(&index(older), &good);
    assert_eq!(ask(&world), (true, true));

    // Nor may one that the lockfile has from elsewhere.
    for source in [
        "registry+https://x.example/index",
        "sparse+https://index.crates.io/",
        "registry+https://github.com/rust-lang/crates.io-index/",
    ] {
        world.write(LOCK, &entry_from("a", "1.0.0", source, &sum));
        assert_eq!(ask(&world), (false, false), "{source}");
        assert_eq!(why(&world.one()), [PackageDoubt::OtherSource]);
    }
    // One with no archive here is still asked about by its name.
    world.write(LOCK, &entry("a", "1.0.0", &sum));
    let path = format!("home/registry/cache/{INDEX_FOLDER}/a-1.0.0.crate");
    std::fs::remove_file(world.rig.at(&path)).unwrap();
    assert_eq!(says(&world.one()), (Compared::Claimed, true, true));
}

/// Class: a file of the index that is read otherwise than cargo reads it.
#[test]
fn a_file_of_the_index_in_another_form_is_no_evidence() {
    let sum = sha256(b"a");
    let a = package("a", "1.0.0");
    let own = || ("1.0.0", line("a", "1.0.0", &sum, false));
    let other = || ("2.0.0", line("a", "2.0.0", &sum, false));
    let good = indexed(&[own(), other()]);
    assert_eq!(sum_in(&good, &a), Some(sum));
    let text = String::from_utf8(good.clone()).unwrap();
    let dated = text.replace("etag: \"x\"", "last-modified: x");
    assert_eq!(sum_in(dated.as_bytes(), &a), Some(sum));
    let start = |bytes: &[u8]| [bytes, &good[5..]].concat();
    for (what, file) in [
        ("an older form", start(&[2, 2, 0, 0, 0])),
        ("a later form", start(&[4, 2, 0, 0, 0])),
        ("lines of an older form", start(&[3, 1, 0, 0, 0])),
        ("lines of a later form", start(&[3, 3, 0, 0, 0])),
        ("no number of the lines", start(&[3])),
        ("no mark", [FORM_NOW, &good[14..]].concat()),
        (
            "a mark of git's",
            text.replace("etag: \"x\"", &"a".repeat(40)).into_bytes(),
        ),
        ("cut", good[..good.len() - 1].to_vec()),
        ("cut after a version", [&good[..], b"3.0.0\0"].concat()),
        ("twice", indexed(&[own(), other(), own()])),
        (
            "another name",
            indexed(&[("1.0.0", line("A", "1.0.0", &sum, false))]),
        ),
        (
            "another version in the line",
            indexed(&[("1.0.0", line("a", "2.0.0", &sum, false))]),
        ),
        (
            "another version beside the line",
            indexed(&[("2.0.0", line("a", "1.0.0", &sum, false))]),
        ),
        ("no line", indexed(&[("1.0.0", "x".to_owned())])),
        (
            "the answer of the host",
            line("a", "1.0.0", &sum, false).into_bytes(),
        ),
        ("nothing", Vec::new()),
    ] {
        assert_eq!(sum_in(&file, &a), None, "{what}");
    }
}

/// Where crates.io has a crate, and cargo its file of the index.
#[test]
fn the_addresses_of_crates_io() {
    let at = |name: &str, version: &str| {
        let one = package(name, version);
        let url = |at: crate::packages::address::Address| at.url().unwrap().as_str().to_owned();
        (
            url(CratesIo.word_at(&crate::packages::tests::files(&[]), &one)),
            url(CratesIo.archive_at(&one)),
        )
    };
    for (name, path) in [
        ("a", "1/a"),
        ("Ab", "2/ab"),
        ("abc", "3/a/abc"),
        ("Inflector", "in/fl/inflector"),
        ("a-_9", "a-/_9/a-_9"),
    ] {
        let (word, archive) = at(name, "1.0.0");
        assert_eq!(word, format!("https://index.crates.io/{path}"));
        assert_eq!(
            archive,
            format!("https://static.crates.io/crates/{name}/{name}-1.0.0.crate")
        );
    }
    let (_, archive) = at("a", "1.0.0-b.1+c");
    assert_eq!(
        archive,
        "https://static.crates.io/crates/a/a-1.0.0-b.1%2Bc.crate"
    );
    for name in ["", "\u{e9}", "\u{212a}elvin"] {
        assert_eq!(path_of(name), None);
        assert_eq!(
            CratesIo
                .word_at(&crate::packages::tests::files(&[]), &package(name, "1.0.0"))
                .url(),
            None
        );
    }
}

/// Class: a word about another version, or more than one about this.
#[test]
fn the_word_of_crates_io_is_the_one_line_of_this_name_and_version() {
    let (sum, other) = (sha256(b"a"), sha256(b"b"));
    let a = package("a", "1.0.0");
    let of = |lines: &[String]| {
        // Whether it was withdrawn is told by all that it says.
        let word = CratesIo.word(&a, &lines.join("\n"))?;
        assert!(word.signed.is_none());
        let is_withdrawn = format!("{word:?}").contains("withdrawn: true");
        Some((word.reference.clone().unwrap(), is_withdrawn))
    };
    let later = line("a", "1.0.1", &other, true);
    for yanked in [false, true] {
        let own = line("a", "1.0.0", &sum, yanked);
        assert_eq!(of(&[later.clone(), own]), Some((Hash::Sha256(sum), yanked)));
    }
    let own = line("a", "1.0.0", &sum, false);
    let unsaid = own.replace(",\"yanked\":false", "");
    assert_eq!(of(&[unsaid]), Some((Hash::Sha256(sum), false)));
    let bad = |from: &str, to: &str| vec![own.replace(from, to)];
    for (what, lines) in [
        ("none", vec![later.clone()]),
        ("two", vec![own.clone(), own.clone()]),
        ("another name", bad("\"a\"", "\"A\"")),
        ("a version that starts so", bad("1.0.0", "1.0.0-b")),
        ("a hash that is none", bad(&hex_of(&sum), "x")),
        ("a key twice", bad("\"deps\"", "\"name\":\"a\",\"deps\"")),
        ("a page", vec!["<html>".to_owned()]),
        ("nothing", Vec::new()),
    ] {
        assert_eq!(of(&lines), None, "{what}");
    }
    assert!(CratesIo.keys().is_empty());
}

/// Class: a crate compared with an archive of another registry, or with none where there is one.
#[test]
fn the_archive_is_the_one_with_the_hash_of_the_lockfile() {
    let a = package("a", "1.0.0");
    let path = |folder: &str| format!("registry/cache/{folder}/a-1.0.0.crate");
    let from = "k.example-0123456789abcdef";
    let world = World::new();
    let sum = world.vendor("vendor/a", from, &a, "1");
    world.write(LOCK, &entry("a", "1.0.0", &sum));
    assert_eq!(says(&world.one()), INTACT, "of any registry");
    world.keep(&path("no-registry"), b"x");
    assert_eq!(says(&world.one()), INTACT, "beside a folder that is none");
    // Before it in the order, and behind it.
    for other in [
        "b.example-0123456789abcdef",
        "z.example-0123456789abcdef",
        INDEX_FOLDER,
    ] {
        world.keep(&path(other), b"x");
        assert_eq!(says(&world.one()), INTACT, "beside that of {other}");
    }
    world.write("vendor/a/src/lib.rs", "2");
    assert_eq!(says(&world.one()).0, Compared::Altered);
    world.write("vendor/a/src/lib.rs", "1");
    // None has the hash.
    world.keep(&path(from), b"x");
    assert_eq!(says(&world.one()).0, Compared::Unconfirmed);

    // One of a private registry, that crates.io has the name and the version of.
    let (world, sum) = World::good();
    let bytes = std::fs::read(world.rig.at("home").join(path(INDEX_FOLDER))).unwrap();
    world.keep(&path(from), &bytes);
    world.keep(&path(INDEX_FOLDER), b"x");
    let source = "registry+https://k.example/index";
    world.write(LOCK, &entry_from("a", "1.0.0", source, &sum));
    assert_eq!(says(&world.one()), INTACT);
}

/// Class: an archive hashed again for every folder that has its crate, and each time a candidate is looked at.
#[test]
fn a_candidate_is_hashed_once_for_a_project() {
    let world = World::new();
    let a = package("a", "1.0.0");
    let sum = world.vendor("vendor/a", INDEX_FOLDER, &a, "1");
    world.write(LOCK, &entry("a", "1.0.0", &sum));
    let caches = [Some(world.rig.at("home"))];
    let files = crate::packages::tests::files(&caches);
    let other = "registry/cache/b.example-0123456789abcdef/a-1.0.0.crate";
    world.keep(other, b"x");
    let hashed = std::cell::RefCell::new(Vec::new());
    let hash = |path: &str| {
        hashed.borrow_mut().push(path.to_owned());
        hash_of(&files, path, &|| false)
    };
    let own = format!("registry/cache/{INDEX_FOLDER}/a-1.0.0.crate");
    let place = |path: &str| Some(Place::Cache(HOME, path.to_owned()));
    assert_eq!(archive_of(&files, &a, sum, &hash), place(&own));
    assert_eq!(*hashed.borrow(), [&own[..]], "none behind the right one");
    assert_eq!(archive_of(&files, &a, sha256(b"x"), &hash), place(other));
    assert_eq!(archive_of(&files, &a, [0; 32], &hash), None);
    // Of one alone nothing is hashed here: who opens it does.
    std::fs::remove_file(world.rig.at("home").join(other)).unwrap();
    hashed.borrow_mut().clear();
    assert_eq!(archive_of(&files, &a, [0; 32], &hash), place(&own));
    assert!(hashed.borrow().is_empty());
    assert_eq!(hash_of(&files, &own, &|| true), None, "no time");

    // What was found out once stays, though the file is another since.
    let known = Hashes::default();
    let of = || known.of(&files, &own, &|| false);
    assert_eq!(of(), Some(sum));
    world.keep(&own, b"other");
    assert_eq!(of(), Some(sum));
}

/// Class: a lockfile that cargo does not go by. The one of an outer workspace governs the folders of its members.
#[test]
fn a_lockfile_counts_only_when_no_outer_one_says_another_thing() {
    let make = || {
        let world = World::new();
        let sum = world.vendor("sub/vendor/a", INDEX_FOLDER, &package("a", "1.0.0"), "1");
        world.write("sub/Cargo.lock", &entry("a", "1.0.0", &sum));
        world.write("sub/Cargo.toml", &manifest("own", "0.1.0"));
        (world, sum)
    };
    let (world, sum) = make();
    assert_eq!(world.one().lock.as_deref(), Some("sub/Cargo.lock"));
    let local = "[[package]]\nname = \"own\"\nversion = \"0.1.0\"\n";
    for (what, outer, is) in [
        ("the same", entry("a", "1.0.0", &sum), true),
        ("of another project", entry("b", "1.0.0", &sum), true),
        ("another archive", entry("a", "1.0.0", &[0; 32]), false),
        (
            "from two places",
            entry("a", "1.0.0", &sum).repeat(2),
            false,
        ),
        ("a workspace of this one", local.to_owned(), false),
        ("one that is not read", "x".to_owned(), false),
    ] {
        world.write(LOCK, &outer);
        let one = world.one();
        assert_eq!(one.lock.is_some(), is, "{what}");
        assert_eq!(one.standing.is(), Compared::Intact, "{what}");
    }
    // Whose folder it is cannot be told.
    world.write(LOCK, &entry("b", "1.0.0", &sum));
    world.remove("sub/Cargo.toml");
    assert_eq!(world.one().lock, None);

    // The nearest one, by the name it has.
    for near in ["sub/cargo.lock", "sub/CARGO.Lock"] {
        let (world, sum) = make();
        world.write(
            LOCK,
            &entry("a", "1.0.0", &[0; 32]).replace("\"a\"", "\"b\""),
        );
        world.remove("sub/Cargo.lock");
        world.write(near, &entry("a", "1.0.0", &sum));
        let one = world.one();
        assert_eq!(one.lock.as_deref(), Some(near));
        assert_eq!(one.standing.is(), Compared::Intact, "{near}");
        // In the place of the outer one, whatever is in it.
        world.write(near, "x");
        world.write(LOCK, &entry("a", "1.0.0", &sum));
        assert_eq!(says(&world.one()), NOTHING, "{near}");
    }
}

/// Class: a crate that is compared with nothing, since the lockfile has its name and version twice. Cargo itself writes one so, for a crate of the project
/// beside one of a registry. Which of the two the folder is, the lockfile does not say.
#[test]
fn of_two_entries_for_a_crate_the_one_with_a_hash_is_what_it_is_compared_with() {
    use PackageDoubt::*;
    let (world, sum) = World::good();
    let own = entry("a", "1.0.0", &sum);
    let local = "[[package]]\nname = \"a\"\nversion = \"1.0.0\"\n\n".to_owned();
    let git = local.replace("\n\n", "\nsource = \"git+https://x.example/a#1\"\n\n");
    let other = entry_from("a", "1.0.0", "registry+https://x.example/index", &sum);
    for (what, text, is_compared) in [
        ("the project's before it", format!("{local}{own}"), true),
        ("the project's behind it", format!("{own}{local}"), true),
        ("two more", format!("{git}{own}{local}"), true),
        ("of another registry", format!("{local}{other}"), true),
        ("two with a hash", format!("{own}{other}"), false),
        ("two with none", format!("{git}{local}"), false),
        (
            "two with one and one with none",
            format!("{own}{local}{other}"),
            false,
        ),
    ] {
        world.write(LOCK, &text);
        world.write("vendor/a/src/lib.rs", "1");
        let one = world.one();
        let want = match is_compared {
            true => (Compared::Intact, false, false),
            false => NOTHING,
        };
        assert_eq!(says(&one), want, "{what}");
        // It is in the lockfile, and from another place too.
        assert_eq!(why(&one), [OtherSource], "{what}");
        world.write("vendor/a/src/lib.rs", "2");
        let is_altered = world.one().standing.is() == Compared::Altered;
        assert_eq!(is_altered, is_compared, "{what}");
    }
    // An outer lockfile that has it so does not say the same of it.
    let world = World::new();
    let sum = world.vendor("sub/vendor/a", INDEX_FOLDER, &package("a", "1.0.0"), "1");
    let own = entry("a", "1.0.0", &sum);
    world.write("sub/Cargo.lock", &own);
    world.write("sub/Cargo.toml", &manifest("own", "0.1.0"));
    world.write(LOCK, &own);
    assert_eq!(says(&world.one()), INTACT);
    world.write(LOCK, &format!("{own}{local}"));
    assert_eq!(says(&world.one()), (Compared::Intact, false, false));
}

/// Which crate a folder is taken for, and what does not agree about it.
#[test]
fn a_crate_is_the_one_it_declares_or_the_one_its_folder_is_named_for() {
    use PackageDoubt::*;
    let sum = [0; 32];
    let all = ["1.2.0", "1.10.0", "2.0.0-rc.1"].map(|version| entry("a-b", version, &sum));
    let lock = [
        all.concat(),
        entry("c", "1.0.0-x", &sum),
        entry("c", "1.0.0-y", &sum),
    ]
    .concat();
    let read = Lock::read(&lock).unwrap();
    let named = |folder: &str| read.named(folder).map(|one| one.to_string());
    assert_eq!(named("a-b").as_deref(), Some("a-b@1.10.0"));
    assert_eq!(named("a-b-1.2.0").as_deref(), Some("a-b@1.2.0"));
    assert_eq!(named("a-b-2.0.0-rc.1").as_deref(), Some("a-b@2.0.0-rc.1"));
    for folder in ["a", "c", "a-b-1.3.0", "b", "", "-", "\u{e9}-1.0.0"] {
        assert_eq!(named(folder), None, "{folder}");
    }

    let world = World::new();
    world.write(LOCK, &lock);
    world.write("vendor/x/.cargo-checksum.json", "{}");
    for (folder, name, version, want) in [
        ("a-b", "a-b", "1.10.0", &[][..]),
        ("a-b-1.2.0", "a-b", "1.2.0", &[]),
        ("a-b-1.2.0", "a-b", "1.10.0", &[OtherName]),
        ("x", "a-b", "1.10.0", &[OtherName]),
        ("a-b", "a-b", "9.0.0", &[OtherVersion]),
        ("a-b", "d", "1.0.0", &[OtherName]),
        ("d", "d", "1.0.0", &[NotInLockfile]),
        ("a-b", "", "", &[NoName]),
    ] {
        let path = format!("vendor/{folder}/Cargo.toml");
        let text = match name {
            "" => "x".to_owned(),
            _ => manifest(name, version),
        };
        world.write(&path, &text);
        let found = world.found();
        let one = &found.packages[&format!("vendor/{folder}")];
        assert_eq!(why(one), want, "{folder} {name} {version}");
        world.remove(&path);
        if folder != "x" {
            std::fs::remove_dir(world.rig.at("p/vendor").join(folder)).unwrap();
        }
    }
}

/// A crate that neither its manifest nor its folder names is the entry with the hash that its own list has, of which cargo says the same. It is only what it
/// is compared with.
#[test]
fn a_crate_that_nothing_else_names_is_the_one_whose_hash_its_list_has() {
    let make = |folder: &str, list: &dyn Fn(&str) -> String, more: &str| {
        let world = World::new();
        let at = format!("vendor/{folder}");
        let sum = world.vendor(&at, INDEX_FOLDER, &package("a", "1.0.0"), "1");
        world.write(LOCK, &format!("{more}{}", entry("a", "1.0.0", &sum)));
        world.write(&format!("{at}/Cargo.toml"), "name = 'a'");
        let list = list(&hex_of(&sum));
        world.write(&format!("{at}/{SUMS}"), &list);
        let one = world.one();
        (
            one.standing.is(),
            one.altered.map(|altered| altered.published),
        )
    };
    let good = |sum: &str| format!(r#"{{"files":{{}},"package":"{sum}"}}"#);
    let told = (Compared::Altered, Some("a@1.0.0".to_owned()));
    let untold = (Compared::Unconfirmed, None);
    assert_eq!(make("x", &good, ""), told);
    // The folder names one that there is no archive of, or that has none.
    let b = |rest: &str| format!("[[package]]\nname = \"b\"\nversion = \"1.0.0\"\n{rest}\n");
    assert_eq!(make("b", &good, &b("")), told);
    assert_eq!(make("b", &good, &entry("b", "1.0.0", &[0; 32])), told);
    // Cargo takes none of these for the hash of the lockfile.
    type List = fn(&str) -> String;
    let bad: [(&str, List); 6] = [
        ("another hash", |_| {
            format!(r#"{{"files":{{}},"package":"{}"}}"#, "0".repeat(64))
        }),
        ("in capitals", |sum| {
            format!(r#"{{"files":{{}},"package":"{}"}}"#, sum.to_uppercase())
        }),
        ("twice", |sum| {
            format!(r#"{{"package":"{sum}","files":{{}},"package":"{sum}"}}"#)
        }),
        ("null", |_| r#"{"files":{},"package":null}"#.to_owned()),
        ("none", |_| r#"{"files":{}}"#.to_owned()),
        ("no list", |sum| sum.to_owned()),
    ];
    for (what, list) in bad {
        assert_eq!(make("x", &list, ""), untold, "{what}");
    }
}

/// Class: a crate that is none, since its two files have names in another case. Cargo opens them where the disk ignores it.
#[test]
fn cargos_files_are_found_in_any_case_and_are_a_difference_in_another() {
    for (list, manifest) in [
        (".Cargo-Checksum.json", MANIFEST),
        (".CARGO-CHECKSUM.JSON", "cargo.toml"),
        (SUMS, "CARGO.TOML"),
        // Two letters that a disk takes for a `k` and an `s`.
        (".cargo-chec\u{212a}\u{17f}um.json", MANIFEST),
    ] {
        let (world, _) = World::good();
        for (from, to) in [(SUMS, list), (MANIFEST, manifest)] {
            let at = |name: &str| world.rig.at("p/vendor/a").join(name);
            std::fs::rename(at(from), at("renamed")).unwrap();
            std::fs::rename(at("renamed"), at(to)).unwrap();
        }
        let one = world.one();
        assert_eq!(one.standing.is(), Compared::Altered, "{list}, {manifest}");
        // What it declares is read all the same.
        let altered = one.altered.unwrap();
        assert_eq!(altered.claims.as_deref(), Some("a@1.0.0"), "{manifest}");
        let renamed = [(SUMS, list), (MANIFEST, manifest)];
        let renamed = renamed.iter().filter(|(own, is)| own != is).count();
        assert_eq!(altered.count, 2 * renamed as u64, "{list}, {manifest}");
    }
}

/// Class: a name that is another path, or another address, to who reads it.
#[test]
fn a_name_and_a_version_are_those_crates_io_takes() {
    let is = |name: &str, version: &str| CARGO.is_package(&package(name, version));
    for version in [
        "1.0.0",
        "0.10.0-rc.1",
        "1.0.0+a-b.01",
        "1.0.0-x+y",
        "300.3.1+3.3.1",
    ] {
        assert!(is("a-_B9", version), "{version}");
    }
    let long = "a".repeat(MAX_NAME + 1);
    for name in [
        "", "-a", "_a", "9a", "a.b", "a/b", "..", "a b", "a%2f", "\u{e9}", "a\n", &long,
    ] {
        assert!(!is(name, "1.0.0"), "{name}");
    }
    for version in [
        "",
        "1",
        "1.0",
        "1.0.0.0",
        "01.0.0",
        "1.0.x",
        "v1.0.0",
        "1.0.0-",
        "1.0.0+",
        "1.0.0-a..b",
        "1.0.0/..",
        "1.0.0+a+b",
        "1.0.0 ",
        "*",
        "..",
    ] {
        assert!(!is("a", version), "{version}");
    }
}

#[test]
fn a_folder_of_cargos_home_is_a_registrys_by_its_name() {
    assert!(is_registry(INDEX_FOLDER));
    for none in [
        "",
        "-0123456789abcdef",
        "x-0123456789abcde",
        "x-0123456789ABCDEF",
    ] {
        assert!(!is_registry(none), "{none}");
    }
    let rig = Rig::bare();
    let caches = [Some(rig.at("home"))];
    assert!(
        registries(&crate::packages::tests::files(&caches)).is_empty(),
        "no home"
    );
    for n in 0..MAX_REGISTRIES + 4 {
        let folder = format!("home/registry/cache/x{n:02}.example-0123456789abcdef");
        std::fs::create_dir_all(rig.at(&folder)).unwrap();
    }
    std::fs::create_dir_all(rig.at("home/registry/cache").join(INDEX_FOLDER)).unwrap();
    let all = registries(&crate::packages::tests::files(&caches));
    assert_eq!(all.len(), MAX_REGISTRIES);
    assert_eq!(all[..2], [INDEX_FOLDER, "x00.example-0123456789abcdef"]);
}

/// Class: a crate that is passed over for a list that somebody wrote beside the folder that holds it, or in it. Each is altered, so to be passed over
/// would be to be taken for a file of the project.
#[test]
fn no_list_beside_or_in_a_crate_hides_it() {
    for (what, planted, text) in [
        (
            "beside the folder of crates",
            "sub/x/.cargo-checksum.json",
            "{}",
        ),
        ("further up", "x/.cargo-checksum.json", "{}"),
        ("on the folder above", "sub/.cargo-checksum.json", "{}"),
        (
            "on the folder of crates",
            "sub/vendor/.cargo-checksum.json",
            "{}",
        ),
        (
            "in the crate",
            "sub/vendor/a/in/x/.cargo-checksum.json",
            "{}",
        ),
        (
            "in a folder of the crate",
            "sub/vendor/a/x/.cargo-checksum.json",
            "{}",
        ),
    ] {
        let world = World::new();
        let sum = world.vendor("sub/vendor/a", INDEX_FOLDER, &package("a", "1.0.0"), "1");
        world.write(LOCK, &entry("a", "1.0.0", &sum));
        assert_eq!(says(&world.one()), INTACT);
        world.write(planted, text);
        let is_in = planted.starts_with("sub/vendor/a/");
        let found = world.found();
        let want = if is_in {
            Compared::Altered
        } else {
            Compared::Intact
        };
        assert_eq!(found.packages["sub/vendor/a"].standing.is(), want, "{what}");
        world.write("sub/vendor/a/src/lib.rs", "2");
        let found = world.found();
        assert_eq!(
            found.packages["sub/vendor/a"].standing.is(),
            Compared::Altered,
            "{what}"
        );
        let is_loose = |path: &String| path.starts_with("sub/vendor") && path != planted;
        assert!(!found.loose.iter().any(is_loose), "{what}");
    }
}

/// Class: a place in the cache that is not the archive's, or outside it.
#[test]
fn the_archive_of_a_package_is_found_by_its_name_and_version() {
    let world = World::new();
    let caches = [Some(world.rig.at("home"))];
    let of = |name: &str, version: &str| {
        let one = package(name, version);
        let hash = |path: &str| hash_of(&crate::packages::tests::files(&caches), path, &|| false);
        archive_of(
            &crate::packages::tests::files(&caches),
            &one,
            sha256(b"y"),
            &hash,
        )
    };
    let at = |folder: &str, file: &str| format!("registry/cache/{folder}/{file}.crate");
    assert_eq!(of("a", "1.0.0"), None, "no home");
    let mirror = "b.example-0123456789abcdef";
    world.keep(&at(mirror, "a-1.0.0"), b"x");
    world.keep(&at("no-registry", "a-2.0.0"), b"x");
    world.keep("registry/cache/a-3.0.0.crate", b"x");
    let place = |folder: &str| Some(Place::Cache(HOME, at(folder, "a-1.0.0")));
    assert_eq!(of("a", "1.0.0"), place(mirror));
    world.keep(&at(INDEX_FOLDER, "a-1.0.0"), b"y");
    assert_eq!(of("a", "1.0.0"), place(INDEX_FOLDER));
    for (name, version) in [
        ("a", "1.0.1"),
        ("a", "2.0.0"),
        ("a", "3.0.0"),
        ("../a", "3.0.0"),
        ("a", "../1.0.0"),
    ] {
        assert_eq!(of(name, version), None, "{name} {version}");
    }
    assert!(
        places_of(
            &crate::packages::tests::files(&[None]),
            &package("a", "1.0.0")
        )
        .is_empty()
    );

    // As crates.io's word is held against it: the hash of what is there, whatever it is, crates.io's before the others.
    let as_is = |name: &str| {
        CratesIo.cached_as(
            &crate::packages::tests::files(&caches),
            &package(name, "1.0.0"),
        )
    };
    assert_eq!(as_is("a"), Some(Hash::Sha256(sha256(b"y"))));
    assert_eq!(as_is("b"), None);
    let sha512 = Hash::Sha512([0; 64]);
    let one = package("a", "1.0.0");
    assert_eq!(
        CratesIo.cached_archive(&crate::packages::tests::files(&caches), &one, &sha512),
        None
    );
}
