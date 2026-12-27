// SPDX-License-Identifier: Apache-2.0
//! What the engine does with what an adapter says, a hostile one's too.

use std::fmt::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::compare::Compared;
use super::npm::NPM;
use super::npm::tests::archive;
use super::*;
use crate::compose::tests::{Rig, git};
use crate::repo::{hex, id_of};
use crate::stage::Stage as Held;
use crate::stage::tree::object;

mod battery;
mod cargos;
mod commits;
mod crates;
mod npms;

type Says<T> = Box<dyn Fn() -> T + Send + Sync>;

/// An adapter that says what a test has it say.
pub(crate) struct Made {
    name: &'static str,
    tops: Vec<&'static str>,
    packages: Vec<&'static str>,
    nested: Option<&'static str>,
    beside: Says<Beside>,
    ask: Says<Result<Package, NotAsked>>,
    /// The path of a file that is in no archive, which it says the tool adds.
    adds: Option<&'static str>,
    /// What it says the tool can make besides, of what it makes first.
    second: Option<&'static (dyn Fn(Layout) -> Layout + Sync)>,
    reference: Says<Option<Reference>>,
    from_host: bool,
    lock: Says<Option<Lock>>,
    pub(crate) host: Option<&'static dyn Host>,
    pub(crate) swap: Option<&'static Swap>,
}

impl Made {
    pub(crate) fn new(
        name: &'static str,
        tops: &[&'static str],
        packages: &[&'static str],
    ) -> Made {
        Made {
            name,
            tops: tops.to_vec(),
            packages: packages.to_vec(),
            nested: None,
            beside: Box::new(Beside::default),
            ask: Box::new(|| Err(NotAsked::NoEvidence)),
            adds: None,
            second: None,
            reference: Box::new(|| None),
            from_host: true,
            lock: Box::new(|| None),
            host: None,
            swap: None,
        }
    }
}

fn package() -> Package {
    Package {
        name: "a".to_owned(),
        version: "1.0.0".to_owned(),
    }
}

impl Adapter for Made {
    fn name(&self) -> &'static str {
        self.name
    }
    fn manifest(&self) -> &'static str {
        "Made.toml"
    }
    fn caches(&self) -> Vec<Option<PathBuf>> {
        Vec::new()
    }
    fn is_package(&self, package: &Package) -> bool {
        package.name.starts_with('a')
    }
    fn tops(&self, _: &Look) -> Vec<String> {
        self.tops.iter().map(|top| (*top).to_owned()).collect()
    }
    fn project<'a>(&'a self, _: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete> {
        Ok(Box::new(self))
    }
    fn wants(&self) -> Wants {
        Wants {
            sha256: true,
            ..Wants::default()
        }
    }
    /// Without the files named `left`, wherever they are, and with a list of the hashes.
    fn layouts<'a>(&'a self, archive: &'a Archive) -> Layouts<'a> {
        let mut files = archive.files().clone();
        files.retain(|path, _| split(path).1 != "left");
        let mut sums = format!("{:?}\n", archive.hash());
        for (path, file) in &files {
            writeln!(sums, "{path} {:?}", file.sha256().unwrap()).unwrap();
        }
        let sums = archive::File::made(sums.as_bytes()).unwrap();
        files.insert("sums".to_owned(), sums);
        if let Some(path) = self.adds {
            files.insert(path.to_owned(), archive::File::made(b"x").unwrap());
        }
        let first = Layout(files);
        let second = self.second.map(|of| (of, first.clone())).into_iter();
        Box::new(std::iter::once(first).chain(second.map(|(of, first)| of(first))))
    }
    /// Also what is no regular file, so that it is not for its name that it does not count.
    fn lockfile(&self, name: &str) -> Option<&'static str> {
        let all = ["lock", "link", "src-"];
        all.into_iter().find(|one| folded(name) == *one)
    }
    fn swap(&self) -> Option<&'static Swap> {
        self.swap
    }
    fn host(&self) -> Option<&dyn Host> {
        self.host
    }
}

impl Project for &Made {
    fn packages(&self) -> Vec<String> {
        self.packages.iter().map(|one| (*one).to_owned()).collect()
    }
    fn holds(&self, _: &str) -> bool {
        true
    }
    fn nested(&self) -> Option<&'static str> {
        self.nested
    }
    fn beside(&self, _: &BTreeSet<String>, _: &dyn Fn() -> bool) -> Result<Beside, Incomplete> {
        Ok((self.beside)())
    }
    fn claim(&self, _: &str) -> Claim {
        Claim {
            declared: Some(package()),
            lockfile: None,
            ask: (self.ask)(),
            ask_as_reference: None,
            at_host: false,
            doubts: Vec::new(),
            reference: (self.reference)(),
            from_host: self.from_host,
            lock: (self.lock)(),
        }
    }
}

/// What is found in the project of `rig` by `all`, each with one cache.
fn found(rig: &Rig, all: Vec<Made>) -> Vec<Found> {
    let all = all.into_iter().map(|one| {
        let one: &'static dyn Adapter = Box::leak(Box::new(one));
        (one, vec![Some(rig.at("cache"))])
    });
    found_by(rig, &Managers::new(all))
}

fn found_by(rig: &Rig, managers: &Managers) -> Vec<Found> {
    let none = BTreeMap::new();
    let stage = Held::create(&rig.at("w"), "r", Some(&rig.at("p")), &none, None).unwrap();
    let contents = stage.hash(managers, &|| false);
    assert_eq!(contents.gap, None);
    contents.packages.clone()
}

fn names(found: &Found) -> Vec<&str> {
    found.packages.keys().map(String::as_str).collect()
}

/// Class: an address that leads elsewhere, or says more to who asks than where.
#[test]
fn an_address_is_a_plain_host_and_a_plain_path_or_none() {
    let url = |host: &str, path: &str| {
        let (host, path) = (host.to_owned(), path.to_owned());
        Address { host, path }.url()
    };
    let good = url("a-b.example.org", "/@s%2fa/1.0.0%2bb~_").unwrap();
    assert_eq!(good.as_str(), "https://a-b.example.org/@s%2fa/1.0.0%2bb~_");
    for host in [
        "",
        "localhost",
        "a.org:80",
        "u@a.org",
        "a.org/x",
        "A.org",
        "a..org",
        ".a.org",
        "a.org.",
        "-a.org",
        "127.0.0.1",
        "[::1]",
        "a.org\"",
        "a.org\n",
        "a.org\\",
        "é.org",
        "a.org#",
        "a.org?",
    ] {
        assert_eq!(url(host, "/x"), None, "{host:?}");
    }
    for path in [
        "",
        "x",
        "//x",
        "/x/",
        "/../x",
        "/x/..",
        "/./x",
        "/%2e%2E/x",
        "/x?y",
        "/x#y",
        "/x y",
        "/x\"y",
        "/x\ny",
        "/x\\y",
        "/x%2",
        "/x%zz",
        "/é",
        "/{a,b}",
        "/[1-9]",
    ] {
        assert_eq!(url("a.org", path), None, "{path:?}");
    }
    assert_eq!(url("a.org", &format!("/{}", "x".repeat(5000))), None);
}

/// Class: a place that is not in the cache it is said to be in.
#[test]
fn a_place_is_below_its_cache_or_not_opened() {
    let rig = Rig::bare();
    let write = |path: &str| {
        std::fs::create_dir_all(rig.at(path).parent().unwrap()).unwrap();
        std::fs::write(rig.at(path), "x").unwrap();
    };
    write("cache/a/b");
    write("out");
    std::os::unix::fs::symlink(rig.at("out"), rig.at("cache/link")).unwrap();
    let caches = [None, Some(rig.at("cache"))];
    let files = Files(&caches);
    assert_eq!(files.read(1, "a/b", 1).as_deref(), Some(&b"x"[..]));
    assert_eq!(files.read(1, "a/b", 0), None);
    let out = rig.at("out");
    for bad in [
        "",
        ".",
        "..",
        "../out",
        "a/../../out",
        "a//b",
        "/a/b",
        "./a/b",
        "a/b/",
        "a\0b",
        "a",
        "link",
        out.to_str().unwrap(),
    ] {
        assert_eq!(files.read(1, bad, 9), None, "{bad:?}");
        assert!(files.reader(1, bad, 9).is_none(), "{bad:?}");
    }
    assert_eq!(
        (files.read(0, "a/b", 9), files.read(2, "a/b", 9)),
        (None, None)
    );
}

/// Class: a folder taken for a package where none can be.
#[test]
fn a_folder_that_is_not_the_adapters_is_no_package() {
    let rig = Rig::bare();
    rig.write(&[
        ("top/a/x", "1"),
        ("top/a/in/b/x", "1"),
        ("top/a/own/c/x", "1"),
        ("top/file", "1"),
        ("src/d/x", "1"),
        ("other/e/x", "1"),
        ("other/top/f/x", "1"),
        (".git/top/g/x", "1"),
    ]);
    let all = [
        "",
        ".",
        "..",
        "/",
        "top",
        "top/",
        "top//a",
        "top/../src/d",
        "../p/top/a",
        "/top/a",
        "top/a",
        "top/a",
        "top/a/in",
        "top/a/in/b",
        "top/a/own/c",
        "top/file",
        "top/none",
        "src/d",
        "other/e",
        "other/top/f",
        ".git/top/g",
    ];
    let tops = [
        "",
        "..",
        "/",
        "top/",
        "none",
        "top/file",
        "top/a",
        ".git/top",
        "other/top",
        "top",
    ];
    let nested = Made {
        nested: Some("in"),
        ..Made::new("one", &tops, &all)
    };
    let both = found(&rig, vec![nested, Made::new("two", &["other"], &all)]);
    // A folder of one can be in a folder of the other, and what both take for a package there is the first's.
    assert_eq!(names(&both[0]), ["other/top/f", "top/a", "top/a/in/b"]);
    assert_eq!(names(&both[1]), ["other/e"]);
    let held: BTreeSet<_> = both[0].holds.iter().map(String::as_str).collect();
    assert_eq!(
        held,
        BTreeSet::from(["other/top", "top", "top/a/in", "top/a/own", "top/a/own/c"])
    );
}

/// Class: a file of the project that goes without a member, as a tool's own work.
#[test]
fn what_is_beside_the_packages_is_so_only_where_they_are() {
    let rig = Rig::bare();
    rig.write(&[
        ("top/a/x", "1"),
        ("top/list", "1"),
        ("src/x", "1"),
        ("other/list", "1"),
    ]);
    for path in ["top/link", "top/a/link", "src/link"] {
        std::os::unix::fs::symlink("x", rig.at("p").join(path)).unwrap();
    }
    let say = || {
        let all = [
            "top/list",
            "top/link",
            "top/a/x",
            "top/a",
            "top",
            "src/x",
            "other/list",
            "none",
            "../p/top/list",
        ];
        let link = |path: &&str| PackageLinked {
            path: (*path).to_owned(),
            target: "x".to_owned(),
        };
        Beside {
            loose: ["src/x", "other/list", "none"].map(str::to_owned).to_vec(),
            linked: ["top/link", "top/list", "top/a/link", "src/link"]
                .iter()
                .map(link)
                .collect(),
            placed: all.map(str::to_owned).into(),
        }
    };
    let one = Made {
        beside: Box::new(say),
        ..Made::new("one", &["top"], &["top/a"])
    };
    let all = found(&rig, vec![one, Made::new("two", &["other"], &[])]);
    assert_eq!(
        all[0].placed,
        HashSet::from(["top/list", "top/link"].map(str::to_owned))
    );
    // Only the packages of the other manager are hidden, and it has none here.
    assert_eq!(all[0].loose, ["src/x", "other/list"]);
    let linked: Vec<_> = all[0].linked.iter().map(|link| &link.path[..]).collect();
    assert_eq!(linked, ["top/link"]);
}

/// Class: a package that another's adapter speaks for.
#[test]
fn a_package_is_of_the_outermost_folder_that_holds_it() {
    let rig = Rig::bare();
    rig.write(&[
        ("vendor/c/node_modules/n/package.json", "{}"),
        ("node_modules/n/vendor/c/x", "1"),
    ]);
    let tops = ["vendor", "node_modules/n/vendor", "node_modules"];
    let packages = ["vendor/c", "node_modules/n/vendor/c", "node_modules/n"];
    let made = |tops: &[&'static str]| -> (&'static dyn Adapter, _) {
        (
            Box::leak(Box::new(Made::new("made", tops, &packages))),
            vec![],
        )
    };
    let npm = || -> (&'static dyn Adapter, _) { (&NPM, vec![]) };
    let all = found_by(&rig, &Managers::new([npm(), made(&tops)]));
    assert_eq!(names(&all[0]), ["node_modules/n"]);
    assert_eq!(names(&all[1]), ["vendor/c"]);
    // One that both name is the first's.
    let all = found_by(&rig, &Managers::new([made(&tops), npm()]));
    assert_eq!(names(&all[0]), ["node_modules/n", "vendor/c"]);
    assert!(names(&all[1]).is_empty() && all[1].loose.is_empty());
}

/// A package that is a folder of a commit, and what is not that commit's.
#[test]
fn a_commit_is_hashed_again_and_its_tree_is_the_package() {
    let rig = Rig::new(&[("x", "1"), ("lib/y", "2")]);
    let head = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    let name = id_of(&head).unwrap();
    let kept = rig.at("p/.git/objects").join(&head[..2]).join(&head[2..]);
    std::fs::create_dir_all(rig.at("cache")).unwrap();
    let keep =
        |from: &Path| std::fs::write(rig.at("cache/commit"), std::fs::read(from).unwrap()).unwrap();
    keep(&kept);
    std::fs::remove_dir_all(rig.at("p/.git")).unwrap();
    rig.write(&[("top/a/x", "1"), ("top/a/lib/y", "2")]);
    let judge_as = |package: Package| {
        let made = Made {
            reference: Box::new(move || {
                Some(Reference::Commit {
                    package: package.clone(),
                    object: Place::Cache(0, "commit".to_owned()),
                    name,
                })
            }),
            ..Made::new("made", &["top"], &["top/a"])
        };
        found(&rig, vec![made])
            .remove(0)
            .packages
            .remove("top/a")
            .unwrap()
    };
    let judge = || judge_as(package());
    assert_eq!(judge().standing.is(), Compared::Intact);
    let other = Package {
        name: "not a".to_owned(),
        ..package()
    };
    assert_eq!(judge_as(other).standing.is(), Compared::Unconfirmed);
    let differs = |what: &str| {
        let one = judge();
        assert_eq!(one.standing.is(), Compared::Altered, "{what}");
        let altered = one.altered.unwrap();
        let paths: Vec<_> = altered.differences.iter().map(|d| &d.path[..]).collect();
        assert_eq!((altered.count, paths), (1, vec!["."]), "{what}");
        assert_eq!(altered.integrity, format!("git:{}", hex(&name)));
    };
    std::fs::create_dir(rig.at("p/top/a/empty")).unwrap();
    differs("an empty folder");
    std::fs::remove_dir(rig.at("p/top/a/empty")).unwrap();
    rig.write(&[("top/a/more", "1")]);
    differs("a file more");
    std::fs::remove_file(rig.at("p/top/a/more")).unwrap();
    rig.write(&[("top/a/x", "evil")]);
    differs("another file");
    // The commit of what is there, under the name of the one it was to be.
    let tree = object("tree", b"").unwrap();
    for (kind, content) in [
        ("commit", format!("tree {}\n", hex(&tree))),
        ("tree", String::new()),
    ] {
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(
            &mut zlib,
            format!("{kind} {}\0{content}", content.len()).as_bytes(),
        )
        .unwrap();
        std::fs::write(rig.at("cache/commit"), zlib.finish().unwrap()).unwrap();
        assert_eq!(judge().standing.is(), Compared::Unconfirmed, "{kind}");
    }
    std::fs::remove_file(rig.at("cache/commit")).unwrap();
    assert_eq!(judge().standing.is(), Compared::Unconfirmed);
}

/// A commit can have a file that is let through wherever it is, and then the package has it as it was published.
#[test]
fn a_file_that_is_let_through_is_the_commits_or_none() {
    let finder = super::npm::tests::FINDER;
    for tracked in [true, false] {
        let rig = Rig::new(&[("x", "1")]);
        if tracked {
            rig.write(&[("only/.DS_Store", finder)]);
            rig.commit();
        }
        let head = git(&rig.at("p"), &["rev-parse", "HEAD"]);
        let name = id_of(&head).unwrap();
        let kept = rig.at("p/.git/objects").join(&head[..2]).join(&head[2..]);
        std::fs::create_dir_all(rig.at("cache")).unwrap();
        std::fs::copy(kept, rig.at("cache/commit")).unwrap();
        std::fs::remove_dir_all(rig.at("p/.git")).unwrap();
        let judge = || {
            let made = Made {
                reference: Box::new(move || {
                    Some(Reference::Commit {
                        package: package(),
                        object: Place::Cache(0, "commit".to_owned()),
                        name,
                    })
                }),
                ..Made::new("made", &["top"], &["top/a"])
            };
            let mut one = found(&rig, vec![made]).remove(0).packages;
            one.remove("top/a").unwrap().standing.is()
        };
        rig.write(&[("top/a/x", "1")]);
        if tracked {
            rig.write(&[("top/a/only/.DS_Store", finder)]);
        }
        assert_eq!(judge(), Compared::Intact, "{tracked}");
        rig.write(&[("top/a/.DS_Store", finder)]);
        let want = match tracked {
            // It is let through beside the commit's files, and not beside another that the commit has.
            true => Compared::Altered,
            false => Compared::Intact,
        };
        assert_eq!(judge(), want, "{tracked}, and one more");
    }
}

/// An archive by its SHA-256, of which the tool leaves files out and to which it adds one, in the stage itself.
#[test]
fn an_archive_is_compared_as_the_adapter_says_the_tool_leaves_it() {
    let file = tar::EntryType::Regular;
    let bytes = archive(&[
        ("a-1.0.0/x", file, 0o644, b"1"),
        ("a-1.0.0/lib/left", file, 0o644, b"l"),
        ("a-1.0.0/node_modules/y", file, 0o644, b"2"),
    ]);
    let hash = Hash::Sha256(Sha256::digest(&bytes).into());
    let rig = Rig::bare();
    let sum = |text: &str| -> [u8; 32] { Sha256::digest(text).into() };
    let sums = format!(
        "{hash:?}\nnode_modules/y {:?}\nx {:?}\n",
        sum("2"),
        sum("1")
    );
    rig.write(&[
        ("top/a/x", "1"),
        ("top/a/node_modules/y", "2"),
        ("top/a/sums", &sums),
    ]);
    std::fs::create_dir_all(rig.at("p/kept")).unwrap();
    std::fs::write(rig.at("p/kept/a"), &bytes).unwrap();
    let judge = |at: &'static str, hash: Hash| {
        let made = Made {
            reference: Box::new(move || {
                Some(Reference::Archive {
                    package: package(),
                    at: Place::Stage(at.to_owned()),
                    hash,
                    integrity: "x".to_owned(),
                })
            }),
            ..Made::new("made", &["top"], &["top/a"])
        };
        let one = found(&rig, vec![made])
            .remove(0)
            .packages
            .remove("top/a")
            .unwrap();
        let altered = one.altered.map(|altered| altered.differences);
        let paths = altered.into_iter().flatten().map(|d| d.path);
        (one.standing.is(), paths.collect::<Vec<_>>())
    };
    assert_eq!(judge("kept/a", hash), (Compared::Intact, vec![]));
    let none = (Compared::Unconfirmed, vec![]);
    assert_eq!(judge("kept/a", Hash::Sha256([0; 32])), none);
    assert_eq!(judge("kept/a", Hash::Sha512([0; 64])), none);
    for bad in ["kept/../kept/a", "/kept/a", "kept", "kept/none"] {
        assert_eq!(judge(bad, hash), none, "{bad}");
    }
    rig.write(&[("top/a/lib/left", "l"), ("top/a/sums", "evil")]);
    let differ = vec!["lib/left".to_owned(), "sums".to_owned()];
    assert_eq!(judge("kept/a", hash), (Compared::Altered, differ));
}

/// Class: every layout of an archive held at once, each as large as the archive. One is made when it is looked at, and none after the one that fits.
#[test]
fn a_layout_is_made_when_it_is_looked_at() {
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let second: &(dyn Fn(Layout) -> Layout + Sync) = &|mut first| {
        MADE.fetch_add(1, Ordering::Relaxed);
        let more = archive::File::made(b"x").unwrap();
        first.0.insert("more".to_owned(), more);
        first
    };
    let (rig, reference) = kept();
    let judge = || {
        let made = Made {
            second: Some(second),
            reference: Box::new(move || Some(reference(package()))),
            ..Made::new("made", &["top"], &["top/a"])
        };
        let one = found(&rig, vec![made]).remove(0).packages.remove("top/a");
        let one = one.unwrap();
        let count = one.altered.map_or(0, |altered| altered.count);
        (one.standing.is(), count, MADE.swap(0, Ordering::Relaxed))
    };
    assert_eq!(judge(), (Compared::Intact, 0, 0), "as the first");
    rig.write(&[("top/a/more", "x")]);
    assert_eq!(judge(), (Compared::Intact, 0, 1), "as the second");
    rig.write(&[("top/a/more", "y")]);
    assert_eq!(judge(), (Compared::Altered, 1, 1), "the first is as near");
}

/// A project with the package `top/a` as `Made` leaves it, and the reference of its archive, which is in the stage.
fn kept() -> (Rig, impl Fn(Package) -> Reference + Copy + Send + Sync) {
    let bytes = archive(&[("a/x", tar::EntryType::Regular, 0o644, b"1")]);
    let hash = Hash::Sha256(Sha256::digest(&bytes).into());
    let sum: [u8; 32] = Sha256::digest("1").into();
    let rig = Rig::new(&[("src", "1")]);
    rig.write(&[
        ("top/a/x", "1"),
        ("top/a/sums", &format!("{hash:?}\nx {sum:?}\n")),
    ]);
    std::fs::write(rig.at("p/kept"), &bytes).unwrap();
    let of = move |package| Reference::Archive {
        package,
        at: Place::Stage("kept".to_owned()),
        hash,
        integrity: "i".to_owned(),
    };
    (rig, of)
}

/// Class: a name as long as the project makes it, or that is none, in what an adapter says a package is. One that forgets a bound puts all of
/// it into the list of the run, which has a bound for all its members, or into an address.
#[test]
fn the_engine_bounds_the_name_of_a_package() {
    let rig = Rig::new(&[("x", "1")]);
    let head = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    let name = id_of(&head).unwrap();
    let kept_at = rig.at("p/.git/objects").join(&head[..2]).join(&head[2..]);
    std::fs::create_dir_all(rig.at("cache")).unwrap();
    std::fs::copy(kept_at, rig.at("cache/commit")).unwrap();
    std::fs::remove_dir_all(rig.at("p/.git")).unwrap();
    rig.write(&[("top/a/x", "1")]);
    let by_commit = move |package| Reference::Commit {
        package,
        object: Place::Cache(0, "commit".to_owned()),
        name,
    };
    let (by_archive, reference) = kept();
    let judge = |rig: &Rig, ask, reference: Option<Reference>| {
        let reference = std::sync::Mutex::new(reference);
        let made = Made {
            ask: Box::new(move || Result::clone(&ask)),
            reference: Box::new(move || reference.lock().unwrap().take()),
            ..Made::new("made", &["top"], &["top/a"])
        };
        let one = found(rig, vec![made]).remove(0).packages.remove("top/a");
        one.unwrap()
    };
    let with = |version: &str| Package {
        version: version.to_owned(),
        ..package()
    };
    let longest = with(&"1".repeat(compare::MAX_CLAIM));
    for good in [package(), longest] {
        let none = Err(NotAsked::NoEvidence);
        for (rig, reference) in [
            (&rig, by_commit(good.clone())),
            (&by_archive, reference(good.clone())),
        ] {
            let one = judge(rig, none.clone(), Some(reference));
            assert_eq!(one.standing.is(), Compared::Intact);
        }
        let one = judge(&rig, Ok(good.clone()), None);
        assert_eq!(one.standing.is(), Compared::Claimed);
        assert_eq!(one.package, Some(good));
    }
    let other = |name: String| Package { name, ..package() };
    for bad in [
        with(&"1".repeat(compare::MAX_CLAIM + 1)),
        with(&"1".repeat(10_000)),
        other("b".to_owned()),
    ] {
        let none = Err(NotAsked::NoEvidence);
        let all = [
            judge(&rig, none.clone(), Some(by_commit(bad.clone()))),
            judge(&by_archive, none, Some(reference(bad.clone()))),
            judge(&rig, Ok(bad), None),
        ];
        for (n, one) in all.into_iter().enumerate() {
            assert_eq!(one.standing.is(), Compared::Unconfirmed, "{n}");
            assert_eq!(one.package, Some(package()), "{n}");
        }
    }
}

/// Class: a file that a tool is said to make outside the folder of its package.
#[test]
fn a_layout_with_a_path_that_is_not_plain_confirms_nothing() {
    let (rig, reference) = kept();
    let judge = |adds| {
        let made = Made {
            adds,
            reference: Box::new(move || Some(reference(package()))),
            ..Made::new("made", &["top"], &["top/a"])
        };
        let one = found(&rig, vec![made]).remove(0).packages.remove("top/a");
        one.unwrap().standing.is()
    };
    assert_eq!(judge(None), Compared::Intact);
    assert_eq!(judge(Some("more")), Compared::Altered);
    for bad in ["../x", "/x", "a//b", "./x", "a/../x", "", "a\0b"] {
        assert_eq!(judge(Some(bad)), Compared::Unconfirmed, "{bad:?}");
    }
}

/// Class: the name of a package told to a host that may not be asked about it. That it is as its archive is no leave to ask.
#[test]
fn a_package_that_may_not_be_asked_about_never_has_its_hosts_name() {
    let (rig, reference) = kept();
    let members = |ask: Result<Package, NotAsked>| {
        let made = Made {
            ask: Box::new(move || ask.clone()),
            reference: Box::new(move || Some(reference(package()))),
            ..Made::new("made", &["top"], &["top/a"])
        };
        let made: &'static dyn Adapter = Box::leak(Box::new(made));
        let managers = Managers::new([(made, vec![])]);
        let none = BTreeMap::new();
        let p = rig.at("p");
        let stage = Held::create(&rig.at("w"), "r", Some(&p), &none, None).unwrap();
        stage.hash(&managers, &|| false);
        let list = &stage
            .members(("folder", "x"), Some(&p), &|| false)
            .unwrap()
            .list;
        let found = &stage.provenance().unwrap().packages.unwrap()["made"];
        assert_eq!((found.intact, found.unconfirmed), (1, 0));
        let own = list.iter().find(|m| m.contains("top/a")).unwrap();
        own.replace(
            own.split("swh:1:dir:").nth(1).unwrap().get(..40).unwrap(),
            "HASH",
        )
    };
    assert_eq!(
        members(Ok(package())),
        "ref:pkg:made/a@1.0.0;state=swh:1:dir:HASH;corpus=top/a/Made.toml"
    );
    let unasked =
        "ref:folder:x;state=swh:1:dir:HASH#top/a;kind=unasked;manager=made;claims=a@1.0.0";
    for why in [NotAsked::NoEvidence, NotAsked::Elsewhere, NotAsked::NoName] {
        assert_eq!(members(Err(why)), unasked, "{why:?}");
    }
    // Nor is it when the host may be asked about another.
    let other = Package {
        version: "2.0.0".to_owned(),
        ..package()
    };
    assert_eq!(members(Ok(other)), unasked);
}

/// Class: what one manager calls its own work, told as another's.
#[test]
fn the_links_beside_the_packages_are_those_of_a_manager() {
    let rig = Rig::new(&[("src", "1"), ("deep/y", "1")]);
    for path in ["one/a/x", "two/a/x", "deep/one/a/x"] {
        rig.write(&[(path, "1")]);
        let folder = rig.at("p").join(path);
        let folder = folder.parent().unwrap().parent().unwrap();
        std::os::unix::fs::symlink("a", folder.join("link")).unwrap();
    }
    let made = |name, tops: &[&'static str], packages: &[&'static str], links: &'static [&str]| {
        let beside = move || Beside {
            placed: links.iter().map(|path| (*path).to_owned()).collect(),
            ..Beside::default()
        };
        let made = Made {
            beside: Box::new(beside),
            ..Made::new(name, tops, packages)
        };
        let made: &'static dyn Adapter = Box::leak(Box::new(made));
        (made, vec![])
    };
    let managers = Managers::new([
        made(
            "first",
            &["one", "deep/one"],
            &["one/a", "deep/one/a"],
            &["one/link", "deep/one/link"],
        ),
        made("second", &["two"], &["two/a"], &["two/link"]),
    ]);
    let (none, p) = (BTreeMap::new(), rig.at("p"));
    let stage = Held::create(&rig.at("w"), "r", Some(&p), &none, None).unwrap();
    stage.hash(&managers, &|| false);
    let members = stage.members(("folder", "x"), Some(&p), &|| false).unwrap();
    let links = members.list.iter().filter(|m| m.contains("kind=links"));
    let mut links: Vec<_> = links.map(|m| m.split_once('#').unwrap().1).collect();
    links.sort_unstable();
    assert_eq!(
        links,
        [
            "deep/one;kind=links;manager=first",
            "one;kind=links;manager=first",
            "two;kind=links;manager=second",
        ]
    );
}

/// Class: a lockfile that an adapter says names a package, and that does not govern its folder, is no file, or has the hash of another
/// archive. The proof is the engine's.
#[test]
fn a_lockfile_counts_only_where_it_governs_and_with_the_archives_hash() {
    let (rig, reference) = kept();
    rig.write(&[
        ("lock", "1"),
        ("src-/lock", "1"),
        ("top/lock", "1"),
        ("top/a/lock", "1"),
        ("in/vendor/a/x", "1"),
        ("in/lock", "1"),
        ("both/lock", "1"),
        ("both/in/lock", "1"),
        ("both/in/vendor/a/x", "1"),
    ]);
    std::os::unix::fs::symlink("lock", rig.at("p/link")).unwrap();
    std::fs::remove_file(rig.at("p/top/a/lock")).unwrap();
    let Reference::Archive { hash, .. } = reference(package()) else {
        unreachable!()
    };
    let judge = |path: &str, of: Package, hash, is_kept: bool, at: &'static str| {
        let lock = Lock {
            path: path.to_owned(),
            package: of,
            hash,
        };
        let top = split(at).0;
        let made = Made {
            reference: Box::new(move || is_kept.then(|| reference(package()))),
            lock: Box::new(move || Some(lock.clone())),
            ..Made::new("made", &[Box::leak(top.to_owned().into_boxed_str())], &[at])
        };
        let one = found(&rig, vec![made]).remove(0).packages.remove(at);
        let one = one.unwrap();
        (one.standing.is(), one.lock)
    };
    let named = |path: &str| Some(path.to_owned());
    let (intact, unconfirmed) = (Compared::Intact, Compared::Unconfirmed);
    let at = "top/a";
    assert_eq!(
        judge("lock", package(), hash, true, at),
        (intact, named("lock"))
    );
    for bad in [
        "",
        "none",
        "src-",
        "link",
        "/lock",
        "./lock",
        "top/../lock",
        "top",
        "top/lock",
        "top/a/x",
        "src-/lock",
    ] {
        assert_eq!(
            judge(bad, package(), hash, true, at),
            (intact, None),
            "{bad:?}"
        );
        assert_eq!(
            judge(bad, package(), hash, false, at),
            (unconfirmed, None),
            "{bad:?}"
        );
    }
    let other = Package {
        version: "2.0.0".to_owned(),
        ..package()
    };
    for is_kept in [true, false] {
        let of = |package, hash| judge("lock", package, hash, is_kept, at).1;
        assert_eq!(of(other.clone(), hash), None);
        // With nothing to compare with, it says only that the lockfile names it.
        let another = (!is_kept).then(|| "lock".to_owned());
        assert_eq!(of(package(), Hash::Sha256([0; 32])), another);
    }
    // The nearest one.
    let deep = "both/in/vendor/a";
    let of = |path: &str| judge(path, package(), hash, false, deep).1;
    assert_eq!(of("both/in/lock"), named("both/in/lock"));
    assert_eq!(
        (of("both/lock"), of("lock"), of("in/lock")),
        (None, None, None)
    );
    assert_eq!(
        judge("in/lock", package(), hash, false, "in/vendor/a").1,
        named("in/lock")
    );
    // Another of its kind, in other letters, nearer or beside it.
    rig.write(&[("both/in/vendor/LOCK", "1"), ("near/LOCK/x", "1")]);
    rig.write(&[("near/vendor/a/x", "1")]);
    assert_eq!(of("both/in/lock"), named("both/in/lock"));
    let near = "near/vendor/a";
    assert_eq!(judge("lock", package(), hash, false, near).1, None);
    std::fs::remove_dir_all(rig.at("p/near/LOCK")).unwrap();
    assert_eq!(judge("lock", package(), hash, false, near).1, named("lock"));
    rig.write(&[("near/loc\u{212a}", "1")]);
    assert_eq!(judge("lock", package(), hash, false, near).1, None);
    // An altered one is not what any lockfile asked for.
    rig.write(&[("top/a/more", "1")]);
    assert_eq!(
        judge("lock", package(), hash, true, at),
        (Compared::Altered, None)
    );
}
