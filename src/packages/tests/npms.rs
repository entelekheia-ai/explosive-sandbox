// SPDX-License-Identifier: Apache-2.0
//! What npm does with a package, for the battery. The adapter is the real one, with the key of the registry made for the tests.

use serde_json::json;

use super::battery::{Body, Release, Tool, hostile_archives, packed};
use super::*;
use crate::packages::npm::signatures::{sha512_of, url_of};
use crate::packages::npm::tests::{integrity, managers};

pub(super) struct Npms;

impl Tool for Npms {
    fn adapter(&self) -> &'static dyn Adapter {
        managers(None, None).get("npm").unwrap().adapter()
    }
    fn top(&self) -> &'static str {
        "node_modules"
    }
    fn lock(&self) -> &'static str {
        "package-lock.json"
    }
    fn manifest(&self, package: &Package) -> String {
        json!({"name": package.name, "version": package.version}).to_string()
    }
    fn pack(&self, one: &Release) -> Vec<u8> {
        packed("package", &one.files)
    }
    fn hash(&self, bytes: &[u8]) -> String {
        integrity(bytes)
    }
    fn place(&self, package: &Package, bytes: &[u8]) -> String {
        let hash = sha512_of(&integrity(bytes)).unwrap();
        let host = self.adapter().host().unwrap();
        match host.cached_archive(&files(&[]), package, &hash) {
            Some(Place::Cache(0, path)) => path,
            other => panic!("{other:?}"),
        }
    }
    /// npm's own index has the address too.
    fn keep(&self, rig: &Rig, package: &Package, bytes: &[u8]) {
        super::super::npm::tests::Npm::new(rig).cache(&url_of(package), bytes);
    }
    /// A `.gitignore` gets another name.
    fn made(&self, one: &Release, _: &[u8]) -> Vec<(String, Body)> {
        let files = one.files.iter();
        let files = files.filter(|(_, body)| !matches!(body, Body::Link(_)));
        let named = |(path, body): &(String, Body)| {
            let path = match path.strip_suffix(".gitignore") {
                Some(above) => format!("{above}.npmignore"),
                None => path.clone(),
            };
            (path, body.clone())
        };
        files.map(named).collect()
    }
    fn locked(&self, all: &[(&str, &Package, String)]) -> String {
        let entry = |(folder, package, hash): &(&str, &Package, String)| {
            let entry = json!({
                "name": package.name, "version": package.version,
                "resolved": url_of(package), "integrity": hash,
            });
            ((*folder).to_owned(), entry)
        };
        let all: serde_json::Map<_, _> = all.iter().map(entry).collect();
        json!({"lockfileVersion": 3, "packages": all}).to_string()
    }
    fn without_hash(&self, text: &str, bytes: &[u8]) -> [String; 2] {
        use base64::Engine;
        use sha1_checked::Digest;
        let sha1 = sha1_checked::Sha1::digest(bytes);
        let sha1 = base64::engine::general_purpose::STANDARD.encode(sha1);
        [None, Some(format!("sha1-{sha1}"))].map(|hash| {
            let mut lock: serde_json::Value = serde_json::from_str(text).unwrap();
            for entry in lock["packages"].as_object_mut().unwrap().values_mut() {
                let entry = entry.as_object_mut().unwrap();
                entry.remove("integrity").unwrap();
                entry.extend(
                    hash.clone()
                        .map(|hash| ("integrity".to_owned(), json!(hash))),
                );
            }
            lock.to_string()
        })
    }
    fn hostile(&self, good: &Release) -> Vec<(&'static str, Vec<u8>)> {
        hostile_archives("package", good)
    }
    /// Its registry signs what the cache has.
    fn step(&self, offline: bool) -> Option<&'static str> {
        Some(if offline { "locked" } else { "signed" })
    }
}
