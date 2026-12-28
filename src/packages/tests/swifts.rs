// SPDX-License-Identifier: Apache-2.0
//! Swift's packages for the battery: the real adapter over repositories that the tests make, at a host that is made up.

use serde_json::json;

use super::battery::{Body, Release, Tool, put};
use super::commits::{COMMITS, answer_of, object_at, objects_of};
use super::*;
use crate::packages::address::Url;
use crate::packages::swift::SWIFT;
use crate::packages::swift::tests::{config, repository};
use crate::signed::Answer;

/// How the addresses of its host start.
pub(super) const HOST: &str = "https://swift.example/";
const LOCK: &str = "Package.resolved";

pub(super) struct Swifts;

pub(super) static SWIFTS: Swifts = Swifts;

/// Where the cache has the repository of the package that the cases call `name`; elsewhere for one whose address is not plain.
pub(super) fn place_of(name: &str) -> String {
    repository(&format!("swift.example/{name}")).unwrap_or_else(|| "repositories/none".to_owned())
}

/// The answer at `url` of a host that has every tag of the repositories in `cache`.
pub(super) fn answer(cache: &Path, url: &Url) -> Answer {
    let name = url.as_str().strip_prefix(HOST).unwrap();
    let name = name.strip_suffix("/info/refs?service=git-upload-pack");
    let name = name.unwrap();
    let name = name.strip_suffix(".git").unwrap_or(name);
    answer_of(&cache.join(place_of(name)))
}

impl Tool for Swifts {
    fn adapter(&self) -> &'static dyn Adapter {
        &SWIFT
    }
    fn top(&self) -> &'static str {
        ".build/checkouts"
    }
    fn lock(&self) -> &'static str {
        LOCK
    }
    fn manifest(&self, package: &Package) -> String {
        Tool::manifest(&COMMITS, package)
    }
    fn pack(&self, one: &Release) -> Vec<u8> {
        COMMITS.pack(one)
    }
    fn hash(&self, bytes: &[u8]) -> String {
        COMMITS.hash(bytes)
    }
    fn place(&self, package: &Package, bytes: &[u8]) -> String {
        let at = object_at(&self.hash(bytes));
        format!("{}/{at}", place_of(&package.name))
    }
    /// In the package's repository, with the tag of its version and the settings that SwiftPM's git leaves.
    fn keep(&self, rig: &Rig, package: &Package, bytes: &[u8]) {
        let at = place_of(&package.name);
        let name = self.hash(bytes);
        for (name, bytes) in objects_of(&name, bytes) {
            put(rig, "swift", &format!("{at}/{}", object_at(&name)), &bytes);
        }
        let config = config(&format!("{HOST}{}", package.name));
        put(rig, "swift", &format!("{at}/config"), config.as_bytes());
        if super::battery::is_plain_name(package) {
            let tag = format!("{at}/refs/tags/{}", package.version);
            put(rig, "swift", &tag, format!("{name}\n").as_bytes());
        }
    }
    fn made(&self, one: &Release, _: &[u8]) -> Vec<(String, Body)> {
        one.files.clone()
    }
    fn locked(&self, all: &[(&str, &Package, String)]) -> String {
        let pin = |(_, package, commit): &(&str, &Package, String)| {
            json!({
                "identity": package.name.to_lowercase(), "kind": "remoteSourceControl",
                "location": format!("{HOST}{}", package.name),
                "state": {"revision": commit, "version": package.version},
            })
        };
        json!({"pins": all.iter().map(pin).collect::<Vec<_>>(), "version": 2}).to_string()
    }
    fn step(&self, offline: bool) -> Option<&'static str> {
        Some(match offline {
            true => "git-commit",
            false => "published",
        })
    }
    fn without_hash(&self, text: &str, bytes: &[u8]) -> [String; 2] {
        COMMITS.without_hash(text, bytes)
    }
    fn hostile(&self, good: &Release) -> Vec<(&'static str, Vec<u8>)> {
        COMMITS.hostile(good)
    }
}
