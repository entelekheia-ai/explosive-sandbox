// SPDX-License-Identifier: Apache-2.0
//! Packages as npm installs them, from archives in a cache as npm keeps it, and what a project does to them.

use std::cell::RefCell;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use base64::Engine;
use sha2::{Digest, Sha256, Sha512};

use super::signatures::sharded;
use super::*;

/// Each folder is named from the script's own, which can be in `.explosive-sandbox` itself.
#[test]
fn a_folder_of_a_script_is_in_place_only_among_packages_that_are_compared() {
    let bin = "node_modules/.bin/a";
    for (script, folder, is) in [
        (bin, "../node_modules", true),
        (bin, "../.pnpm/a@1/node_modules", true),
        (bin, "../../src", false),
        (bin, "../../.explosive-sandbox/tests/node_modules", false),
        (bin, "../../.Explosive-Sandbox/Tests/x/node_modules", false),
        (
            bin,
            "../../.explosive-sandbox/te\u{fb06}s/node_modules",
            false,
        ),
        (bin, "../../.explosive-sandbox/node_modules", true),
        (
            ".explosive-sandbox/node_modules/.bin/a",
            "../../tests/node_modules",
            false,
        ),
    ] {
        assert_eq!(is_in_place(script, folder), is, "{script} {folder}");
    }
}
use crate::compose::tests::Rig;
use crate::packages::archive::{self, MAX_DEPTH, MAX_UNPACKED};
use crate::packages::compare::{MAX_DIFFERENCES, Published, original};
use crate::packages::{Hash, Managers};
use crate::stage::tree::{Id, object};
use crate::state::{Packages, PackagesFound, PathDifference};

type Files = [(String, String)];

/// npm and pnpm alone, with these caches, and the registry made for the tests of signatures.
pub(crate) fn managers(npm: Option<&Path>, pnpm: Option<&Path>) -> Managers {
    static MADE: LazyLock<super::Npm> =
        LazyLock::new(|| super::Npm::signed_by(crate::signed::tests::keys()));
    let caches = [npm, pnpm].map(|cache| cache.map(Path::to_path_buf));
    Managers::new([(&*MADE as &dyn Adapter, caches.to_vec())])
}

/// What npm installs of an archive: its files by path, each with git's hash and whether it is executable.
struct Unpacked {
    files: BTreeMap<String, (Id, bool)>,
    folders: HashSet<String>,
}

fn published(archive: impl Read, late: &dyn Fn() -> bool) -> Option<Published> {
    let any = Hash::Sha512([0; 64]);
    Published::of(&NPM, archive::unpack(archive, &any, &NPM.wants(), late)?)
}

fn unpack(archive: impl Read, late: &dyn Fn() -> bool) -> Option<Unpacked> {
    let published = published(archive, late)?;
    let (files, folders) = published.layout();
    let files = files.iter();
    Some(Unpacked {
        files: files
            .map(|(p, f)| (p.clone(), (f.id(), f.is_exec())))
            .collect(),
        folders: folders.clone(),
    })
}

/// The hash of the content of an archive in memory, as npm installs it and with what is let through left out.
pub(crate) fn content_of(archive: &[u8]) -> Id {
    published(archive, &|| false).unwrap().contents()[1]
}

/// npm's cache at `npm` of a rig, and the lockfile of its project.
pub(crate) struct Npm<'a> {
    rig: &'a Rig,
    lock: RefCell<serde_json::Map<String, serde_json::Value>>,
}

/// An archive as npm publishes it.
pub(crate) fn archive(entries: &[(&str, tar::EntryType, u32, &[u8])]) -> Vec<u8> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    for (path, kind, mode, content) in entries {
        let mut header = tar::Header::new_ustar();
        // Past `set_path`, which refuses what a hostile archive has.
        header.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(*mode);
        header.set_size(content.len() as u64);
        header.set_cksum();
        tar.append(&header, *content).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

pub(crate) fn integrity(bytes: &[u8]) -> String {
    let hash = Sha512::digest(bytes);
    let hash = base64::engine::general_purpose::STANDARD.encode(hash);
    format!("sha512-{hash}")
}

fn url(name: &str, version: &str) -> String {
    let base = name.rsplit('/').next().unwrap();
    format!("{REGISTRY}/{name}/-/{base}-{version}.tgz")
}

impl<'a> Npm<'a> {
    pub(crate) fn new(rig: &'a Rig) -> Npm<'a> {
        Npm {
            rig,
            lock: RefCell::default(),
        }
    }

    /// Installs `name` at `folder`, and leaves its archive in the cache when `cached`.
    pub(crate) fn install(
        &self,
        folder: &str,
        name: &str,
        version: &str,
        files: &Files,
        cached: bool,
    ) {
        let manifest = format!(r#"{{"name":"{name}","version":"{version}"}}"#);
        let mut files = files.to_vec();
        files.push(("package.json".to_owned(), manifest));
        let entries: Vec<_> = files
            .iter()
            .map(|(p, c)| (format!("package/{p}"), c))
            .collect();
        let entries: Vec<_> = entries
            .iter()
            .map(|(p, c)| (p.as_str(), tar::EntryType::Regular, 0o644, c.as_bytes()))
            .collect();
        let bytes = archive(&entries);
        for (path, content) in &files {
            self.rig.write(&[(&format!("{folder}/{path}"), content)]);
        }
        if cached {
            self.cache(&url(name, version), &bytes);
        }
        self.locked(
            folder,
            serde_json::json!({
                "version": version, "resolved": url(name, version), "integrity": integrity(&bytes),
            }),
        );
    }

    /// Installs `name` with these files, its manifest one of them and `cmd.js` its command, if any, and leaves its archive in the cache.
    pub(crate) fn install_files(
        &self,
        at: &str,
        name: &str,
        version: &str,
        files: &[(&str, &str)],
    ) {
        let entry = |(p, c): &(&str, &str)| (format!("package/{p}"), c.as_bytes().to_vec());
        let entries: Vec<_> = files.iter().map(entry).collect();
        let entries: Vec<_> = entries
            .iter()
            .map(|(p, c)| (p.as_str(), tar::EntryType::Regular, 0o644, &c[..]))
            .collect();
        let bytes = archive(&entries);
        for (path, content) in files {
            let path = format!("{at}/{path}");
            self.rig.write(&[(&path, content)]);
            if path.ends_with("/cmd.js") {
                let path = self.rig.at("p").join(path);
                let exec = std::os::unix::fs::PermissionsExt::from_mode(0o755);
                std::fs::set_permissions(path, exec).unwrap();
            }
        }
        self.cache(&url(name, version), &bytes);
        let entry = serde_json::json!({
            "version": version, "resolved": url(name, version), "integrity": integrity(&bytes),
        });
        self.locked(at, entry);
    }

    /// Puts `bytes` in the cache as the answer to `url`.
    pub(crate) fn cache(&self, url: &str, bytes: &[u8]) {
        let put = |path: String, content: &[u8]| {
            let path = self.rig.at("npm").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        };
        put(sharded("content-v2/sha512", &Sha512::digest(bytes)), bytes);
        let key = format!("make-fetch-happen:request-cache:{url}");
        let line = serde_json::json!({"key": key, "integrity": integrity(bytes)});
        let index = sharded("index-v5", &Sha256::digest(key.as_bytes()));
        put(index, format!("\nhash\t{line}").as_bytes());
    }

    /// The lockfile's word that `path` is a link to `folder`, as for a workspace.
    pub(crate) fn workspace(&self, path: &str, folder: &str) {
        self.locked(path, serde_json::json!({"resolved": folder, "link": true}));
    }

    fn locked(&self, folder: &str, entry: serde_json::Value) {
        self.lock.borrow_mut().insert(folder.to_owned(), entry);
    }

    pub(crate) fn write_lock(&self) {
        let lock = serde_json::json!({"lockfileVersion": 3, "packages": *self.lock.borrow()});
        self.rig.write(&[("package-lock.json", &lock.to_string())]);
    }

    fn found(&self) -> PackagesFound {
        self.write_lock();
        of_npm(self.rig.composed(&self.rig.at("p"), &[]).1)
    }
}

/// A lockfile as pnpm 10.33.0 writes it, of its own folder, with each of `packages` and the hash of its archive.
pub(crate) fn pnpm_lock(packages: &[(&str, &str)]) -> String {
    let quoted = |name: &str| match name.starts_with('@') {
        true => format!("'{name}'"),
        false => name.to_owned(),
    };
    let of = |line: &dyn Fn(&str, &str) -> String| -> String {
        let each = packages
            .iter()
            .map(|(name, hash)| line(&quoted(name), hash));
        each.collect()
    };
    format!(
        "lockfileVersion: '9.0'\n\nsettings:\n  autoInstallPeers: true\n  excludeLinksFromLockfile: false\n\nimporters:\n\n  .: {{}}\n\n\
         packages:\n{}\nsnapshots:\n{}",
        of(&|name, hash| format!("\n  {name}:\n    resolution: {{integrity: {hash}}}\n")),
        of(&|name, _| format!("\n  {name}: {{}}\n")),
    )
}

/// What is said of npm's packages.
fn of_npm(packages: Option<Packages>) -> PackagesFound {
    packages.unwrap().remove("npm").unwrap()
}

fn counts(found: &PackagesFound) -> [u64; 4] {
    assert_eq!(found.loose, 0, "{:?}", found.loose_list);
    [
        found.intact,
        found.altered,
        found.unconfirmed,
        found.doubted,
    ]
}

fn index() -> Vec<(String, String)> {
    vec![("index.js".to_owned(), "x".to_owned())]
}

#[test]
fn a_path_belongs_to_the_innermost_package() {
    for (path, want) in [
        ("node_modules/a", Some("node_modules/a")),
        ("node_modules/a/lib/x.js", Some("node_modules/a")),
        ("x/node_modules/@s/a/y", Some("x/node_modules/@s/a")),
        (
            "node_modules/a/node_modules/b/y",
            Some("node_modules/a/node_modules/b"),
        ),
        ("node_modules/a/node_modules", Some("node_modules/a")),
        ("node_modules/a/my_node_modules/b", Some("node_modules/a")),
        ("node_modules/@s", None),
        ("node_modules/.bin/x", None),
        ("my_node_modules/a", None),
        ("node_modules", None),
        ("src/a", None),
    ] {
        assert_eq!(owner(path), want, "{path}");
    }
}

/// Class: a difference of any kind from what was published.
#[test]
fn whatever_differs_from_the_archive_is_listed_with_both_hashes() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    let files = ["edited", "gone", "mode", "turned", "lib/kept"];
    let files: Vec<_> = files.map(|f| (f.to_owned(), f.to_owned())).to_vec();
    npm.install("node_modules/a", "a", "1.0.0", &files, true);
    assert_eq!(counts(&npm.found()), [1, 0, 0, 0]);
    let at = |path: &str| rig.at("p/node_modules/a").join(path);
    rig.write(&[
        ("node_modules/a/edited", "evil"),
        ("node_modules/a/more", "d"),
    ]);
    std::fs::remove_file(at("gone")).unwrap();
    std::fs::create_dir(at("empty")).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(at("mode"), mode).unwrap();
    std::fs::remove_file(at("turned")).unwrap();
    std::os::unix::fs::symlink("mode", at("turned")).unwrap();
    let found = npm.found();
    assert_eq!(counts(&found), [0, 1, 0, 0]);
    let altered = &found.altered_list.unwrap()[0];
    assert_eq!((altered.count, altered.published.as_str()), (6, "a@1.0.0"));
    assert!(altered.integrity.starts_with("sha512-"));
    use PathDifference::{Added, Missing, Modified};
    let got: Vec<_> = altered
        .differences
        .iter()
        .map(|d| (d.path.as_str(), d.kind))
        .collect();
    let want = [
        ("edited", Modified),
        ("empty", Added),
        ("gone", Missing),
        ("mode", Modified),
        ("more", Added),
        ("turned", Modified),
    ];
    assert_eq!(got, want);
    let id = |text: &str| Some(original(&object("blob", text.as_bytes()).unwrap()));
    let edited = &altered.differences[0];
    assert_eq!(
        (&edited.state, &edited.original),
        (&id("evil"), &id("edited"))
    );
    assert_eq!(
        altered.differences[3].state,
        altered.differences[3].original
    );
    // What a mask took away is told from what the project did.
    std::fs::remove_file(at("turned")).unwrap();
    npm.install("node_modules/a", "a", "1.0.0", &files, true);
    std::fs::remove_file(at("more")).unwrap();
    std::fs::remove_dir(at("empty")).unwrap();
    std::fs::set_permissions(
        at("mode"),
        std::os::unix::fs::PermissionsExt::from_mode(0o644),
    )
    .unwrap();
    let found = of_npm(rig.composed(&rig.at("p"), &["**/gone"]).1);
    let altered = &found.altered_list.unwrap()[0];
    assert_eq!(
        (altered.count, altered.differences[0].kind),
        (1, PathDifference::Masked)
    );
}

/// Class: a package passed off as a published one. The cache's word is asked for, not the project's.
#[test]
fn a_package_is_confirmed_only_by_what_came_from_the_registry_under_that_name() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    npm.install("node_modules/react", "react", "19.0.0", &index(), false);
    assert_eq!(counts(&npm.found()), [0, 0, 1, 0]);
    // The project's own archive, which npm did fetch, from another address.
    let manifest = r#"{"name":"react","version":"19.0.0"}"#.as_bytes();
    let file = tar::EntryType::Regular;
    let forged = archive(&[
        ("package/index.js", file, 0o644, b"x"),
        ("package/package.json", file, 0o644, manifest),
    ]);
    npm.cache("https://example.com/react-19.0.0.tgz", &forged);
    let entry = |resolved: &str| {
        serde_json::json!({
            "version": "19.0.0", "resolved": resolved, "integrity": integrity(&forged),
        })
    };
    let member = || {
        let (members, _) = rig.composed(&rig.at("p"), &[]);
        let own = members
            .list
            .iter()
            .find(|m| m.contains("node_modules/react"));
        own.unwrap().clone()
    };
    for resolved in ["https://example.com/react-19.0.0.tgz", "file:react.tgz"] {
        npm.locked("node_modules/react", entry(resolved));
        // It is what the lockfile asks for, and is not said to be the registry's.
        let found = npm.found();
        assert_eq!(counts(&found), [1, 0, 0, 1]);
        assert!(member().contains(";kind=unasked;"), "{}", member());
        assert_eq!(
            found.doubted_list.unwrap()[0].why,
            [PackageDoubt::OtherSource]
        );
    }
    npm.locked("node_modules/react", entry(&url("react", "19.0.0")));
    assert_eq!(
        counts(&npm.found()),
        [1, 0, 0, 0],
        "the registry never gave this archive, and the lockfile asks for it"
    );
    assert!(member().contains(";kind=intact;"), "{}", member());
    // The registry's own is another, so it has no name of the registry's.
    npm.cache(
        &url("react", "19.0.0"),
        &archive(&[("package/index.js", file, 0o644, b"y")]),
    );
    assert_eq!(counts(&npm.found()), [1, 0, 0, 0]);
    assert!(member().contains(";kind=intact;"), "{}", member());
    npm.cache(&url("react", "19.0.0"), &forged);
    assert_eq!(counts(&npm.found()), [1, 0, 0, 0]);
    assert!(member().starts_with("ref:pkg:npm/react@19.0.0;"));
    // Content that is not what its name says.
    let content = sharded("content-v2/sha512", &Sha512::digest(&forged));
    std::fs::write(rig.at("npm").join(content), b"other").unwrap();
    assert_eq!(counts(&npm.found()), [0, 0, 1, 0]);
}

/// Class: two that do not say the same of who a package is.
#[test]
fn names_that_do_not_agree_are_told_whatever_the_files_are() {
    use PackageDoubt::{NoName, NotInLockfile, OtherName, OtherVersion};
    let doubts = |spoil: &dyn Fn(&Rig, &Npm)| {
        let rig = Rig::bare();
        let npm = Npm::new(&rig);
        npm.install("node_modules/a", "a", "1.0.0", &index(), true);
        spoil(&rig, &npm);
        let found = npm.found();
        let doubted = found.doubted_list.clone().unwrap();
        (
            found.intact,
            doubted.first().map(|d| d.why.clone()).unwrap_or_default(),
        )
    };
    let own = |text: &'static str| {
        move |rig: &Rig, _: &Npm| rig.write(&[("node_modules/a/package.json", text)])
    };
    assert_eq!(doubts(&|_, _| ()), (1, vec![]));
    assert_eq!(
        doubts(&own(r#"{"name":"b","version":"1.0.0"}"#)),
        (0, vec![OtherName])
    );
    assert_eq!(
        doubts(&own(r#"{"name":"a","version":"2.0.0"}"#)),
        (0, vec![OtherVersion])
    );
    assert_eq!(doubts(&own("{}")), (0, vec![NoName]));
    let stray = |rig: &Rig, _: &Npm| {
        rig.write(&[(
            "node_modules/s/package.json",
            r#"{"name":"s","version":"1.0.0"}"#,
        )]);
    };
    assert_eq!(doubts(&stray), (1, vec![NotInLockfile]));
    // Another package's published files, in the folder of the one the code asks for.
    let other = |_: &Rig, npm: &Npm| {
        npm.install("node_modules/react", "evil", "1.0.0", &index(), true);
        let mut entry = npm.lock.borrow()["node_modules/react"].clone();
        entry["name"] = "evil".into();
        npm.locked("node_modules/react", entry);
    };
    assert_eq!(doubts(&other), (2, vec![OtherName]));
}

/// Class: a package that is as it was published, where the lockfile has another version of it. Nothing of the folder it is in says so.
#[test]
fn a_link_to_another_version_than_the_lockfiles_leaves_a_doubt() {
    for (version, why) in [
        ("1.0.0", None),
        ("2.0.0", Some(vec![PackageDoubt::OtherVersion])),
    ] {
        let rig = Rig::bare();
        let npm = Npm::new(&rig);
        npm.install("node_modules/b", "b", "1.0.0", &index(), true);
        npm.install(
            "node_modules/b/node_modules/a",
            "a",
            version,
            &index(),
            true,
        );
        std::os::unix::fs::symlink("b/node_modules/a", rig.at("p/node_modules/a")).unwrap();
        let entry = serde_json::json!({"version": "1.0.0", "resolved": url("a", "1.0.0")});
        npm.locked("node_modules/a", entry);
        let found = npm.found();
        assert_eq!((found.intact, found.loose), (2, 0));
        let doubted = found.doubted_list.unwrap();
        assert_eq!(found.doubted, doubted.len() as u64);
        let doubted = doubted.into_iter().map(|one| (one.path, one.why)).next();
        let at = "node_modules/b/node_modules/a".to_owned();
        assert_eq!(doubted, why.map(|why| (at, why)), "{version}");
    }
}

/// A checkout inside the project has a lockfile of its own, which speaks for its packages and for no other's.
#[test]
fn the_nearest_lockfile_speaks_for_a_package() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &index(), true);
    let entry = npm.lock.borrow()["node_modules/a"].clone();
    let own = |version: &str| format!(r#"{{"name":"a","version":"{version}"}}"#);
    let inner = serde_json::json!({"packages": {"node_modules/a": entry}});
    rig.write(&[
        ("trees/one/package-lock.json", &inner.to_string()),
        ("trees/one/node_modules/a/package.json", &own("1.0.0")),
        ("trees/one/node_modules/a/index.js", "x"),
        (
            "trees/one/packages/w/node_modules/a/package.json",
            &own("1.0.0"),
        ),
    ]);
    let found = npm.found();
    assert_eq!(counts(&found), [2, 0, 1, 1]);
    let doubted = found.doubted_list.unwrap();
    assert_eq!(doubted[0].path, "trees/one/packages/w/node_modules/a");
}

/// Class: an archive made to write elsewhere, to be read two ways, or to fill the memory.
#[test]
fn a_hostile_archive_is_no_reference() {
    let file = tar::EntryType::Regular;
    let of =
        |entries: &[(&str, tar::EntryType, u32, &[u8])]| unpack(&archive(entries)[..], &|| false);
    let good = of(&[
        ("package/bin/run", file, 0o644, b"r"),
        ("package/x", file, 0o755, b"x"),
        ("package/node_modules/in/y", file, 0o644, b"y"),
        ("package/link", tar::EntryType::Symlink, 0o644, b""),
        (
            "package/package.json",
            file,
            0o644,
            br#"{"bin":{"a":"./bin/run","b":"../../out"}}"#,
        ),
    ])
    .unwrap();
    let got: Vec<_> = good
        .files
        .iter()
        .map(|(p, (_, exec))| (p.as_str(), *exec))
        .collect();
    assert_eq!(
        got,
        [("bin/run", true), ("package.json", false), ("x", true)]
    );
    for bad in [
        "package/../../out",
        "/package/x",
        "package/a/../b",
        "./package/x",
        "package//x",
    ] {
        assert!(of(&[(bad, file, 0o644, b"x")]).is_none(), "{bad}");
    }
    let same = [
        ("package/x", file, 0o644, &b"1"[..]),
        ("package/./x", file, 0o644, b"1"),
    ];
    assert!(of(&same).is_some());
    for twice in ["package/x", "package/./x", "package/X", "other/x"] {
        let both = [
            ("package/x", file, 0o644, &b"1"[..]),
            (twice, file, 0o644, &b"2"[..]),
        ];
        assert!(of(&both).is_none(), "{twice}");
    }
    let whole = archive(&[("package/x", file, 0o644, &[0; 100_000])]);
    assert!(unpack(&whole[..whole.len() / 2], &|| false).is_none());
    assert!(unpack(&b"not gzip"[..], &|| false).is_none());
    assert!(unpack(&whole[..], &|| true).is_none());
    // A size its header makes up is not one that is set aside.
    let mut header = tar::Header::new_ustar();
    header.set_path("package/x").unwrap();
    header.set_size(MAX_UNPACKED - 1024);
    header.set_mode(0o644);
    header.set_cksum();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut gzip, header.as_bytes()).unwrap();
    assert!(unpack(&gzip.finish().unwrap()[..], &|| false).is_none());
    assert_eq!(sha512_of("sha512-AAAA"), None);
    assert_eq!(sha512_of("sha1-AAAA"), None);
}

/// Class: a list as long as the project makes it.
#[test]
fn the_lists_have_a_bound_and_the_counts_do_not() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    for n in 0..150 {
        let name = format!("package-{n}");
        npm.install(
            &format!("node_modules/{name}"),
            &name,
            "1.0.0",
            &index(),
            true,
        );
        for extra in 0..60 {
            rig.write(&[(&format!("node_modules/{name}/extra-{extra:02}"), "x")]);
        }
    }
    let found = npm.found();
    assert_eq!((counts(&found), found.cut), ([0, 150, 0, 0], true));
    let list = found.altered_list.unwrap();
    assert_eq!(
        (list[0].count, list[0].differences.len()),
        (60, MAX_DIFFERENCES)
    );
    let bytes = serde_json::to_string(&list).unwrap().len();
    assert!(!list.is_empty() && bytes <= 64 * 1024 + 2, "{bytes}");
}

/// Class: code that Node loads as a package, beside packages that are all as published.
#[test]
fn what_stands_beside_the_packages_is_not_passed_over() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    let react = r#"{"name":"react","version":"1.0.0","bin":"cmd.js"}"#;
    let react = [("package.json", react), ("cmd.js", "x")];
    npm.install_files("node_modules/react", "react", "1.0.0", &react);
    npm.install("node_modules/@s/b", "@s/b", "1.0.0", &index(), true);
    let link = |target: &str, path: &str| {
        let path = rig.at("p").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(target, path).unwrap();
    };
    rig.write(&[
        ("node_modules/.package-lock.json", "{}"),
        ("vendor/evil/index.js", "x"),
    ]);
    link("../react/cmd.js", "node_modules/.bin/react");
    assert_eq!(counts(&npm.found()), [2, 0, 0, 0]);
    rig.write(&[
        ("node_modules/react.js", "x"),
        ("node_modules/@s/b.js", "x"),
        ("node_modules/.cache/x", "x"),
        ("node_modules/.bin/script", "x"),
        ("node_modules/react/node_modules/lodash.js", "x"),
        (".pnp.cjs", "x"),
    ]);
    link("../../vendor/evil/index.js", "node_modules/.bin/out");
    link("../../../../../../../../bin/sh", "node_modules/.bin/far");
    link("/bin/sh", "node_modules/.bin/root");
    link("../vendor/evil", "node_modules/evil");
    link("../vendor", "other/node_modules");
    let found = npm.found();
    assert_eq!((found.intact, found.altered, found.unconfirmed), (2, 0, 0));
    let mut want = vec![
        ".pnp.cjs",
        "node_modules/.bin/far",
        "node_modules/.bin/out",
        "node_modules/.bin/root",
        "node_modules/.bin/script",
        "node_modules/.cache",
        "node_modules/@s/b.js",
        "node_modules/evil",
        "node_modules/react.js",
        "node_modules/react/node_modules/lodash.js",
        "other/node_modules",
    ];
    want.sort_unstable();
    assert_eq!(found.loose_list.unwrap(), want);
}

/// Class: an archive npm does not install as its plain contents, and one that two readers read differently.
#[test]
fn an_archive_is_read_as_npm_installs_it_or_not_at_all() {
    let (file, folder) = (tar::EntryType::Regular, tar::EntryType::Directory);
    let of =
        |entries: &[(&str, tar::EntryType, u32, &[u8])]| unpack(&archive(entries)[..], &|| false);
    let blob = |text: &[u8]| object("blob", text).unwrap();
    let bin = |manifest: &[u8]| {
        of(&[
            ("package/package.json", file, 0o644, manifest),
            (
                "package/cli/run",
                file,
                0o644,
                b"#!/usr/bin/env node\r\nx\r\n",
            ),
            ("package/cli/lib", file, 0o644, b"x\r\n"),
        ])
        .unwrap()
        .files
    };
    let fixed = (blob(b"#!/usr/bin/env node\nx\r\n"), true);
    let files = bin(br#"{"bin":"cli/run"}"#);
    assert_eq!(
        (files["cli/run"], files["cli/lib"]),
        (fixed, (blob(b"x\r\n"), false))
    );
    let files = bin(br#"{"directories":{"bin":"./cli"}}"#);
    assert_eq!(
        (files["cli/run"], files["cli/lib"]),
        (fixed, (blob(b"x\r\n"), true))
    );
    assert!(!bin(b"{}")["cli/run"].1);
    // Which of the two names comes first does not matter.
    let both = [
        ("package/.gitignore", file, 0o644, &b"g"[..]),
        ("package/.npmignore", file, 0o644, &b"n"[..]),
    ];
    for entries in [[both[0], both[1]], [both[1], both[0]]] {
        let files = of(&entries).unwrap().files;
        assert_eq!((files.len(), files[".npmignore"].0), (1, blob(b"n")));
    }
    assert_eq!(of(&both[..1]).unwrap().files[".npmignore"].0, blob(b"g"));
    let old = of(&[
        ("package/lib/", file, 0o755, b""),
        ("package/f", tar::EntryType::Continuous, 0o644, b"f"),
    ])
    .unwrap();
    assert!(old.folders.contains("lib") && old.files["f"].0 == blob(b"f"));
    assert!(
        of(&[
            ("package/A/x", file, 0o644, b"1"),
            ("package/a/y", file, 0o644, b"2")
        ])
        .is_none()
    );
    assert!(
        of(&[
            ("package/A", folder, 0o755, b""),
            ("package/a", folder, 0o755, b"")
        ])
        .is_none()
    );

    // An entry after the end, which npm goes on to.
    let part = |name: &str, zeros: usize| {
        let mut header = tar::Header::new_ustar();
        header.set_path(name).unwrap();
        header.set_size(0);
        header.set_mode(0o644);
        header.set_cksum();
        [header.as_bytes().to_vec(), vec![0; 512 * zeros]].concat()
    };
    let gzip = |bytes: &[u8]| {
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gzip, bytes).unwrap();
        gzip.finish().unwrap()
    };
    assert!(unpack(&gzip(&part("package/a", 4))[..], &|| false).is_some());
    for zeros in [1, 2, 5] {
        let more = [part("package/a", zeros), part("package/b", 2)].concat();
        assert!(unpack(&gzip(&more)[..], &|| false).is_none(), "{zeros}");
    }
}

/// Class: a header that extends another, at any size and saying anything.
#[test]
fn extended_headers_give_a_path_and_nothing_else() {
    let file = tar::EntryType::Regular;
    let record = |key: &str, value: &str| {
        let body = format!(" {key}={value}\n");
        let mut len = body.len() + 1;
        while len.to_string().len() + body.len() != len {
            len += 1;
        }
        format!("{len}{body}")
    };
    let long = format!("package/{}/f", "d".repeat(200));
    let of = |kind: tar::EntryType, content: &str| {
        let entries = [
            ("x", kind, 0o644, content.as_bytes()),
            ("package/short", file, 0o644, &b"1"[..]),
        ];
        let files = unpack(&archive(&entries)[..], &|| false)?.files;
        Some(files.into_keys().next().unwrap())
    };
    let (local, global) = (tar::EntryType::XHeader, tar::EntryType::XGlobalHeader);
    let want = Some(long["package/".len()..].to_owned());
    assert_eq!(of(local, &record("path", &long)), want);
    assert_eq!(of(tar::EntryType::GNULongName, &format!("{long}\0")), want);
    assert_eq!(
        of(global, &record("comment", "x")),
        Some("short".to_owned())
    );
    assert_eq!(of(local, &record("path", "package/../../out")), None);
    assert_eq!(of(local, &record("size", "9")), None);
    assert_eq!(of(global, &record("path", &long)), None);
    assert_eq!(of(local, &record("mode", "755")), None);
    let hidden = record("comment", "x\n30 path=package/index.js");
    assert_eq!(of(local, &hidden), None);
    assert_eq!(of(local, "999 path=x\n"), None);
    assert_eq!(of(local, &record("comment", &"x".repeat(70_000))), None);
    assert_eq!(
        of(
            local,
            &record("path", &format!("package/{}", "x".repeat(5000)))
        ),
        None
    );
}

/// Class: a name or a version that reads as another in the record.
#[test]
fn only_names_and_versions_as_npm_writes_them_are_the_registrys() {
    for name in ["react", "@s/a-b", "JSONStream", "a.b_c~d"] {
        assert!(is_name(name), "{name}");
    }
    for name in [
        "",
        "../react",
        "@s",
        "@s/a/b",
        ".a",
        "_a",
        "a b",
        "a\u{202e}b",
        "a/b",
        "evil?x",
        "@/a",
        "a%2fb",
    ] {
        assert!(!is_name(name), "{name}");
    }
    for version in ["19.0.0", "1.0.0-rc.1+build-2"] {
        assert!(is_version(version), "{version}");
    }
    for version in [
        "",
        "x",
        "1.0.0/2",
        "1.0.0\u{202e}x",
        "1.0.0?/react@19",
        "1 0",
    ] {
        assert!(!is_version(version), "{version}");
    }
}

/// A workspace as npm links it, and what only looks like one.
#[test]
fn a_link_to_a_folder_of_the_project_with_its_name_is_told_apart() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    rig.write(&[
        ("packages/w/package.json", r#"{"name":"@s/w"}"#),
        ("packages/evil/package.json", r#"{"name":"evil"}"#),
        ("packages/bare/index.js", "x"),
        ("node_modules/real/package.json", r#"{"name":"alias"}"#),
        (".git/w/package.json", r#"{"name":"git"}"#),
    ]);
    std::fs::create_dir_all(rig.at("p/node_modules/@s")).unwrap();
    std::fs::create_dir_all(rig.at("out")).unwrap();
    std::fs::write(rig.at("out/package.json"), r#"{"name":"out"}"#).unwrap();
    std::os::unix::fs::symlink("evil", rig.at("p/packages/through")).unwrap();
    for (target, path) in [
        ("../../packages/w", "@s/w"),
        ("../packages/evil", "react"),
        ("../packages/bare", "bare"),
        ("../../out", "out"),
        ("./real", "alias"),
        ("../.git/w", "git"),
        ("../packages/none", "none"),
        ("../packages/through", "evil"),
    ] {
        std::os::unix::fs::symlink(target, rig.at("p/node_modules").join(path)).unwrap();
        let to = target.trim_start_matches("./").trim_start_matches("../");
        npm.workspace(&format!("node_modules/{path}"), to);
    }
    // The same as the good one, and the lockfile has it as the registry's, elsewhere, or not at all.
    rig.write(&[
        ("packages/x/package.json", r#"{"name":"x"}"#),
        ("packages/y/package.json", r#"{"name":"y"}"#),
        ("packages/z/package.json", r#"{"name":"z"}"#),
    ]);
    for name in ["x", "y", "z"] {
        let path = rig.at("p/node_modules").join(name);
        std::os::unix::fs::symlink(format!("../packages/{name}"), path).unwrap();
    }
    npm.locked(
        "node_modules/x",
        serde_json::json!({
            "version": "1.0.0", "resolved": url("x", "1.0.0"), "integrity": "sha512-x",
        }),
    );
    npm.workspace("node_modules/y", "packages/w");
    let found = npm.found();
    let linked = found.linked_list.unwrap();
    assert_eq!((found.linked, linked.len()), (1, 1));
    let one = (linked[0].path.as_str(), linked[0].target.as_str());
    assert_eq!(one, ("node_modules/@s/w", "../../packages/w"));
    // One is a link to a package that has the link's name, and so judged as that package.
    assert_eq!(found.loose, 9);
}

/// Class: a project that had npm given another archive than the registry's, as far as it still shows.
#[test]
fn the_settings_that_lead_npm_elsewhere_are_named_without_their_values() {
    let of = |text: &str| {
        let rig = Rig::bare();
        let npm = Npm::new(&rig);
        npm.install("node_modules/a", "a", "1.0.0", &index(), true);
        rig.write(&[("sub/.npmrc", text)]);
        let found = npm.found();
        let json = serde_json::to_string(&found).unwrap();
        assert!(!json.contains("SECRET"), "{json}");
        found.settings
    };
    let harmless = "; registry=x\n//registry.npmjs.org/:_authToken=SECRET\nsave-exact=true\n\
        registry=https://registry.npmjs.org/\nstrict-ssl=true\n@s:registry=https://SECRET\n";
    assert_eq!(of(harmless), [""; 0]);
    // npm cuts a comment out of a value, but for one between quotes and one behind an escape.
    let public = "https://registry.npmjs.org";
    for end in ["/ # ours", ";ours", " ;x\nstrict-ssl=true # yes"] {
        assert_eq!(of(&format!("registry={public}{end}")), [""; 0], "{end}");
    }
    for value in [
        format!("\"{public};@SECRET/\""),
        format!("'{public}#@SECRET/'"),
        format!("{public}\\;@SECRET/"),
        format!("{public}@SECRET/;x"),
        format!("# {public}"),
    ] {
        assert_eq!(of(&format!("registry={value}")), ["registry"], "{value}");
    }
    assert_eq!(of("https-proxy = http://u:SECRET@h\r\n"), ["proxy"]);
    let all = "\"strict-ssl\" = false\nPROXY=SECRET\nregistry=https://SECRET\ncafile=/SECRET\nca[]=SECRET";
    assert_eq!(of(all), ["registry", "proxy", "strict-ssl", "ca"]);
    assert_eq!(of(&"x".repeat(MAX_MANIFEST as usize + 1)), ["unread"]);
    assert_eq!(of("https-prox${NOPE?}y=SECRET"), ["unread"]);
    assert_eq!(of("\"https-pro\\u0078y\"=SECRET"), ["unread"]);
    for key in ["userconfig", "globalconfig", "prefix"] {
        assert_eq!(of(&format!("{key};x=/SECRET")), ["other-file"], "{key}");
    }
    let all = "strict-ssl;x=false\nproxy#x=SECRET\nregistry[]=https://SECRET\ncafile[]=/SECRET";
    assert_eq!(of(all), ["registry", "proxy", "strict-ssl", "ca"]);
    assert_eq!(of("'[\"strict-ssl\"]'=false"), ["strict-ssl"]);
}

/// Class: a file of the project that is there and is not read, by how far down it is. A path of the stage can be longer than one that the
/// system takes at once.
#[test]
fn a_setting_counts_however_long_its_path_is() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &index(), false);
    npm.write_lock();
    let make = r#"for n in $(seq 21); do mkdir "$1" && cd -P "$1" || exit 1; done; echo "registry=https://x" > .npmrc"#;
    let made = std::process::Command::new("/bin/sh")
        .args(["-c", make, "sh", &"d".repeat(200)])
        .current_dir(rig.at("p"))
        .status()
        .unwrap();
    assert!(made.success());
    let found = npm.found();
    assert_eq!(found.settings, ["registry"]);
    let (members, _) = rig.composed(&rig.at("p"), &[]);
    let own = |m: &&String| m.contains("node_modules/a");
    let own = members.list.iter().find(own).unwrap();
    assert!(own.contains(";kind=unconfirmed;"), "{own}");
}

/// Class: a field that says yes or no, and holds all that a project writes there. What is in it is passed over, so it can be as deep as it likes.
#[test]
fn a_flag_of_an_entry_says_yes_or_no_and_holds_nothing() {
    let deep = format!("[{}1{}]", "[".repeat(1000), "]".repeat(1000));
    let maps = format!("{}1{}", "{\"a\":".repeat(1000), "}".repeat(1000));
    for field in ["inBundle", "bundleDependencies", "hasShrinkwrap"] {
        for (value, want) in [
            ("null", false),
            ("false", false),
            ("[]", false),
            ("true", true),
            ("0", true),
            ("-1", true),
            ("1.5", true),
            ("\"\"", true),
            ("\"\\u0061\"", true),
            ("{}", true),
            ("[null]", true),
            (&deep, true),
            (&maps, true),
        ] {
            let text = format!(
                r#"{{"packages":{{"node_modules/a":{{"{field}":{value},"version":"1.0.0"}}}}}}"#
            );
            let lock = Lock::read(&text, &|_| true, &|_| true);
            let lock = lock.unwrap_or_else(|| panic!("{field}: {value:.20}"));
            let entry = &lock.packages["node_modules/a"];
            let flags = [
                entry.in_bundle,
                entry.bundle_dependencies,
                entry.has_shrinkwrap,
            ];
            assert_eq!(flags.contains(&Flag(true)), want, "{field}: {value:.20}");
            assert_eq!(entry.version.as_deref(), Some("1.0.0"));
        }
    }
}

/// Class: a small archive, lockfile or link that costs the host much more than its size.
#[test]
fn what_a_name_costs_is_bounded() {
    let file = tar::EntryType::Regular;
    for (steps, taken) in [(MAX_DEPTH - 2, true), (MAX_DEPTH, false)] {
        let body = format!(" path=package/{}f\n", "d/".repeat(steps));
        let record = format!("{}{body}", body.len() + 3);
        let entries = [
            ("x", tar::EntryType::XHeader, 0o644, record.as_bytes()),
            ("y", file, 0o644, &b"1"[..]),
        ];
        assert_eq!(
            unpack(&archive(&entries)[..], &|| false).is_some(),
            taken,
            "{steps}"
        );
    }
    // A folder with a body, which npm reads as entries.
    let body = archive(&[("package/index.js", file, 0o644, b"evil")]);
    let folder = [("package/lib", tar::EntryType::Directory, 0o755, &body[..])];
    assert!(unpack(&archive(&folder)[..], &|| false).is_none());

    let is_there = |folder: &str| folder == "node_modules/a";
    let text = r#"{"lockfileVersion":3,"packages":{"":{"name":"x"},"node_modules/a":{"version":"1"},"b":7}}"#;
    let lock = Lock::read(text, &is_there, &is_there).unwrap();
    assert_eq!(lock.packages.len(), 1);
    for bad in [
        "",
        "[]",
        "{} {}",
        r#"{"packages":[]}"#,
        r#"{"packages":{"node_modules/a":7}}"#,
    ] {
        assert!(Lock::read(bad, &is_there, &is_there).is_none(), "{bad}");
    }
}

/// Class: a doubt told by an entry that npm does not read. Of two keys that are equal the last counts, as for `JSON.parse`.
#[test]
fn the_last_of_two_keys_of_a_lockfile_is_the_one_that_is_read() {
    let read = |text: &str| {
        let lock = Lock::read(text, &|_| true, &|_| true).unwrap();
        let mut all: Vec<_> = lock.packages.into_iter().collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        let all = all.into_iter().map(|(at, one)| (at, one.version.unwrap()));
        (all.collect::<Vec<_>>(), lock.is_sure)
    };
    let of = |all: &[(&str, &str)]| -> Vec<_> {
        let all = all
            .iter()
            .map(|(at, version)| ((*at).to_owned(), (*version).to_owned()));
        all.collect()
    };
    assert_eq!(
        read(r#"{"packages":{"a":{"version":"1"}}}"#),
        (of(&[("a", "1")]), true)
    );
    assert_eq!(
        read(r#"{"packages":{"a":{"version":"1"}},"packages":{"b":{"version":"2"}}}"#),
        (of(&[("b", "2")]), false)
    );
    assert_eq!(
        read(r#"{"packages":{"a":{"version":"1"},"\u0061":{"version":"2"}}}"#),
        (of(&[("a", "2")]), false)
    );
    assert_eq!(read(r#"{"dependencies":{}}"#), (of(&[]), false));
    // One with more than are told apart, by a key that is there once.
    for (count, is_sure) in [(MAX_ENTRIES, true), (MAX_ENTRIES + 1, false)] {
        let keys: Vec<_> = (0..count).map(|n| format!("\"{n}\":0")).collect();
        let text = format!("{{\"packages\":{{{}}}}}", keys.join(","));
        let lock = Lock::read(&text, &|_| false, &|_| false).unwrap();
        assert_eq!(lock.is_sure, is_sure, "{count}");
    }
}

/// Class: a link that leads elsewhere than its text says, when a step of it is a link too.
#[test]
fn a_link_that_goes_up_again_after_a_name_is_not_followed() {
    let at = "node_modules/.bin/tsc";
    assert_eq!(
        led_to(at, "../a/x.js").as_deref(),
        Some("node_modules/a/x.js")
    );
    assert_eq!(led_to(at, "./../../w").as_deref(), Some("w"));
    for bad in [
        "../../alias/../node_modules/a/x.js",
        "../../../out",
        "/a",
        "x/..",
    ] {
        assert_eq!(led_to(at, bad), None, "{bad}");
    }
}

/// The first bytes of a `.DS_Store` as Finder writes it.
pub(crate) const FINDER: &str = "\0\0\0\u{1}Bud1\0";

/// Class: a file let through by its name, and what else bears the name.
#[test]
fn a_ds_store_file_alters_no_package_and_is_recorded_apart() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    let files = ["index.js", "lib/x"].map(|f| (f.to_owned(), "x".to_owned()));
    npm.install("node_modules/a", "a", "1.0.0", &files, true);
    let of = || {
        npm.write_lock();
        let (members, found) = rig.composed(&rig.at("p"), &[]);
        let end = "corpus=node_modules/a/package.json;lock=package-lock.json";
        let package = members.list.iter().find(|m| m.ends_with(end)).cloned();
        (package, members, counts(&of_npm(found)))
    };
    let (package, before, _) = of();
    for path in [
        "node_modules/a/.DS_Store",
        "node_modules/.DS_Store",
        "node_modules/a/lib/.DS_Store",
    ] {
        rig.write(&[(path, FINDER)]);
    }
    let (same, after, found) = of();
    // The package has the hash of what was published, and the file one of its own.
    assert_eq!(
        (package.is_some(), &same, found),
        (true, &package, [1, 0, 0, 0])
    );
    assert_ne!(after.root, before.root);
    assert!(
        after
            .list
            .iter()
            .any(|m| m.ends_with("#node_modules/a/lib/.DS_Store;kind=tolerated"))
    );
    rig.write(&[("node_modules/a/more/.DS_Store", FINDER)]);
    assert_eq!(of().2, [0, 1, 0, 0], "a folder that was not published");
    std::fs::remove_dir_all(rig.at("p/node_modules/a/more")).unwrap();
    let at = rig.at("p/node_modules/a/.DS_Store");
    for spoil in ["link", "folder", "command", "case", "code"] {
        std::fs::remove_file(&at).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        let mut made = at.clone();
        match spoil {
            "link" => std::os::unix::fs::symlink("index.js", &at).unwrap(),
            "folder" => rig.write(&[("node_modules/a/.DS_Store/index.js", "x")]),
            "command" => {
                rig.write(&[("node_modules/a/.DS_Store", FINDER)]);
                std::fs::set_permissions(&at, mode).unwrap();
            }
            // What a loader that requires all there is in a folder runs.
            "code" => rig.write(&[("node_modules/a/.DS_Store", "console.log(1)")]),
            _ => {
                rig.write(&[("node_modules/a/.ds_store", FINDER)]);
                made = rig.at("p/node_modules/a/.ds_store");
            }
        }
        assert_eq!(of().2, [0, 1, 0, 0], "{spoil}");
        if spoil == "folder" {
            std::fs::remove_dir_all(&made).unwrap();
        } else {
            std::fs::remove_file(&made).unwrap();
        }
        rig.write(&[("node_modules/a/.DS_Store", FINDER)]);
    }
}

/// Class: a file of the archive that is let through too.
#[test]
fn a_package_published_with_a_ds_store_is_intact_as_it_is_installed() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    let files = [("lib/.DS_Store", FINDER), ("lib/x", "x")];
    let files = files.map(|(p, c)| (p.to_owned(), c.to_owned()));
    npm.install("node_modules/a", "a", "1.0.0", &files, true);
    assert_eq!(counts(&npm.found()), [1, 0, 0, 0]);
    // Finder writes it anew.
    let other = format!("{FINDER}x");
    rig.write(&[("node_modules/a/lib/.DS_Store", &other)]);
    assert_eq!(counts(&npm.found()), [1, 0, 0, 0]);
}

/// Class: a `.npmrc` that npm reads and a simpler reader does not.
#[test]
fn a_setting_is_found_however_npm_would_read_it() {
    for (path, text) in [
        (".npmrc", "fund=false\rproxy=http://x\rloglevel=warn"),
        (".npmrc", "\u{feff}proxy=http://x"),
        (".NPMRC", "proxy=http://x"),
    ] {
        let rig = Rig::bare();
        let npm = Npm::new(&rig);
        npm.install("node_modules/a", "a", "1.0.0", &index(), true);
        rig.write(&[(path, text)]);
        assert_eq!(npm.found().settings, ["proxy"], "{text:?}");
    }
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &index(), true);
    npm.write_lock();
    rig.write(&[(".npmrc", "proxy=http://x")]);
    let found = of_npm(rig.composed(&rig.at("p"), &[".npmrc"]).1);
    assert_eq!(found.settings, ["unread"]);
}

#[test]
fn a_file_esbuild_takes_from_its_own_packages_is_left_to_the_signatures() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    let own = [
        ("package.json", r#"{"name":"esbuild","version":"1.0.0"}"#),
        ("bin/esbuild", "script"),
    ];
    npm.install_files("node_modules/esbuild", "esbuild", "1.0.0", &own);
    let native = [
        ("package.json", r#"{"name":"@esbuild/x","version":"1.0.0"}"#),
        ("bin/esbuild", "native"),
    ];
    npm.install_files("node_modules/@esbuild/x", "@esbuild/x", "1.0.0", &native);
    assert_eq!(counts(&npm.found()), [2, 0, 0, 0]);
    let at = "node_modules/esbuild/bin/esbuild";
    rig.write(&[(at, "native")]);
    let found = npm.found();
    assert_eq!(counts(&found), [1, 0, 1, 0]);
    // What differs is told, for the case that no signature can be had.
    let told = &found.altered_list.unwrap()[0];
    assert_eq!(
        (told.count, &told.differences[0].path[..]),
        (1, "bin/esbuild")
    );
    rig.write(&[(at, "evil")]);
    assert_eq!(counts(&npm.found()), [1, 1, 0, 0]);
    rig.write(&[(at, "native"), ("node_modules/esbuild/more", "x")]);
    assert_eq!(counts(&npm.found()), [1, 1, 0, 0]);
    // No other package takes a file.
    let other = [
        ("package.json", r#"{"name":"other","version":"1.0.0"}"#),
        ("bin/esbuild", "script"),
    ];
    std::fs::remove_dir_all(rig.at("p/node_modules/esbuild")).unwrap();
    npm.install_files("node_modules/other", "other", "1.0.0", &other);
    rig.write(&[("node_modules/other/bin/esbuild", "native")]);
    assert_eq!(counts(&npm.found()), [1, 1, 0, 0]);
}

/// What is as npm's cache has it from the public registry keeps its name, whatever the settings say now; what the cache cannot confirm does not.
#[test]
fn what_the_cache_has_of_the_public_registry_is_named_under_another_one_too() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &index(), true);
    npm.write_lock();
    let member = || {
        let (members, _) = rig.composed(&rig.at("p"), &[]);
        let own = |m: &&String| m.contains("node_modules/a");
        members.list.iter().find(own).unwrap().clone()
    };
    let is_named = |member: &str| member.starts_with("ref:pkg:npm/a@1.0.0;");
    assert!(is_named(&member()));
    rig.write(&[(".npmrc", "registry=https://x\n")]);
    assert!(is_named(&member()), "{}", member());
    // The index still says that the public registry gave it.
    std::fs::remove_dir_all(rig.at("npm/_cacache/content-v2")).unwrap();
    assert!(member().contains(";kind=unconfirmed;"), "{}", member());
    std::fs::remove_file(rig.at("p/.npmrc")).unwrap();
    assert!(member().contains(";kind=claimed;"), "{}", member());
}

/// Class: the name of a private package told to the public registry.
#[test]
fn a_project_that_sends_npm_elsewhere_has_no_package_taken_for_the_public_registrys() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &index(), false);
    npm.write_lock();
    let claimed = || {
        let (members, _) = rig.composed(&rig.at("p"), &[]);
        members.list.iter().any(|m| m.contains(";kind=claimed;"))
    };
    assert!(claimed());
    // Each was tried with npm 11.20.0: it goes to the other one, or may.
    for text in [
        "registry=https://x",
        "registry;x=https://x",
        "registry#x=https://x",
        "registry ; x=https://x",
        "\u{2028}registry\u{3000}=https://x",
        "registry[]=https://x",
        "registry[];x=https://x",
        "\"registry\"=https://x",
        "'registry'=https://x",
        "'\"registry\"'=https://x",
        "\"registry[]\"=https://x",
        "'[\"registry\"]'=https://x",
        "'[ [\"registry\"] ]'=https://x",
        "\"regi\\u0073try\"=https://x",
        "${X}=https://x",
        "regis${X?}try=https://x",
        "registry=${X}",
        "registry",
        "registry;x",
        "registry=",
        // A sign in the value makes another address of it.
        "registry=https://registry.npm[]js.org/",
        "registry=https://registry.npm js.org/",
        "userconfig;x=./x",
        "globalconfig#x=./x",
        "prefix=./x",
        "prefix;x=./x",
        // npm does not go by these. They are near enough to be in doubt.
        "[x]\nregistry=https://x",
        "[registry]\nx=https://x",
        "regis\\try=https://x",
    ] {
        rig.write(&[(".npmrc", text)]);
        assert!(!claimed(), "{text:?}");
    }
    // Nor when they cannot be read.
    rig.write(&[(".npmrc", &"x".repeat(MAX_MANIFEST as usize + 1))]);
    assert!(!claimed());
    for text in [
        "",
        "# registry=https://x",
        "  ; registry=${X}",
        "x;registry=https://x",
        "=registry=https://x",
        "registry=https://registry.npmjs.org/",
        "\"registry\" = 'https://registry.npmjs.org'",
        "registry;x=https://registry.npmjs.org/",
        // npm asks the public one for what the lockfile has at its address, whatever is set for the scope.
        "@s:registry=https://x",
        "//x/:_authToken=${X}",
    ] {
        rig.write(&[(".npmrc", text)]);
        assert!(claimed(), "{text:?}");
    }
}

/// The same when a mask took the settings away.
#[test]
fn a_project_whose_settings_were_masked_has_no_package_taken_for_the_public_registrys() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &index(), false);
    npm.write_lock();
    rig.write(&[(".npmrc", "save-exact=true")]);
    let claimed = |masks: &[&str]| {
        let (members, _) = rig.composed(&rig.at("p"), masks);
        members.list.iter().any(|m| m.contains(";kind=claimed;"))
    };
    assert!(claimed(&[]));
    assert!(!claimed(&[".npmrc"]));
}

/// Class: a package nobody touched told as altered, by what made it of the archive. pnpm keeps the name of a `.gitignore`, and npm does not.
#[test]
fn a_package_pnpm_installed_is_as_the_archive_that_npms_cache_has_of_it() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new(&[("x", "1")]);
    let npm = Npm::new(&rig);
    let manifest = r#"{"name":"a","version":"1.0.0","bin":"run"}"#;
    let file = tar::EntryType::Regular;
    let bytes = archive(&[
        ("package/package.json", file, 0o644, manifest.as_bytes()),
        ("package/.gitignore", file, 0o644, b"x"),
        ("package/run", file, 0o644, b"#!/usr/bin/env node\r\n"),
    ]);
    npm.cache("https://elsewhere.example/a", &bytes);
    let at = "node_modules/.pnpm/a@1.0.0/node_modules/a";
    let of = integrity(&bytes);
    let lock = pnpm_lock(&[("a@1.0.0", &of)]);
    rig.write(&[
        ("pnpm-lock.yaml", &lock),
        (&format!("{at}/package.json"), manifest),
        (&format!("{at}/.gitignore"), "x"),
        (&format!("{at}/run"), "#!/usr/bin/env node\r\n"),
    ]);
    let member = || {
        let (members, _) = rig.composed(&rig.at("p"), &[]);
        let own = members.list.into_iter().find(|m| m.contains(at));
        own.unwrap().split_once('#').unwrap().1.to_owned()
    };
    let want = |kind: &str| format!("{at};kind={kind};manager=npm;claims=a@1.0.0");
    let lock = ";lock=pnpm-lock.yaml";
    assert_eq!(member(), want("unasked") + lock);
    // The command as pnpm makes one of it.
    rig.write(&[(&format!("{at}/run"), "#!/usr/bin/env node\n")]);
    let run = rig.at("p").join(at).join("run");
    std::fs::set_permissions(run, PermissionsExt::from_mode(0o755)).unwrap();
    assert_eq!(member(), want("unasked") + lock);
    let registries = "registries:\n  default: https://registry.npmjs.org/\n";
    rig.write(&[("node_modules/.modules.yaml", registries)]);
    assert_eq!(member(), want("intact") + lock);
    // One difference from what pnpm makes, and three from what npm does.
    rig.write(&[(&format!("{at}/.gitignore"), "evil")]);
    let found = of_npm(rig.composed(&rig.at("p"), &[]).1);
    assert_eq!(found.altered_list.unwrap()[0].count, 1);
    assert_eq!(member(), want("altered"));
    std::fs::remove_dir_all(rig.at("npm")).unwrap();
    assert_eq!(member(), want("claimed") + lock);
}

/// The hash in the lockfile says which archive it is, and an address says only who can be asked.
#[test]
fn a_lockfile_names_a_package_without_an_address_too() {
    let rig = Rig::new(&[("x", "1")]);
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &index(), true);
    let mut entry = npm.lock.borrow()["node_modules/a"].clone();
    entry.as_object_mut().unwrap().remove("resolved");
    npm.locked("node_modules/a", entry);
    npm.write_lock();
    let (members, _) = rig.composed(&rig.at("p"), &[]);
    let own = members.list.iter().find(|m| m.contains("node_modules/a"));
    let end = "#node_modules/a;kind=unasked;manager=npm;claims=a@1.0.0;lock=package-lock.json";
    assert!(own.unwrap().ends_with(end), "{own:?}");
}

/// Class: a package in the place of another one that the lockfile names too. pnpm's lockfile has no folders, and the manifest is the project's to
/// write: the name of the folder in pnpm's store says which one belongs there.
#[test]
fn pnpms_lockfile_names_a_package_only_in_the_folder_pnpm_keeps_it_in() {
    let rig = Rig::new(&[("x", "1")]);
    let npm = Npm::new(&rig);
    let manifest = |name: &str| format!(r#"{{"name":"{name}","version":"2.0.0"}}"#);
    let file = tar::EntryType::Regular;
    let mut all = Vec::new();
    for name in ["a", "@s/a"] {
        let manifest = manifest(name);
        let bytes = archive(&[("package/package.json", file, 0o644, manifest.as_bytes())]);
        npm.cache(&format!("https://elsewhere.example/{name}"), &bytes);
        let of = integrity(&bytes);
        for version in ["1.0.0", "2.0.0"] {
            all.push((format!("{name}@{version}"), of.clone()));
        }
    }
    let all: Vec<_> = all.iter().map(|(name, of)| (&name[..], &of[..])).collect();
    rig.write(&[("pnpm-lock.yaml", &pnpm_lock(&all))]);
    let is_named = |folder: &str, name: &str| {
        rig.write(&[(&format!("{folder}/package.json"), &manifest(name))]);
        let (members, _) = rig.composed(&rig.at("p"), &[]);
        let all = members.list.join("\n");
        let is = all.contains(";lock=pnpm-lock.yaml");
        assert_eq!(
            is,
            all.contains(&format!("#{folder};kind=unasked;")),
            "{all}"
        );
        std::fs::remove_dir_all(rig.at("p/node_modules")).unwrap();
        is
    };
    for (step, name, want) in [
        ("a@2.0.0", "a", true),
        ("a@2.0.0_b@1.0.0", "a", true),
        ("@s+a@2.0.0", "@s/a", true),
        // The files of 2.0.0 where 1.0.0 belongs.
        ("a@1.0.0", "a", false),
        ("a@1.0.0_a@2.0.0", "a", false),
        ("a@2.0.0-rc", "a", false),
        ("a@2.0.01", "a", false),
        ("b@2.0.0", "a", false),
        ("a@2.0.0", "@s/a", false),
        ("@s/a@2.0.0", "@s/a", false),
        ("node_modules", "a", false),
    ] {
        let folder = format!("node_modules/.pnpm/{step}/node_modules/{name}");
        assert_eq!(is_named(&folder, name), want, "{folder}");
    }
    // Under another name than its own, and where no folder says the version.
    for (folder, name) in [
        ("node_modules/.pnpm/a@2.0.0/node_modules/b", "a"),
        ("node_modules/a", "a"),
        (
            "node_modules/a/node_modules/.pnpm/a@2.0.0/node_modules/a",
            "a",
        ),
    ] {
        assert!(!is_named(folder, name), "{folder}");
    }
}
