// SPDX-License-Identifier: Apache-2.0
//! The index of crates.io: its addresses, its word on a version, and what cargo keeps of it on this machine. It signs nothing.

use serde::Deserialize;

use super::{archive_of, bytes_of, hex_of};
use crate::packages::address::Address;
use crate::packages::cache::Files;
use crate::packages::{Hash, Host, Package, Place, Word};

/// The host of the index, and that of the archives.
pub(super) const INDEX: &str = "index.crates.io";
const ARCHIVES: &str = "static.crates.io";
/// How a file of cargo's cached index starts: the form of the file, which is 3, and that of the lines in it, which is 2.
const FORM: &[u8] = &[3, 2, 0, 0, 0];

/// crates.io, which has a word on every version and signs none.
pub(super) struct CratesIo;

impl Host for CratesIo {
    fn keys(&self) -> &[(&str, &str)] {
        &[]
    }

    fn word_at(&self, package: &Package) -> Address {
        Address {
            host: INDEX.to_owned(),
            path: format!("/{}", path_of(&package.name).unwrap_or_default()),
        }
    }

    /// In capitals: the host has nothing at an address with `%2b`.
    fn archive_at(&self, package: &Package) -> Address {
        let Package { name, version } = package;
        let version = version.replace('+', "%2B");
        Address {
            host: ARCHIVES.to_owned(),
            path: format!("/crates/{name}/{name}-{version}.crate"),
        }
    }

    /// No signature is over it.
    fn message(&self, package: &Package, hash: &Hash) -> String {
        match hash {
            Hash::Sha256(hash) => format!("{package}:{}", hex_of(hash)),
            Hash::Sha512(_) => package.to_string(),
        }
    }

    fn word(&self, package: &Package, answer: &str) -> Option<Word> {
        let lines = answer.lines();
        let lines = lines.filter_map(|line| serde_json::from_str::<Line>(line).ok());
        let mut own = lines.filter(|line| line.is_of(package));
        let line = own.next().filter(|_| own.next().is_none())?;
        Some(Word {
            reference: Ok(Hash::Sha256(bytes_of(&line.cksum)?)),
            signed: None,
            withdrawn: line.yanked,
        })
    }

    /// One that is not signed counts for nothing, since who asked for it can have been sent elsewhere.
    fn cached_word(&self, _: &Files, _: &Package) -> Option<Word> {
        None
    }

    /// Cargo keeps an archive by its name, and not by its hash: the one there can be another.
    fn cached_archive(&self, caches: &Files, package: &Package, _: &Hash) -> Option<Place> {
        archive_of(caches, package)
    }

    fn cached_as(&self, _: &Files, _: &Package) -> Option<Hash> {
        None
    }
}

/// What the index has of one version, as far as it is read.
#[derive(Debug, Deserialize)]
struct Line {
    name: String,
    vers: String,
    cksum: String,
    #[serde(default)]
    yanked: bool,
}

impl Line {
    fn is_of(&self, package: &Package) -> bool {
        self.name == package.name && self.vers == package.version
    }
}

/// The path that the index has the crate `name` at, here and at the host; `None` for a name it cannot have.
pub(super) fn path_of(name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    if !name.is_ascii() {
        return None;
    }
    Some(match name.len() {
        0 => return None,
        n @ 1..=2 => format!("{n}/{name}"),
        3 => format!("3/{}/{name}", &name[..1]),
        _ => format!("{}/{}/{name}", &name[..2], &name[2..4]),
    })
}

/// The hash that `file`, one of cargo's cached index, has for the archive of `package`. `None` when it does not have this name and version, or has it
/// twice, and when the file has another form than this:
///
/// - the bytes of [`FORM`];
/// - how the host marked what it gave, by an `etag` or a `last-modified`, and a zero;
/// - for each version its text, a zero, its line of JSON and a zero.
pub(super) fn sum_in(file: &[u8], package: &Package) -> Option<[u8; 32]> {
    let rest = file.strip_prefix(FORM)?.strip_suffix(&[0])?;
    let mut parts = rest.split(|b| *b == 0);
    let mark = parts.next()?;
    let is_mark = mark.starts_with(b"etag: ") || mark.starts_with(b"last-modified: ");
    is_mark.then_some(())?;
    let mut found = None;
    while let Some(version) = parts.next() {
        let line = parts.next()?;
        if version == package.version.as_bytes() {
            let line: Line = serde_json::from_slice(line).ok()?;
            let sum = line.is_of(package).then(|| bytes_of(&line.cksum))??;
            found.replace(sum).is_none().then_some(())?;
        }
    }
    found
}
