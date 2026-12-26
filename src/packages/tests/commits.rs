// SPDX-License-Identifier: Apache-2.0
//! An adapter shaped as SwiftPM's: each package is the folder of a commit, whose name a file beside the folders has and whose object is in a
//! cache as git keeps one by itself. It is made up: it has no host.

use std::io::Write as _;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::battery::{Body, Release, Tool};
use super::*;
use crate::stage::tree::folder_of;

const TOP: &str = "checkouts";
const LOCK: &str = "resolved";

pub(super) struct Commits;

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
    fn tops(&self, look: &Look) -> Vec<String> {
        super::battery::folders_named(look, TOP)
    }
    fn project<'a>(&'a self, look: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete> {
        Ok(Box::new(Checkouts(look)))
    }
    fn wants(&self) -> Wants {
        Wants::default()
    }
    fn layouts<'a>(&'a self, _: &'a Archive) -> Layouts<'a> {
        unreachable!("it has no archive")
    }
}

struct Checkouts<'a>(&'a Look<'a>);

impl Project for Checkouts<'_> {
    fn packages(&self) -> Vec<String> {
        super::battery::folders_in(self.0, TOP)
    }
    fn holds(&self, path: &str) -> bool {
        split(path).1 == TOP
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
        let pins = self.0.text(&path, 1 << 20);
        let pins: Option<Value> = pins.and_then(|text| serde_json::from_str(&text).ok());
        let pins = pins.and_then(|pins| pins["pins"].as_array().cloned());
        let pin = pins.unwrap_or_default().into_iter().find(|pin| {
            let at = pin["location"].as_str().unwrap_or_default();
            split(at).1 == split(folder).1
        });
        let text = |of: &Value| of.as_str().map(str::to_owned);
        let locked = pin.as_ref().and_then(|pin| {
            Some(Package {
                name: text(&pin["identity"])?,
                version: text(&pin["version"])?,
            })
        });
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
        let commit = pin.and_then(|pin| text(&pin["revision"]));
        let reference = locked.clone().zip(commit).and_then(|(package, commit)| {
            Some(Reference::Commit {
                package,
                object: Place::Cache(0, object_at(&commit)),
                name: id_of(&commit)?,
            })
        });
        Claim {
            declared,
            lockfile: locked,
            ask: Err(NotAsked::NoEvidence),
            ask_as_reference: None,
            at_host: false,
            doubts,
            reference,
            from_host: false,
            lock: None,
        }
    }
}

fn object_at(name: &str) -> String {
    let (first, rest) = name.split_at_checked(2).unwrap_or_default();
    format!("objects/{first}/{rest}")
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(bytes).unwrap();
    zlib.finish().unwrap()
}

fn commit(content: &str) -> Vec<u8> {
    zlib(format!("commit {}\0{content}", content.len()).as_bytes())
}

/// The hash of the folder with these files.
pub(super) fn tree(files: &[(String, Body)]) -> String {
    let files = files.iter().map(|(path, body)| {
        let kind = match body {
            Body::File(_) => Kind::File { exec: false },
            Body::Exec(_) => Kind::File { exec: true },
            Body::Link(_) => Kind::Link,
        };
        let id = object("blob", body.text().as_bytes()).unwrap();
        (path.clone(), kind, id)
    });
    hex(&folder_of(files).unwrap())
}

const BY: &str = "author x <x> 0 +0000\ncommitter x <x> 0 +0000\n\nx\n";

impl Tool for Commits {
    fn adapter(&self) -> &'static dyn Adapter {
        &Commits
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
    fn pack(&self, one: &Release) -> Vec<u8> {
        commit(&format!("tree {}\n{BY}", tree(&one.files)))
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
    fn place(&self, _: &Package, bytes: &[u8]) -> String {
        object_at(&self.hash(bytes))
    }
    fn made(&self, one: &Release, _: &[u8]) -> Vec<(String, Body)> {
        one.files.clone()
    }
    fn locked(&self, all: &[(&str, &Package, String)]) -> String {
        let pin = |(folder, package, name): &(&str, &Package, String)| {
            json!({
                "identity": package.name, "version": package.version, "revision": name,
                "location": format!("https://example.org/{}", split(folder).1),
            })
        };
        json!({"pins": all.iter().map(pin).collect::<Vec<_>>()}).to_string()
    }
    /// Each has the name the lockfile has, and the tree of `good`.
    fn hostile(&self, good: &Release) -> Vec<(&'static str, Vec<u8>)> {
        let tree = tree(&good.files);
        let whole = format!("tree {tree}\n{BY}");
        let cut = commit(&whole);
        vec![
            ("another kind of object", {
                zlib(format!("tag {}\0{whole}", whole.len()).as_bytes())
            }),
            ("another length than it has", {
                zlib(format!("commit {}\0{whole}", whole.len() + 1).as_bytes())
            }),
            ("a truncated end", cut[..cut.len() - 4].to_vec()),
            ("a tree that is not first", {
                commit(&format!("parent {tree}\n{whole}"))
            }),
            ("a size over the bound", {
                commit(&format!("{whole}{}", "x".repeat(1 << 20)))
            }),
        ]
    }
}
