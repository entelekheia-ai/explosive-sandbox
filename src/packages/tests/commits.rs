// SPDX-License-Identifier: Apache-2.0
//! An adapter shaped as SwiftPM's: each package is a clone in `checkouts`, at the commit that a file beside that folder has for it. A cache has a bare
//! repository for each, and a host that signs nothing says which commit a version's tag is. It is made up, and checks nothing that the engine is to check.

use std::collections::HashMap;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::json;

use super::battery::{Body, Release, Tool, put};
use super::*;
use crate::packages::address::{Address, Query, Url};
use crate::signed::Answer;

const TOP: &str = "checkouts";
const LOCK: &str = "resolved";
const REPOSITORIES: &str = "repositories";
/// How the addresses of its host start.
pub(super) const HOST: &str = "https://git.example/";

pub(super) struct Commits {
    /// Whether its host may be asked about every package of the lockfile.
    may_ask: bool,
    /// Whether the repositories in its cache are packed.
    is_packed: bool,
}

pub(super) static COMMITS: Commits = Commits {
    may_ask: false,
    is_packed: false,
};
pub(super) static OPEN_COMMITS: Commits = Commits {
    may_ask: true,
    is_packed: false,
};
pub(super) static PACKED_COMMITS: Commits = Commits {
    may_ask: false,
    is_packed: true,
};

/// Where the cache has the repository of the package `name`, which can be any text.
pub(super) fn repository(name: &str) -> String {
    let id = object("blob", name.as_bytes()).unwrap();
    format!("repositories/r-{}", &hex(&id)[..8])
}

struct Git;

impl Host for Git {
    fn keys(&self) -> &[(&str, &str)] {
        &[]
    }
    fn word_at(&self, _: &Files, package: &Package) -> Address {
        Address {
            host: "git.example".to_owned(),
            path: format!("/{}/info/refs", package.name),
            query: Some(Query::UploadPack),
        }
    }
    fn archive_at(&self, _: &Package) -> Address {
        panic!("it has no archive")
    }
    fn message(&self, _: &Package, _: &Hash) -> String {
        panic!("it signs nothing")
    }
    /// The commit of the tag with the version's name, the peeled one of an annotated tag.
    fn word(&self, package: &Package, answer: &str) -> Option<Word> {
        let all = references(answer)?;
        let tag = format!("refs/tags/{}", package.version);
        let of = |name: &str| {
            let mut own = all.iter().filter(|(held, _)| held == name);
            let one = own.next().map(|(_, id)| *id);
            one.filter(|_| own.next().is_none())
        };
        let commit = of(&format!("{tag}^{{}}")).or_else(|| of(&tag))?;
        Some(Word {
            reference: Ok(Hash::Commit(commit)),
            signed: None,
            withdrawn: false,
        })
    }
    fn cached_word(&self, _: &Files, _: &Package) -> Option<Word> {
        panic!("it signs nothing")
    }
    fn cached_archive(&self, _: &Files, package: &Package, hash: &Hash) -> Option<Place> {
        assert!(matches!(hash, Hash::Commit(_)));
        Some(Place::Cache(0, repository(&package.name)))
    }
    fn cached_as(&self, caches: &Files, package: &Package) -> Option<Hash> {
        let tag = format!("refs/tags/{}", package.version);
        let commit = caches.reference(0, &repository(&package.name), &[tag])?;
        Some(Hash::Commit(commit))
    }
}

/// The references in an answer of git's: each line has its length before it, in four digits, and that of none ends a part.
fn references(answer: &str) -> Option<Vec<(String, Id)>> {
    let mut rest = answer.as_bytes();
    let mut all = Vec::new();
    while !rest.is_empty() {
        let size = std::str::from_utf8(rest.get(..4)?).ok()?;
        let size = usize::from_str_radix(size, 16).ok()?;
        let line = rest.get(4..size.max(4))?;
        rest = &rest[size.max(4)..];
        let line = std::str::from_utf8(line).ok()?.trim_end_matches('\n');
        let line = line.split('\0').next()?;
        if let Some((id, name)) = line.split_once(' ')
            && let Some(id) = id_of(id)
        {
            all.push((name.to_owned(), id));
        }
    }
    Some(all)
}

/// What a host of git's answers about a repository with `all`.
pub(super) fn said(all: &[(&str, &str)]) -> String {
    let line = |text: String| format!("{:04x}{text}", text.len() + 4);
    let mut out = line("# service=git-upload-pack\n".to_owned()) + "0000";
    for (n, (name, id)) in all.iter().enumerate() {
        let more = if n == 0 {
            "\0multi_ack agent=git/2"
        } else {
            ""
        };
        out += &line(format!("{id} {name}{more}\n"));
    }
    out + "0000"
}

/// The answer at `url` of a host that has every tag of the repositories in `cache`.
pub(super) fn answer(cache: &Path, url: &Url) -> Answer {
    let name = url.as_str().strip_prefix(HOST).unwrap();
    let name = name.strip_suffix("/info/refs?service=git-upload-pack");
    answer_of(&cache.join(repository(name.unwrap())))
}

/// The answer of a host that has every tag of the repository at `repository`.
pub(super) fn answer_of(repository: &Path) -> Answer {
    let tags = repository.join("refs/tags");
    let Ok(tags) = std::fs::read_dir(tags) else {
        return Answer::None;
    };
    let tags = tags.flatten().map(|tag| {
        let name = format!("refs/tags/{}", tag.file_name().to_str().unwrap());
        (name, std::fs::read_to_string(tag.path()).unwrap())
    });
    let tags: Vec<_> = tags.collect();
    let tags: Vec<_> = tags
        .iter()
        .map(|(name, id)| (&name[..], id.trim()))
        .collect();
    Answer::Text(said(&tags))
}

impl Adapter for Commits {
    fn name(&self) -> &'static str {
        "commits"
    }
    fn manifest(&self) -> &'static str {
        "Package.swift"
    }
    fn caches(&self) -> Vec<Option<PathBuf>> {
        Vec::new()
    }
    fn is_package(&self, package: &Package) -> bool {
        super::battery::is_plain_name(package)
    }
    fn tops(&self, look: &Look) -> Result<Vec<String>, Incomplete> {
        Ok(super::battery::folders_named(look, TOP))
    }
    fn project<'a>(&'a self, look: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete> {
        Ok(Box::new(Checkouts(look, self.may_ask)))
    }
    fn wants(&self) -> Wants {
        Wants::default()
    }
    fn layouts<'a>(&'a self, _: &'a Archive) -> Layouts<'a> {
        unreachable!("it has no archive")
    }
    fn lockfile(&self, name: &str) -> Option<&'static str> {
        (folded(name) == LOCK).then_some(LOCK)
    }
    fn locks_commits(&self) -> bool {
        true
    }
    fn host(&self) -> Option<&dyn Host> {
        Some(&Git)
    }
    fn unneeded(&self) -> Option<&dyn Unneeded> {
        Some(self)
    }
}

/// As SwiftPM leaves them: the `.git` of each clone, and the bare repositories it made them from.
impl Unneeded for Commits {
    fn top_of(&self, path: &str) -> Option<String> {
        let (folder, name) = split(path);
        match name {
            REPOSITORIES => Some(super::battery::join(folder, TOP)),
            ".git" => Some(split(folder).0.to_owned()).filter(|top| split(top).1 == TOP),
            _ => None,
        }
    }
    fn of(&self, look: &Look, top: &str) -> Vec<Mask> {
        let folders = super::battery::folders_in(look, TOP).into_iter();
        let is_package = |folder: &String| {
            split(folder).0 == top
                && look.kind(folder) == Some(Kind::Dir)
                && pin_of(look, folder)
                    .is_some_and(|pin| pin.package().is_some() && pin.commit().is_some())
        };
        let packages = folders.filter(is_package);
        let clones: Vec<_> = packages.map(|folder| format!("{folder}/.git")).collect();
        let above = split(top).0;
        let mask = |below, folders| Mask {
            above: above.to_owned(),
            below,
            folders,
        };
        let repositories = vec![super::battery::join(above, REPOSITORIES)];
        match clones.is_empty() {
            true => Vec::new(),
            false => vec![
                mask("checkouts/*/.git", clones),
                mask(REPOSITORIES, repositories),
            ],
        }
    }
}

/// The lockfile. Nothing else that is in it is held.
#[derive(Deserialize)]
struct Pins {
    pins: Located,
}

#[derive(Deserialize)]
struct Pin {
    location: Option<String>,
    identity: Option<String>,
    version: Option<String>,
    revision: Option<String>,
    #[serde(default)]
    new: bool,
}

/// The pins with an address. A lockfile can have very many values that are none, so each is let go as it is read.
struct Located(Vec<Pin>);

impl<'de> Deserialize<'de> for Located {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Located, D::Error> {
        struct Each;
        impl<'de> serde::de::Visitor<'de> for Each {
            type Value = Located;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of pins")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut all: A,
            ) -> Result<Located, A::Error> {
                let mut kept = Vec::new();
                while let Some(pin) = all.next_element::<Pin>()? {
                    if pin.location.is_some() {
                        kept.push(pin);
                    }
                }
                Ok(Located(kept))
            }
        }
        from.deserialize_seq(Each)
    }
}

/// What the lockfile beside `checkouts` has for the clone at `folder`, whose name is the last step of the address.
fn pin_of(look: &Look, folder: &str) -> Option<Pin> {
    let path = super::battery::join(split(split(folder).0).0, LOCK);
    let all: Pins = serde_json::from_str(&look.text(&path, 1 << 20)?).ok()?;
    let is_own = |pin: &Pin| {
        let at = pin.location.as_deref().unwrap_or_default();
        split(at).1 == split(folder).1
    };
    all.pins.0.into_iter().find(is_own)
}

impl Pin {
    fn package(&self) -> Option<Package> {
        Some(Package {
            name: self.identity.clone()?,
            version: self.version.clone()?,
        })
    }
    fn commit(&self) -> Option<Id> {
        id_of(self.revision.as_deref()?)
    }
}

/// The project, and whether the host may be asked about what its lockfile has.
struct Checkouts<'a>(&'a Look<'a>, bool);

impl Project for Checkouts<'_> {
    fn packages(&self) -> Vec<String> {
        super::battery::folders_in(self.0, TOP)
    }
    fn holds(&self, path: &str) -> bool {
        split(path).1 == TOP
    }
    /// What git has beside the files of a clone.
    fn nested(&self) -> Option<&'static str> {
        Some(".git")
    }
    fn beside(
        &self,
        packages: &BTreeSet<String>,
        _: &dyn Fn() -> bool,
    ) -> Result<Beside, Incomplete> {
        Ok(super::battery::all_loose(self.0, TOP, packages))
    }
    /// The folder has the name of the last step of the address, and the version is in no manifest.
    fn claim(&self, folder: &str) -> Claim {
        let path = super::battery::join(split(split(folder).0).0, LOCK);
        let pin = pin_of(self.0, folder);
        let locked = pin.as_ref().and_then(Pin::package);
        let manifest = self.0.text(&format!("{folder}/Package.swift"), 1 << 20);
        let name = manifest.and_then(|text| {
            let text = text.split_once("name: ")?.1.strip_suffix(")\n")?;
            serde_json::from_str::<String>(text).ok()
        });
        let version = locked.as_ref().map(|p| p.version.clone());
        let declared = name.map(|name| Package {
            name,
            version: version.unwrap_or_else(|| "0".to_owned()),
        });
        let mut doubts = Vec::new();
        if locked.is_none() {
            doubts.push(PackageDoubt::NotInLockfile);
        }
        if declared.as_ref().map(|p| &p.name) != locked.as_ref().map(|p| &p.name) {
            doubts.push(PackageDoubt::OtherName);
        }
        // A pin of the same address that nothing says was asked before.
        let is_new = pin.as_ref().is_some_and(|pin| pin.new);
        let commit = pin.and_then(|pin| pin.commit());
        let named = locked.clone().zip(commit);
        Claim {
            declared,
            ask: match locked.clone().filter(|_| self.1 && !is_new) {
                Some(package) => Ok(package),
                None => Err(NotAsked::NoEvidence),
            },
            lockfile: locked,
            ask_as_reference: None,
            at_host: is_new,
            doubts,
            reference: named.clone().map(|(package, name)| Reference::Commit {
                repository: Place::Cache(0, repository(&package.name)),
                package,
                name,
            }),
            from_host: self.1,
            lock: named.map(|(package, name)| Lock {
                path,
                package,
                hash: Hash::Commit(name),
            }),
        }
    }
}

pub(super) fn object_at(name: &str) -> String {
    let (first, rest) = name.split_at_checked(2).unwrap_or_default();
    format!("objects/{first}/{rest}")
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(bytes).unwrap();
    zlib.finish().unwrap()
}

/// An object of git's as it keeps one by itself, with its name.
pub(super) fn loose(kind: &str, content: &[u8]) -> (String, Vec<u8>) {
    let head = format!("{kind} {}\0", content.len());
    let name = object(kind, content).unwrap();
    (hex(&name), zlib(&[head.as_bytes(), content].concat()))
}

/// The hash of the folder with these files, whose objects and those of all that is in it go to `out`.
fn tree(files: &[(String, Body)], out: &mut Vec<(String, Vec<u8>)>) -> String {
    let mut below: BTreeMap<&str, Vec<(String, Body)>> = BTreeMap::new();
    let mut entries = Vec::new();
    for (path, body) in files {
        if let Some((folder, rest)) = path.split_once('/') {
            let below = below.entry(folder).or_default();
            below.push((rest.to_owned(), body.clone()));
            continue;
        }
        let mode = match body {
            Body::File(_) => "100644",
            Body::Exec(_) => "100755",
            Body::Link(_) => "120000",
        };
        let blob = loose("blob", body.text().as_bytes());
        entries.push((path.clone(), mode, path.as_str(), blob.0.clone()));
        out.push(blob);
    }
    for (name, files) in &below {
        entries.push((format!("{name}/"), "40000", name, tree(files, out)));
    }
    entries.sort();
    let mut content = Vec::new();
    for (_, mode, name, id) in entries {
        write!(content, "{mode} {name}\0").unwrap();
        content.extend(id_of(&id).unwrap());
    }
    let tree = loose("tree", &content);
    let name = tree.0.clone();
    out.push(tree);
    name
}

pub(super) const BY: &str = "author x <x> 0 +0000\ncommitter x <x> 0 +0000\n\nx\n";

pub(super) type Objects = Vec<(String, Vec<u8>)>;

/// What a commit needs beside itself, by its name: a repository gets it with the commit.
static NEEDED: Mutex<Option<HashMap<String, Objects>>> = Mutex::new(None);

/// What a repository has with the commit `name`, whose object is `bytes`, and that object.
pub(super) fn objects_of(name: &str, bytes: &[u8]) -> Objects {
    let needed = NEEDED.lock().unwrap();
    let needed = needed.as_ref().and_then(|all| all.get(name).cloned());
    let own = (name.to_owned(), bytes.to_vec());
    needed.into_iter().flatten().chain([own]).collect()
}

impl Tool for Commits {
    fn adapter(&self) -> &'static dyn Adapter {
        match (self.may_ask, self.is_packed) {
            (true, _) => &OPEN_COMMITS,
            (false, true) => &PACKED_COMMITS,
            (false, false) => &COMMITS,
        }
    }
    fn top(&self) -> &'static str {
        TOP
    }
    fn lock(&self) -> &'static str {
        LOCK
    }
    fn manifest(&self, package: &Package) -> String {
        format!("let package = Package(name: {})\n", json!(package.name))
    }
    /// The commit's own object.
    fn pack(&self, one: &Release) -> Vec<u8> {
        let mut needed = Vec::new();
        let tree = tree(&one.files, &mut needed);
        let (name, bytes) = loose("commit", format!("tree {tree}\n{BY}").as_bytes());
        let mut all = NEEDED.lock().unwrap();
        all.get_or_insert_default().insert(name, needed);
        bytes
    }
    /// Of all there is to read of it, as git names an object, whatever it says it is.
    fn hash(&self, bytes: &[u8]) -> String {
        use sha1_checked::{Digest, Sha1};
        let mut all = Vec::new();
        // As far as it goes: one can have no end.
        let _ = flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut all);
        let name: [u8; 20] = Sha1::digest(&all).into();
        hex(&name)
    }
    fn place(&self, package: &Package, bytes: &[u8]) -> String {
        let name = self.hash(bytes);
        let at = match self.is_packed {
            true => format!("objects/pack/pack-{name}.pack"),
            false => object_at(&name),
        };
        format!("{}/{at}", repository(&package.name))
    }
    /// In the package's repository, with the tag of its version.
    fn keep(&self, rig: &Rig, package: &Package, bytes: &[u8]) {
        let at = repository(&package.name);
        let name = self.hash(bytes);
        for (name, bytes) in objects_of(&name, bytes) {
            put(
                rig,
                Tool::name(self),
                &format!("{at}/{}", object_at(&name)),
                &bytes,
            );
        }
        if super::battery::is_plain_name(package) {
            let tag = format!("{at}/refs/tags/{}", package.version);
            put(rig, Tool::name(self), &tag, format!("{name}\n").as_bytes());
        }
        if self.is_packed {
            let at = rig.at(Tool::name(self)).join(at);
            git(&at, &["init", "-q", "--bare"]);
            git(&at, &["update-ref", "refs/heads/main", &name]);
            git(&at, &["repack", "-adq"]);
            git(&at, &["pack-refs", "--all"]);
            for file in std::fs::read_dir(at.join("objects/pack")).unwrap() {
                let file = file.unwrap().path();
                let end = file.extension().unwrap().to_str().unwrap();
                let to = file.with_file_name(format!("pack-{name}.{end}"));
                std::fs::rename(&file, &to).unwrap();
                // For who puts another in its place.
                std::fs::set_permissions(to, PermissionsExt::from_mode(0o644)).unwrap();
            }
            assert!(!at.join(object_at(&name)).exists(), "it is in a pack");
        }
    }
    fn made(&self, one: &Release, _: &[u8]) -> Vec<(String, Body)> {
        one.files.clone()
    }
    fn locked(&self, all: &[(&str, &Package, String)]) -> String {
        let pin = |(folder, package, name): &(&str, &Package, String)| {
            json!({
                "identity": package.name, "version": package.version, "revision": name,
                "location": format!("https://git.example/{}", split(folder).1),
            })
        };
        json!({"pins": all.iter().map(pin).collect::<Vec<_>>()}).to_string()
    }
    fn step(&self, offline: bool) -> Option<&'static str> {
        Some(match self.may_ask && !offline {
            true => "published",
            false => "git-commit",
        })
    }
    fn without_hash(&self, text: &str, bytes: &[u8]) -> [String; 2] {
        let own = format!("\"{}\"", self.hash(bytes));
        assert!(text.contains(&own));
        let long = format!("\"{}\"", "0".repeat(64));
        ["null", &long].map(|other| text.replace(&own, other))
    }
    /// Each has the name the lockfile has, and the tree of `good`.
    fn hostile(&self, good: &Release) -> Vec<(&'static str, Vec<u8>)> {
        let mut needed = Vec::new();
        let tree = tree(&good.files, &mut needed);
        let whole = format!("tree {tree}\n{BY}");
        let commit = |content: &str| loose("commit", content.as_bytes()).1;
        let cut = commit(&whole);
        let all = vec![
            ("another kind of object", loose("tag", whole.as_bytes()).1),
            ("another length than it has", {
                zlib(format!("commit {}\0{whole}", whole.len() + 1).as_bytes())
            }),
            ("a truncated end", cut[..cut.len() / 2].to_vec()),
            ("a tree that is not first", {
                commit(&format!("parent {tree}\n{whole}"))
            }),
            ("a tree that is not there", {
                commit(&format!("tree {}\n{BY}", "1".repeat(40)))
            }),
        ];
        let mut held = NEEDED.lock().unwrap();
        for (_, bytes) in &all {
            let held = held.get_or_insert_default();
            held.insert(self.hash(bytes), needed.clone());
        }
        all
    }
}
