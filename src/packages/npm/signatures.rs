// SPDX-License-Identifier: Apache-2.0
//! npm's registry: its address, the keys it signs with, and how its answers and npm's cache of them are read. The registry signs the name,
//! the version and the hash of the archive of each package.

use std::io::BufReader;

use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use sha2::{Digest, Sha256};

use super::NPM_CACHE;
use crate::packages::address::Address;
use crate::packages::cache::Files;
use crate::packages::compare::MAX_CLAIM;
use crate::packages::{Hash, Host, Package, Place, Signed, Word};
use crate::stage::tree::split;

/// The keys of npm's registry, by their identifier, as <https://registry.npmjs.org/-/npm/v1/keys> had them on
/// 2026-12-23. They are asked of no one: who can change an answer could change the key with it. The first ended on
/// 2025-01-29 and signed all that is older; what is signed has no date, so the end of a key says nothing of an archive.
pub(crate) const KEYS: &[(&str, &str)] = &[
    (
        "SHA256:jl3bwswu80PjjokCgh0o2w5c2U4LhQAE57gj9cz1kzA",
        "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE1Olb3zMAFFxXKHiIkQO5cJ3Yhl5i6UPp+IhuteBJbuHcA5UogKo0EWtlWwW6KSaKoTNEYL7JlCQiVnkhBktUgg==",
    ),
    (
        "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U",
        "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEY6Ya7W++7aUPzvMTrezH6Ycx3c+HOKYCcNGybJZSCJq/fd7Qa8uuAKtdIkUQtQiEKERhAmE5lMMJhP8OkDOa2g==",
    ),
];

/// The registry that `pkg:npm/` names, and its host.
pub(crate) const REGISTRY: &str = "https://registry.npmjs.org";
const HOST: &str = "registry.npmjs.org";
/// The most bytes read of an entry of npm's index, and of the registry's word on every version of a package as the cache has it.
const MAX_INDEX: u64 = 4 << 20;
const MAX_RECORDS: u64 = 64 << 20;

/// The public registry, with the keys it is known by.
pub(crate) struct Registry {
    pub(super) keys: &'static [(&'static str, &'static str)],
}

impl Host for Registry {
    fn keys(&self) -> &[(&str, &str)] {
        self.keys
    }

    fn word_at(&self, _: &Files, package: &Package) -> Address {
        let name = package.name.replace('/', "%2f");
        let version = package.version.replace('+', "%2b");
        address(format!("/{name}/{version}"))
    }

    fn archive_at(&self, package: &Package) -> Address {
        address(path_of(package).replace('+', "%2b"))
    }

    /// The hash is signed as it is written, and [`sha512_of`] reads one that is written in this one way alone.
    fn message(&self, package: &Package, hash: &Hash) -> String {
        signed_text(package, &integrity_of(hash))
    }

    fn word(&self, package: &Package, answer: &str) -> Option<Word> {
        let record: Record = serde_json::from_str(answer).ok()?;
        let is_it = record.name == package.name && record.version == package.version;
        is_it.then(|| record.dist.word(package))
    }

    fn cached_word(&self, caches: &Files, package: &Package) -> Option<Word> {
        Some(in_cache(caches, package)?.word(package))
    }

    fn cached_archive(&self, _: &Files, _: &Package, hash: &Hash) -> Option<Place> {
        Some(Place::Cache(NPM_CACHE, content(hash)?))
    }

    fn cached_as(&self, caches: &Files, package: &Package) -> Option<Hash> {
        came_as(caches, &url_of(package))
    }
}

fn address(path: String) -> Address {
    Address {
        host: HOST.to_owned(),
        path,
        query: None,
    }
}

/// The registry's word on one version of a package.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Record {
    pub name: String,
    pub version: String,
    pub dist: Dist,
}

/// The hash of its archive as npm writes it, and who signed it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Dist {
    pub integrity: Option<String>,
    #[serde(default)]
    pub signatures: Vec<Signature>,
}

/// A signature, with the identifier of its key.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Signature {
    pub keyid: String,
    pub sig: String,
}

impl Dist {
    /// What it says of `package`.
    pub(crate) fn word(self, package: &Package) -> Word {
        let signed = self.integrity.is_some().then(|| Signed {
            signatures: self
                .signatures
                .into_iter()
                .map(|one| (one.keyid, one.sig))
                .collect(),
        });
        let integrity = self.integrity.unwrap_or_default();
        Word {
            reference: sha512_of(&integrity).ok_or_else(|| signed_text(package, &integrity)),
            signed,
            withdrawn: false,
        }
    }
}

fn signed_text(package: &Package, integrity: &str) -> String {
    format!("{package}:{integrity}")
}

/// The registry's word on `package` in npm's cache, which has it for all versions of a package at once.
fn in_cache(caches: &Files, package: &Package) -> Option<Dist> {
    let url = format!("{REGISTRY}/{}", package.name.replace('/', "%2f"));
    let file = caches.reader(NPM_CACHE, &content(&came_as(caches, &url)?)?, MAX_RECORDS)?;
    let mut json = serde_json::Deserializer::from_reader(BufReader::new(file));
    let mut dist = None;
    // One can hold thousands of versions, and none but this is kept.
    let version = At(
        "versions",
        At(&package.version, At("dist", Here(&mut dist))),
    );
    version.deserialize(&mut json).ok()?;
    dist
}

/// The value at a key of an object, by what reads it; the others are passed over.
struct At<'a, S>(&'a str, S);

/// Any value, kept.
struct Here<'a, T>(&'a mut Option<T>);

impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for Here<'_, T> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        *self.0 = Some(T::deserialize(from)?);
        Ok(())
    }
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for At<'_, S> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_map(self)
    }
}

impl<'de, S: DeserializeSeed<'de>> Visitor<'de> for At<'_, S> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "an object with {:?}", self.0)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut seed = Some(self.1);
        while let Some(key) = map.next_key::<String>()? {
            match seed.take_if(|_| key == self.0) {
                Some(seed) => _ = map.next_value_seed(seed)?,
                None => _ = map.next_value::<IgnoredAny>()?,
            }
        }
        Ok(())
    }
}

/// The address the public registry has the archive of `package` at, as npm writes it.
pub(crate) fn url_of(package: &Package) -> String {
    format!("{REGISTRY}{}", path_of(package))
}

fn path_of(package: &Package) -> String {
    let Package { name, version } = package;
    let base = split(name).1;
    format!("/{name}/-/{base}-{version}.tgz")
}

/// Whether npm takes `name` for a package, or once did: capitals were allowed.
pub(crate) fn is_name(name: &str) -> bool {
    let part = |part: &str| {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
        !part.is_empty() && !part.starts_with(['.', '_']) && part.bytes().all(plain)
    };
    name.len() <= MAX_CLAIM
        && match name.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(s, n)| part(s) && part(n)),
            None => part(name),
        }
}

/// Whether `version` has only what a version is written with.
pub(crate) fn is_version(version: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b".-+".contains(&b);
    version.len() <= MAX_CLAIM
        && version.starts_with(|c: char| c.is_ascii_digit())
        && version.bytes().all(plain)
}

/// Where npm's cache has what has the hash `hash`, if it has it. That it has this hash is not checked.
pub(super) fn content(hash: &Hash) -> Option<String> {
    match hash {
        Hash::Sha512(hash) => Some(sharded("content-v2/sha512", hash)),
        Hash::Sha256(_) | Hash::Commit(_) => None,
    }
}

/// The SHA-512 that npm's index says the answer to `url` had, by its last word on it.
pub(crate) fn came_as(caches: &Files, url: &str) -> Option<Hash> {
    #[derive(Deserialize)]
    struct Line {
        key: String,
        integrity: Option<String>,
    }
    let key = format!("make-fetch-happen:request-cache:{url}");
    let file = sharded("index-v5", &Sha256::digest(key.as_bytes()));
    let text = String::from_utf8(caches.read(NPM_CACHE, &file, MAX_INDEX)?).ok()?;
    let mut last = None;
    for line in text.lines() {
        let Some((_, json)) = line.split_once('\t') else {
            continue;
        };
        let Ok(line) = serde_json::from_str::<Line>(json) else {
            continue;
        };
        if line.key == key {
            last = line.integrity;
        }
    }
    sha512_of(&last?)
}

/// The path of `hash` in the folder `folder` of npm's cache.
pub(super) fn sharded(folder: &str, hash: &[u8]) -> String {
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "_cacache/{folder}/{}/{}/{}",
        &hex[..2],
        &hex[2..4],
        &hex[4..]
    )
}

/// `hash` as an `integrity` has it.
pub(super) fn integrity_of(hash: &Hash) -> String {
    use base64::Engine;
    let text = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    match hash {
        Hash::Sha512(hash) => format!("sha512-{}", text(hash)),
        Hash::Sha256(hash) => format!("sha256-{}", text(hash)),
        // None of npm's is one.
        Hash::Commit(name) => format!("git:{}", crate::repo::hex(name)),
    }
}

/// The hash in an `integrity` of one SHA-512, written as [`integrity_of`] writes it: with its padding, and nothing in the bits that are left.
pub(crate) fn sha512_of(integrity: &str) -> Option<Hash> {
    use base64::Engine;
    let text = integrity.strip_prefix("sha512-")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .ok()?;
    bytes.try_into().ok().map(Hash::Sha512)
}
