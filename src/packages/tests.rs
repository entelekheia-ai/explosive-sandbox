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
use crate::state::PathDifference;

mod battery;
mod cargos;
mod commits;
mod crates;
pub(crate) mod left_out;
mod npms;
pub(crate) mod swifts;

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
    /// Whether it says that its lockfile names commits.
    locks_commits: bool,
    /// What it says that a build does not need.
    unneeded: Vec<&'static str>,
    /// How long it takes to say so of one folder, and of how many it was asked.
    slow: Duration,
    asked: AtomicUsize,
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
            locks_commits: false,
            unneeded: Vec::new(),
            slow: Duration::ZERO,
            asked: AtomicUsize::new(0),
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
    fn tops(&self, _: &Look) -> Result<Vec<String>, Incomplete> {
        Ok(self.tops.iter().map(|top| (*top).to_owned()).collect())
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
    fn locks_commits(&self) -> bool {
        self.locks_commits
    }
    fn swap(&self) -> Option<&'static Swap> {
        self.swap
    }
    fn host(&self) -> Option<&dyn Host> {
        self.host
    }
    fn unneeded(&self) -> Option<&dyn Unneeded> {
        (!self.unneeded.is_empty()).then_some(self)
    }
}

/// The places are right in one of its folders.
impl Unneeded for Made {
    fn top_of(&self, path: &str) -> Option<String> {
        let folder = split(path).0;
        self.tops.contains(&folder).then(|| folder.to_owned())
    }
    /// Each by a glob of its own.
    fn of(&self, _: &Look, _: &str) -> Vec<Mask> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        std::thread::sleep(self.slow);
        let mask = |one: &&'static str| Mask {
            above: String::new(),
            below: one,
            folders: vec![(*one).to_owned()],
        };
        self.unneeded.iter().map(mask).collect()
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

/// The files of `caches`, whose repositories have a minute to be read.
pub(crate) fn files(caches: &[Option<PathBuf>]) -> Files<'_> {
    Files {
        caches,
        repos: repos(),
    }
}

pub(crate) fn repos() -> &'static Repos {
    Box::leak(Box::new(Repos::until(
        Instant::now() + Duration::from_secs(60),
    )))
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
        let query = None;
        Address { host, path, query }.url()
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
    // The one query is a value of its own, and no text of an adapter's is one.
    let with = |host: &str, path: &str| {
        let (host, path) = (host.to_owned(), path.to_owned());
        let query = Some(address::Query::UploadPack);
        Address { host, path, query }.url()
    };
    let own = "/x/info/refs?service=git-upload-pack";
    let good = with("a.org", "/x/info/refs").unwrap();
    assert_eq!(good.as_str(), format!("https://a.org{own}"));
    assert_eq!(url("a.org", own), None);
    for bad in ["", "/", "/x?y", "/x#", "/x/..", own] {
        assert_eq!(with("a.org", bad), None, "{bad:?}");
    }
    assert_eq!(with("a.org:80", "/x"), None);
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
    let files = files(&caches);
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

/// Leaves a bare clone of the project's repository in the cache, and gives the name of its commit. The project is no repository any more.
fn keep_bare(rig: &Rig) -> Id {
    let head = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    std::fs::create_dir_all(rig.at("cache")).unwrap();
    git(&rig.at("cache"), &["clone", "-q", "--bare", "../p", "r"]);
    std::fs::remove_dir_all(rig.at("p")).unwrap();
    std::fs::create_dir(rig.at("p")).unwrap();
    id_of(&head).unwrap()
}

/// An adapter that says that `top/a` is the folder of the commit `name` of the repository at `at` in the cache.
fn by_commit(at: &'static str, name: Id) -> Made {
    Made {
        reference: Box::new(move || {
            Some(Reference::Commit {
                package: package(),
                repository: Place::Cache(0, at.to_owned()),
                name,
            })
        }),
        ..Made::new("made", &["top"], &["top/a"])
    }
}

/// What is found of that package.
fn judge_at(rig: &Rig, at: &'static str, name: Id) -> Installed {
    let mut one = found(rig, vec![by_commit(at, name)]).remove(0).packages;
    one.remove("top/a").unwrap()
}

/// The hash that the list of a run has for that package.
fn listed_at(rig: &Rig, at: &'static str, name: Id) -> Id {
    let made: &'static dyn Adapter = Box::leak(Box::new(by_commit(at, name)));
    let managers = Managers::new([(made, vec![Some(rig.at("cache"))])]);
    let none = BTreeMap::new();
    let stage = Held::create(&rig.at("w"), "r", Some(&rig.at("p")), &none, None).unwrap();
    stage.hash(&managers, &|| false);
    let members = stage.members(("folder", "x"), &|| false).unwrap();
    let own = |one: &&String| one.contains("#top/a;");
    let member = members.list.iter().find(own).unwrap();
    let hash = member.split("swh:1:dir:").nth(1).unwrap();
    id_of(&hash[..40]).unwrap()
}

/// How the package differs, by the path and the kind.
fn differing(one: &Installed) -> Vec<(&str, PathDifference)> {
    let altered = one.altered.as_ref().unwrap();
    assert_eq!(altered.count, altered.differences.len() as u64);
    let each = altered.differences.iter();
    each.map(|one| (&one.path[..], one.kind)).collect()
}

/// A package that is the folder of a commit, from a repository as a clone leaves it and from one that is packed, and each way to be another.
#[test]
fn a_folder_of_a_commit_is_compared_file_by_file() {
    use PathDifference::{Added, Missing, Modified};
    for is_packed in [false, true] {
        let rig = Rig::bare();
        let p = rig.at("p");
        git(&p, &["init", "-q", "-b", "main"]);
        let own = [("lib/y", "2"), ("x", "1"), ("lib/z/w", "x")];
        rig.write(&own);
        std::os::unix::fs::symlink("x", rig.at("p/link")).unwrap();
        rig.commit();
        // So that a pack has deltas.
        rig.write(&[("lib/y", "3")]);
        rig.commit();
        rig.write(&own);
        rig.commit();
        let name = keep_bare(&rig);
        let bare = rig.at("cache/r");
        if is_packed {
            git(&bare, &["repack", "-adq"]);
            assert!(!bare.join("objects").join(&hex(&name)[..2]).exists());
        }
        let a = rig.at("p/top/a");
        let fill = || {
            let _ = std::fs::remove_dir_all(&a);
            rig.write(
                &own.map(|(path, text)| (["top/a/", path].concat(), text))
                    .each_ref()
                    .map(|(path, text)| (&path[..], *text)),
            );
            std::os::unix::fs::symlink("x", a.join("link")).unwrap();
        };
        let judge = || judge_at(&rig, "r", name);
        fill();
        assert_eq!(judge().standing.is(), Compared::Intact);
        type Spoil = fn(&Path);
        let cases: &[(Spoil, &[(&str, PathDifference)])] = &[
            (
                |a| std::fs::create_dir(a.join("empty")).unwrap(),
                &[("empty", Added)],
            ),
            (
                |a| std::fs::write(a.join("lib/more"), "1").unwrap(),
                &[("lib/more", Added)],
            ),
            (
                |a| std::fs::write(a.join("x"), "evil").unwrap(),
                &[("x", Modified)],
            ),
            (
                |a| std::fs::remove_file(a.join("x")).unwrap(),
                &[("x", Missing)],
            ),
            (
                |a| std::fs::remove_dir_all(a.join("lib/z")).unwrap(),
                &[("lib/z/w", Missing)],
            ),
            (
                |a| {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(a.join("x"), PermissionsExt::from_mode(0o755))
                        .unwrap();
                },
                &[("x", Modified)],
            ),
            (
                |a| {
                    std::fs::remove_file(a.join("link")).unwrap();
                    std::fs::write(a.join("link"), "x").unwrap();
                },
                &[("link", Modified)],
            ),
            (
                |a| {
                    std::fs::remove_file(a.join("lib/z/w")).unwrap();
                    std::os::unix::fs::symlink("x", a.join("lib/z/w")).unwrap();
                    std::fs::write(a.join("b"), "1").unwrap();
                },
                &[("b", Added), ("lib/z/w", Modified)],
            ),
        ];
        for (n, (spoil, want)) in cases.iter().enumerate() {
            fill();
            spoil(&a);
            let one = judge();
            assert_eq!(one.standing.is(), Compared::Altered, "{n}");
            assert_eq!(differing(&one), *want, "{n}");
            let altered = one.altered.unwrap();
            assert_eq!(altered.integrity, format!("git:{}", hex(&name)));
        }
    }
}

/// Class: a package that nobody can tell anything of, called altered or as published, for a repository that is another than it says or that cannot be read.
#[test]
fn a_repository_that_cannot_be_read_says_nothing() {
    let new = |args: &[&str]| {
        let rig = Rig::bare();
        git(
            &rig.at("p"),
            &[&["init", "-q", "-b", "main"], args].concat(),
        );
        rig.write(&[("x", "1"), ("lib/y", "2")]);
        rig.commit();
        rig
    };
    let fill = |rig: &Rig, x: &str| rig.write(&[("top/a/x", x), ("top/a/lib/y", "2")]);
    let nothing = |rig: &Rig, at, name, what: &str| {
        for x in ["1", "evil"] {
            fill(rig, x);
            let one = judge_at(rig, at, name);
            assert_eq!(one.standing.is(), Compared::Unconfirmed, "{what}, {x}");
            assert!(one.altered.is_none(), "{what}, {x}");
        }
    };
    let packed = || {
        let rig = new(&[]);
        let name = keep_bare(&rig);
        git(&rig.at("cache/r"), &["repack", "-adq"]);
        let of = |end: &str| -> PathBuf {
            let packs = std::fs::read_dir(rig.at("cache/r/objects/pack")).unwrap();
            let mut all = packs.map(|file| file.unwrap().path());
            all.find(|path| path.extension().unwrap() == end).unwrap()
        };
        let (pack, index) = (of("pack"), of("idx"));
        fill(&rig, "1");
        assert_eq!(judge_at(&rig, "r", name).standing.is(), Compared::Intact);
        (rig, name, pack, index)
    };
    let replace = |path: &Path, bytes: &[u8]| {
        // git leaves them read-only.
        std::fs::remove_file(path).unwrap();
        std::fs::write(path, bytes).unwrap();
    };

    // A link in the place of a pack, of its index, of the repository, and on the way to it.
    for is_index in [false, true] {
        let (rig, name, pack, index) = packed();
        let one = if is_index { index } else { pack };
        std::fs::rename(&one, rig.at("away")).unwrap();
        std::os::unix::fs::symlink(rig.at("away"), &one).unwrap();
        nothing(&rig, "r", name, "a link in the place of a pack");
    }
    let (rig, name, ..) = packed();
    std::os::unix::fs::symlink("r", rig.at("cache/link")).unwrap();
    std::os::unix::fs::symlink(".", rig.at("cache/way")).unwrap();
    for at in ["link", "way/r", "../cache/r", "r/", "/r", "r/.", "none", ""] {
        nothing(&rig, at, name, at);
    }
    std::fs::rename(rig.at("cache/r/objects"), rig.at("objects")).unwrap();
    nothing(&rig, "r", name, "no objects");
    std::os::unix::fs::symlink(rig.at("objects"), rig.at("cache/r/objects")).unwrap();
    nothing(&rig, "r", name, "its objects are a link");
    std::fs::remove_file(rig.at("cache/r/objects")).unwrap();
    // Another store that has them, by a file that git follows.
    std::fs::create_dir_all(rig.at("cache/r/objects/info")).unwrap();
    let store = rig.at("objects");
    std::fs::write(
        rig.at("cache/r/objects/info/alternates"),
        store.to_str().unwrap(),
    )
    .unwrap();
    git(&rig.at("cache/r"), &["cat-file", "-e", &hex(&name)]);
    nothing(&rig, "r", name, "alternates");

    // Broken in every way that a cut or another byte gives.
    for is_index in [false, true] {
        let (rig, name, pack, index) = packed();
        let one = if is_index { index } else { pack };
        let whole = std::fs::read(&one).unwrap();
        for cut in [0, 1, 7, 8, 12, 40, 1031, 1032, 1040, whole.len() / 2] {
            // What is before the cut in a pack can be all that is asked for, and has its hash.
            if cut < if is_index { whole.len() } else { 41 } {
                replace(&one, &whole[..cut]);
                nothing(&rig, "r", name, &format!("cut at {cut}, {is_index}"));
            }
        }
        replace(&one, &vec![0xff; whole.len()]);
        nothing(&rig, "r", name, "all ones");
        if is_index {
            // Counts and offsets that lead out of the files.
            for from in [8, 1032] {
                let mut bytes = whole.clone();
                bytes[from..].fill(0xff);
                replace(&one, &bytes);
                nothing(&rig, "r", name, "offsets");
            }
        }
    }

    // The commit is there and a tree is not: the folder can be right but for a submodule, and nobody can tell.
    let rig = new(&[]);
    let below = git(&rig.at("p"), &["rev-parse", "HEAD:lib"]);
    let top = git(&rig.at("p"), &["rev-parse", "HEAD^{tree}"]);
    let name = keep_bare(&rig);
    let object = |id: &str| rig.at("cache/r/objects").join(&id[..2]).join(&id[2..]);
    let commit = std::fs::read(object(&hex(&name))).unwrap();
    for id in [below, top] {
        std::fs::remove_file(object(&id)).unwrap();
        // The hash of the folder is enough for one that is the commit's.
        fill(&rig, "1");
        assert_eq!(judge_at(&rig, "r", name).standing.is(), Compared::Intact);
        fill(&rig, "evil");
        assert_eq!(
            judge_at(&rig, "r", name).standing.is(),
            Compared::Unconfirmed
        );
    }
    // Another commit under the name of the one it was to be.
    let other = hex(&name).replace(|c| c != '0', "1");
    std::fs::create_dir_all(object(&other).parent().unwrap()).unwrap();
    std::fs::write(object(&other), commit).unwrap();
    nothing(&rig, "r", id_of(&other).unwrap(), "another commit");

    // Forms that are not read. In the second all its objects could be.
    let rig = new(&["--object-format=sha256"]);
    let head = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    std::fs::create_dir(rig.at("cache")).unwrap();
    git(&rig.at("cache"), &["clone", "-q", "--bare", "../p", "r"]);
    let short = id_of(&head[..40]).unwrap();
    nothing(&rig, "r", short, "SHA-256");
    git(&rig.at("cache/r"), &["repack", "-adq"]);
    nothing(&rig, "r", short, "SHA-256, packed");
    let rig = new(&["--ref-format=reftable"]);
    let head = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    std::fs::create_dir(rig.at("cache")).unwrap();
    std::fs::rename(rig.at("p/.git"), rig.at("cache/r")).unwrap();
    let name = id_of(&head).unwrap();
    nothing(&rig, "r", name, "reftables");
    std::fs::remove_dir_all(rig.at("cache/r/reftable")).unwrap();
    fill(&rig, "1");
    assert_eq!(judge_at(&rig, "r", name).standing.is(), Compared::Intact);
}

/// Class: a setting of a repository that is obeyed. git would run the first of these as it reads.
#[test]
fn nothing_that_a_repository_of_a_cache_configures_is_run_or_obeyed() {
    let rig = Rig::new(&[("x", "1")]);
    let name = keep_bare(&rig);
    let ran = rig.at("ran");
    let config = format!(
        "[core]\n\tbare = false\n\trepositoryformatversion = 99\n\tfsmonitor = touch {0}\n\tworktree = /\n[include]\n\tpath = {0}\n",
        ran.display()
    );
    std::fs::write(rig.at("cache/r/config"), config).unwrap();
    rig.write(&[("top/a/x", "1")]);
    assert_eq!(judge_at(&rig, "r", name).standing.is(), Compared::Intact);
    assert!(!ran.exists());
}

/// Class: more read or held than there may be of the trees of one commit.
#[test]
fn a_commit_over_the_bounds_says_nothing() {
    let rig = Rig::new(&[("x", "1")]);
    rig.write(&[("top/a/x", "1")]);
    let at = rig.at("cache/r/objects");
    let keep = |kind: &str, content: &[u8]| -> Id {
        let id = object(kind, content).unwrap();
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        let head = format!("{kind} {}\0", content.len());
        std::io::Write::write_all(&mut zlib, &[head.as_bytes(), content].concat()).unwrap();
        let to = at.join(&hex(&id)[..2]);
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join(&hex(&id)[2..]), zlib.finish().unwrap()).unwrap();
        id
    };
    let commit = |tree: Id| keep("commit", format!("tree {}\n\nx\n", hex(&tree)).as_bytes());
    let entry =
        |mode: &str, name: &str, id: Id| [format!("{mode} {name}\0").as_bytes(), &id].concat();
    let nested = |depth: usize, name: &str| {
        let blob = object("blob", b"1").unwrap();
        let mut tree = keep("tree", &entry("100644", "x", blob));
        for _ in 1..depth {
            tree = keep("tree", &entry("40000", name, tree));
        }
        commit(tree)
    };
    let is = |name: Id| judge_at(&rig, "r", name).standing.is();
    let blob = object("blob", b"1").unwrap();
    // In two folders: a tree has a bound in bytes too.
    let files = |count: usize| -> Id {
        let half = |all: std::ops::Range<usize>| {
            let each = all.map(|n| entry("100644", &format!("{n:06}"), blob));
            keep("tree", &each.collect::<Vec<_>>().concat())
        };
        let (a, b) = (half(0..count / 2), half(count / 2..count));
        commit(keep(
            "tree",
            &[entry("40000", "a", a), entry("40000", "b", b)].concat(),
        ))
    };
    assert_eq!(is(nested(64, "d")), Compared::Altered);
    assert_eq!(is(nested(65, "d")), Compared::Unconfirmed, "depth");
    assert_eq!(is(nested(2, &"d".repeat(4094))), Compared::Altered);
    assert_eq!(
        is(nested(2, &"d".repeat(4095))),
        Compared::Unconfirmed,
        "path"
    );
    let one = judge_at(&rig, "r", files(99_998));
    let altered = one.altered.unwrap();
    // One more and all of them missing, of which the first are told.
    assert_eq!((altered.count, altered.differences.len()), (99_999, 50));
    assert_eq!(altered.differences[49].path, "a/000049");
    assert_eq!(is(files(99_999)), Compared::Unconfirmed, "entries");
    // A name that is no text can be in no stage, and is none that can be told.
    let bad = [&b"100644 \xff\0"[..], &blob].concat();
    assert_eq!(is(commit(keep("tree", &bad))), Compared::Unconfirmed);
    // A commit over the bound of an object.
    let long = format!(
        "tree {}\n\n{}",
        hex(&keep("tree", b"")),
        "x".repeat(2 << 20)
    );
    assert_eq!(is(keep("commit", long.as_bytes())), Compared::Unconfirmed);
    let long = &long[..2 << 20];
    assert_eq!(is(keep("commit", long.as_bytes())), Compared::Altered);
}

/// Class: files that nothing vouches for, called the commit's, or the package called altered for them: a commit has of a submodule only the name.
#[test]
fn a_package_with_a_submodule_is_neither_as_its_commit_nor_altered() {
    let rig = Rig::new(&[("x", "1")]);
    git(&rig.at("p"), &["clone", "-q", ".", "../other"]);
    git(
        &rig.at("p"),
        &["submodule", "add", "-q", "../other", "deps/sub"],
    );
    rig.commit();
    let of = git(&rig.at("p"), &["rev-parse", "HEAD:deps/sub"]);
    let modules = std::fs::read_to_string(rig.at("p/.gitmodules")).unwrap();
    let name = keep_bare(&rig);
    let fill = || {
        let _ = std::fs::remove_dir_all(rig.at("p/top"));
        rig.write(&[("top/a/x", "1"), ("top/a/.gitmodules", &modules)]);
        std::fs::create_dir_all(rig.at("p/top/a/deps/sub")).unwrap();
    };
    let judge = || judge_at(&rig, "r", name);
    let is_open = |what: &str, kind| {
        let one = judge();
        assert_eq!(one.standing.is(), Compared::Unconfirmed, "{what}");
        assert_eq!(differing(&one), [("deps/sub", kind)], "{what}");
        assert_eq!(one.lock, None);
        let altered = one.altered.unwrap();
        assert!(compare::is_by_submodules(&altered));
        let original = altered.differences[0].original.as_deref();
        assert_eq!(original, Some(&format!("swh:1:rev:{of}")[..]));
    };
    fill();
    is_open("as git leaves it", PathDifference::Modified);
    rig.write(&[("top/a/deps/sub/x", "any"), ("top/a/deps/sub/in/y", "any")]);
    is_open("filled", PathDifference::Modified);
    std::fs::remove_dir_all(rig.at("p/top/a/deps")).unwrap();
    is_open("none", PathDifference::Missing);

    let is_altered = |want: &[(&str, PathDifference)]| {
        let one = judge();
        assert_eq!(one.standing.is(), Compared::Altered);
        assert_eq!(differing(&one), want);
    };
    fill();
    rig.write(&[("top/a/deps/more", "1")]);
    is_altered(&[("deps/more", PathDifference::Added)]);
    // A name that only starts as the submodule's is not in it.
    fill();
    rig.write(&[("top/a/deps/sub-/x", "1")]);
    is_altered(&[("deps/sub-/x", PathDifference::Added)]);
    // What is at its path has to be a folder: a link leads elsewhere.
    fill();
    std::fs::remove_dir(rig.at("p/top/a/deps/sub")).unwrap();
    std::os::unix::fs::symlink("../x", rig.at("p/top/a/deps/sub")).unwrap();
    is_altered(&[("deps/sub", PathDifference::Modified)]);
}

/// A commit can have a file that is let through wherever it is, by any content. Finder writes over it, and leaves others beside.
#[test]
fn a_file_that_is_let_through_leaves_a_folder_the_commits() {
    let finder = super::npm::tests::FINDER;
    let later = format!("{finder}later");
    for tracked in [None, Some(finder), Some("text")] {
        let rig = Rig::new(&[("x", "1")]);
        if let Some(text) = tracked {
            rig.write(&[("only/.DS_Store", text), ("lib/.DS_Store", finder)]);
            rig.commit();
        }
        let name = keep_bare(&rig);
        rig.write(&[("top/a/x", "1")]);
        if let Some(text) = tracked {
            rig.write(&[
                ("top/a/only/.DS_Store", text),
                ("top/a/lib/.DS_Store", finder),
            ]);
        }
        let judge = || judge_at(&rig, "r", name).standing.is();
        // The hash that the composition has for the package is one of those that a comparison later goes by.
        let known = || {
            let caches = [Some(rig.at("cache"))];
            let place = Place::Cache(0, "r".to_owned());
            let of = compare::OfCommit::read(&files(&caches), &place, name, &|| false);
            let ids = of.ok().unwrap().contents().unwrap();
            ids.contains(&listed_at(&rig, "r", name))
        };
        assert_eq!((judge(), known()), (Compared::Intact, true), "{tracked:?}");
        rig.write(&[("top/a/.DS_Store", finder)]);
        assert_eq!(
            (judge(), known()),
            (Compared::Intact, true),
            "{tracked:?}, one more"
        );
        if tracked.is_some() {
            rig.write(&[("top/a/only/.DS_Store", &later)]);
            assert_eq!(
                (judge(), known()),
                (Compared::Intact, true),
                "{tracked:?}, written over"
            );
            rig.write(&[("top/a/only/.DS_Store", "code")]);
            assert_eq!(
                (judge(), known()),
                (Compared::Altered, false),
                "{tracked:?}, not Finder's"
            );
        }
    }
}

/// One repository is opened once for all that ask, and past the deadline there is no list, which another time would be another one.
#[test]
fn the_repositories_of_a_run_are_opened_once_and_have_one_deadline() {
    let rig = Rig::new(&[("x", "1")]);
    let name = keep_bare(&rig);
    let caches = [Some(rig.at("cache"))];
    let place = Place::Cache(0, "r".to_owned());
    let of = |repos: &Repos| {
        let files = Files {
            caches: &caches,
            repos,
        };
        compare::OfCommit::read(&files, &place, name, &|| false)
    };
    let repos = repos();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| assert!(of(repos).is_ok()));
        }
    });
    assert_eq!(repos.count(), 1);
    let late = of(&Repos::until(Instant::now()));
    assert!(matches!(late, Err(crate::repo::NoCommit::OutOfTime)));
    // A panic of who reads it is none of who asks.
    let panics = repos.read::<()>(&rig.at("cache/r"), |_| panic!("as others' code can"));
    assert_eq!(panics, Err(crate::repo::NoCommit::Unreadable));

    rig.write(&[("top/a/x", "1")]);
    let manager = Manager {
        adapter: Box::leak(Box::new(by_commit("r", name))),
        caches: caches.to_vec(),
    };
    let none = BTreeMap::new();
    let held = Held::create(&rig.at("w"), "r", Some(&rig.at("p")), &none, None).unwrap();
    let contents = held.hash(&Managers::new([]), &|| false);
    let entry = |(path, kind): (&str, Kind)| {
        let stat = crate::stage::tree::Stat::NONE;
        (path.to_owned(), crate::stage::tree::Entry { kind, stat })
    };
    let file = Kind::File { exec: false };
    let all = [("top", Kind::Dir), ("top/a", Kind::Dir), ("top/a/x", file)];
    let entries: Entries = all.map(entry).into();
    let stage = Stage {
        entries: &entries,
        ids: &contents.ids,
        masked: &[],
        tolerated: &HashSet::new(),
        open: &|_| None,
        target: &|_| None,
    };
    let nobody = Owners::new();
    let one = |repos: &Repos| {
        let folders = Folders::Tops(BTreeSet::from(["top".to_owned()]));
        let hidden = Hidden {
            by: &nobody,
            from: 0,
        };
        inspect_one(&stage, &manager, folders, hidden, repos, &|| false, &|| {
            false
        })
    };
    assert_eq!(one(repos).unwrap().packages.len(), 1);
    let late = one(&Repos::until(Instant::now()));
    assert_eq!(late.err(), Some(Incomplete::OutOfTime));
}

/// Class: a time that is the product of two counts, of the files that are missing and of the paths a mask took out; and a path told as masked for how it starts.
#[test]
fn a_missing_file_is_masked_by_its_path_or_a_folder_above_it_and_many_take_little_time() {
    let rig = Rig::new(&[("masked", "1"), ("in/a/x", "1"), ("inner", "1")]);
    // 40,000 files `more/{n}/{m}` that hold `1`, as two trees: each folder of `more` has the same 200 files.
    let tree = |mode: &str, id: [u8; 20]| {
        let mut names: Vec<_> = (0..200).map(|n| n.to_string()).collect();
        names.sort();
        let entries = names
            .iter()
            .flat_map(|name| [mode.as_bytes(), b" ", name.as_bytes(), b"\0", &id].concat());
        std::fs::write(rig.at("tree"), entries.collect::<Vec<u8>>()).unwrap();
        let written = git(
            &rig.at("p"),
            &["hash-object", "-w", "-t", "tree", "../tree"],
        );
        id_of(&written).unwrap()
    };
    let more = tree("40000", tree("100644", object("blob", b"1").unwrap()));
    git(&rig.at("p"), &["read-tree", "--prefix=more/", &hex(&more)]);
    git(&rig.at("p"), &["commit", "-qm", "x"]);
    let name = keep_bare(&rig);
    let made = by_commit("r", name);
    let manager = Manager {
        adapter: Box::leak(Box::new(made)),
        caches: vec![Some(rig.at("cache"))],
    };
    let entry = |(path, kind): (&str, Kind)| {
        let stat = crate::stage::tree::Stat::NONE;
        (path.to_owned(), crate::stage::tree::Entry { kind, stat })
    };
    let file = Kind::File { exec: false };
    let all = [("top", Kind::Dir), ("top/a", Kind::Dir), ("top/a/x", file)];
    let entries: Entries = all.map(entry).into();
    let own = [
        "top/a/masked",
        "top/a/in",
        "top/a/mor",
        "top/a/more/0/1",
        "x",
    ];
    let own = own.map(str::to_owned).into_iter();
    let masked: Vec<_> = { (0..20_000).map(|n| format!("s/{n}/.env")) }
        .chain(own)
        .collect();
    let stage = Stage {
        entries: &entries,
        ids: &HashMap::from([("top/a/x".to_owned(), [1; 20])]),
        masked: &masked,
        tolerated: &HashSet::new(),
        open: &|_| None,
        target: &|_| None,
    };
    let nobody = Owners::new();
    let repos = Repos::until(Instant::now() + READING);
    let folders = Folders::Tops(BTreeSet::from(["top".to_owned()]));
    let hidden = Hidden {
        by: &nobody,
        from: 0,
    };
    let start = Instant::now();
    let found = inspect_one(
        &stage,
        &manager,
        folders,
        hidden,
        &repos,
        &|| false,
        &|| false,
    );
    let took = start.elapsed();
    let one = found.unwrap().packages.remove("top/a").unwrap();
    let altered = one.altered.unwrap();
    assert!(altered.count > 40_000, "{}", altered.count);
    let kinds: Vec<_> = { altered.differences.iter() }
        .filter(|one| !one.path.starts_with("more/"))
        .map(|one| (&one.path[..], one.kind))
        .collect();
    use PathDifference::{Masked, Missing};
    let want = [("in/a/x", Masked), ("inner", Missing), ("masked", Masked)];
    assert_eq!(kinds, want);
    let more = altered.differences.iter();
    let more = more.filter(|one| one.path.starts_with("more/"));
    for one in more {
        assert_eq!(one.kind == Masked, one.path == "more/0/1", "{}", one.path);
    }
    println!("{took:?}");
    assert!(took < Duration::from_secs(4), "{took:?}");
}

/// Class: a word of the scale that a lockfile does not give: a hash of one kind taken for one of another, or a commit for another.
#[test]
fn a_lockfile_vouches_for_the_commit_that_it_names_and_for_no_archive() {
    let rig = Rig::new(&[("x", "1")]);
    let name = keep_bare(&rig);
    rig.write(&[("lock", "1"), ("top/a/x", "1")]);
    let mut long = [0; 32];
    long[..20].copy_from_slice(&name);
    let judge = |hash: Hash, locks_commits: bool| {
        let lock = move || {
            Some(Lock {
                path: "lock".to_owned(),
                package: package(),
                hash,
            })
        };
        let made = Made {
            lock: Box::new(lock),
            locks_commits,
            ..by_commit("r", name)
        };
        let one = found(&rig, vec![made]).remove(0).packages.remove("top/a");
        let one = one.unwrap();
        assert_eq!(one.standing.is(), Compared::Intact);
        one.lock.is_some()
    };
    assert!(judge(Hash::Commit(name), true));
    assert!(
        !judge(Hash::Commit(name), false),
        "it is said to name archives"
    );
    assert!(!judge(Hash::Commit([0; 20]), true), "another commit");
    for is_commits in [true, false] {
        assert!(!judge(Hash::Sha256(long), is_commits), "{is_commits}");
    }
    let (rig, reference) = kept();
    let Reference::Archive { hash, .. } = reference(package()) else {
        unreachable!()
    };
    rig.write(&[("lock", "1")]);
    for locks_commits in [false, true] {
        let made = Made {
            lock: Box::new(move || {
                Some(Lock {
                    path: "lock".to_owned(),
                    package: package(),
                    hash,
                })
            }),
            locks_commits,
            reference: Box::new(move || Some(reference(package()))),
            ..Made::new("made", &["top"], &["top/a"])
        };
        let one = found(&rig, vec![made]).remove(0).packages.remove("top/a");
        assert_eq!(one.unwrap().lock.is_some(), !locks_commits);
    }
}

/// The commit of a tag, as a cache has it: loose or packed, annotated or not.
#[test]
fn a_reference_of_a_repository_leads_to_its_commit() {
    let rig = Rig::new(&[("x", "1")]);
    git(&rig.at("p"), &["tag", "1.0.0"]);
    git(&rig.at("p"), &["tag", "-a", "-m", "x", "1.1.0"]);
    let name = keep_bare(&rig);
    let caches = [Some(rig.at("cache"))];
    let of = |name: &str| files(&caches).reference(0, "r", &[name.to_owned()]);
    for _ in 0..2 {
        assert_eq!(of("refs/tags/1.0.0"), Some(name));
        assert_eq!(of("refs/tags/1.1.0"), Some(name));
        for bad in [
            "refs/tags/1",
            "1.0.0",
            "HEAD",
            &hex(&name),
            "refs/../HEAD",
            "",
        ] {
            assert_eq!(of(bad), None, "{bad}");
        }
        git(&rig.at("cache/r"), &["pack-refs", "--all"]);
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
    let name = keep_bare(&rig);
    rig.write(&[("top/a/x", "1")]);
    let of_commit = move |package| Reference::Commit {
        package,
        repository: Place::Cache(0, "r".to_owned()),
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
            (&rig, of_commit(good.clone())),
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
            judge(&rig, none.clone(), Some(of_commit(bad.clone()))),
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
        let list = &stage.members(("folder", "x"), &|| false).unwrap().list;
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
    let members = stage.members(("folder", "x"), &|| false).unwrap();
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
