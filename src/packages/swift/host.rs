// SPDX-License-Identifier: Apache-2.0
//! The hosts of git: which repository an address is, where SwiftPM keeps it on this machine, and what its host says of a version. None signs anything.

use sha2::{Digest, Sha256};

use super::CACHE;
use crate::packages::address::{Address, Query};
use crate::packages::cache::Files;
use crate::packages::{Hash, Host, Package, Place, Word};
use crate::repo::id_of;
use crate::stage::tree::{Id, split};

/// The most bytes read of the settings of a repository. SwiftPM's have some 400.
const MAX_CONFIG: u64 = 16 << 10;

/// A repository at a plain address over HTTPS: a host in lowercase, with no port and no user, and a path of plain steps with nothing written as `%XX`. Of any
/// other address it is not known here how SwiftPM reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Repository<'a> {
    /// The host and the path, without `.git`.
    pub name: &'a str,
    /// The last step of the path, without `.git`: the folder in `checkouts`.
    pub base: &'a str,
}

impl<'a> Repository<'a> {
    /// The one at `address`.
    pub(super) fn at(address: &'a str) -> Option<Repository<'a>> {
        let whole = address.strip_prefix("https://")?;
        let name = whole.strip_suffix(".git").unwrap_or(whole);
        Repository::named(name)
    }

    /// The one with this name.
    pub(super) fn named(name: &'a str) -> Option<Repository<'a>> {
        let (host, path) = name.split_once('/')?;
        let base = split(name).1;
        // SwiftPM takes `.git` off the end once in the one place and by any case in the other.
        let ends = base.len().checked_sub(4).and_then(|at| base.get(at..));
        let is_plain = !ends.is_some_and(|end| end.eq_ignore_ascii_case(".git"))
            && !name.contains(['%', '@'])
            && address(host, path).url().is_some();
        is_plain.then_some(Repository { name, base })
    }

    /// Where SwiftPM's cache has it: by the last step, and by a hash of the name in lowercase and the scheme.
    pub(super) fn folder(&self) -> String {
        let hash = Sha256::digest(format!("{}_https", self.name.to_ascii_lowercase()));
        let hash: String = hash[..4].iter().map(|b| format!("{b:02x}")).collect();
        format!("repositories/{}-{hash}", self.base)
    }
}

fn address(host: &str, path: &str) -> Address {
    Address {
        host: host.to_owned(),
        path: format!("/{path}/info/refs"),
        query: Some(Query::UploadPack),
    }
}

/// The folder in SwiftPM's cache of the repository with this name, and the address that SwiftPM made it from; `None` when it is not there, or its settings
/// are not as SwiftPM's git writes them, or it is of an address with another name.
pub(super) fn cached(caches: &Files, name: &str) -> Option<(String, String)> {
    let folder = Repository::named(name)?.folder();
    let config = caches.read(CACHE, &format!("{folder}/config"), MAX_CONFIG)?;
    let address = origin(std::str::from_utf8(&config).ok()?)?;
    (Repository::at(address)?.name == name).then(|| (folder, address.to_owned()))
}

/// The address in `config` of what the repository was made from. Each line is the whole name of a section that SwiftPM's git writes, or a tab, a key, ` = `
/// and a value. `None` for any other line, any other section and any other key of `origin`, each of which can take in another file or change an address, and
/// when a section or the address is there twice.
pub(super) fn origin(config: &str) -> Option<&str> {
    const ORIGIN: &str = "[remote \"origin\"]";
    const SECTIONS: [&str; 2] = ["[core]", ORIGIN];
    /// Any other can have git ask elsewhere, or by another program.
    const KEYS: [&str; 4] = ["url", "fetch", "mirror", "tagOpt"];
    let mut left = SECTIONS.to_vec();
    let mut is_origin = false;
    let mut found = None;
    for line in config.lines() {
        // Git reads more than one section on one line, so this is no matter of how it starts and ends.
        if line.starts_with('[') {
            left.swap_remove(left.iter().position(|section| *section == line)?);
            is_origin = line == ORIGIN;
            continue;
        }
        let (key, value) = line.strip_prefix('\t')?.split_once(" = ")?;
        let is_key = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
        if !key.bytes().all(is_key) || value.contains(['\\', '"', '#', ';']) {
            return None;
        }
        let is_known = KEYS.iter().any(|known| key.eq_ignore_ascii_case(known));
        if is_origin && !is_known {
            return None;
        }
        if is_origin && key.eq_ignore_ascii_case("url") && found.replace(value).is_some() {
            return None;
        }
    }
    found
}

/// The host of each package's own address.
pub(super) struct GitHost;

impl Host for GitHost {
    fn keys(&self) -> &[(&str, &str)] {
        &[]
    }

    /// As SwiftPM asked it, with `.git` or without: some hosts have an answer at the one alone.
    fn word_at(&self, caches: &Files, package: &Package) -> Address {
        let known = cached(caches, &package.name).map(|(_, address)| address);
        let whole = known.as_deref().and_then(|at| at.strip_prefix("https://"));
        let (host, path) = whole
            .unwrap_or(&package.name)
            .split_once('/')
            .unwrap_or_default();
        address(host, path)
    }

    /// Nowhere: no commit is fetched, and this is no address.
    fn archive_at(&self, _: &Package) -> Address {
        Address {
            host: String::new(),
            path: String::new(),
            query: None,
        }
    }

    /// No signature is over it.
    fn message(&self, package: &Package, _: &Hash) -> String {
        package.to_string()
    }

    /// The commit of the version's tag.
    fn word(&self, package: &Package, answer: &str) -> Option<Word> {
        Some(Word {
            reference: Ok(Hash::Commit(commit_of(answer, &package.version)?)),
            signed: None,
            withdrawn: false,
        })
    }

    fn cached_word(&self, _: &Files, _: &Package) -> Option<Word> {
        None
    }

    fn cached_archive(&self, caches: &Files, package: &Package, hash: &Hash) -> Option<Place> {
        matches!(hash, Hash::Commit(_)).then_some(())?;
        let (at, _) = cached(caches, &package.name)?;
        Some(Place::Cache(CACHE, at))
    }

    fn cached_as(&self, caches: &Files, package: &Package) -> Option<Hash> {
        let (at, _) = cached(caches, &package.name)?;
        let tags = tags_of(&package.version).into_iter();
        let tags: Vec<_> = tags.map(|tag| format!("refs/tags/{tag}")).collect();
        caches.reference(CACHE, &at, &tags).map(Hash::Commit)
    }
}

/// The tags that SwiftPM reads as `version`, the one it takes first when there are more: the one with most numbers, and of two such the one without `v`. None for what
/// is no version, as a commit.
fn tags_of(version: &str) -> Vec<String> {
    if !crate::packages::cargo::is_version(version) {
        return Vec::new();
    }
    let end = version.find(['-', '+']).unwrap_or(version.len());
    let (numbers, rest) = version.split_at(end);
    let short = numbers
        .strip_suffix(".0")
        .map(|short| format!("{short}{rest}"));
    let each = [Some(version.to_owned()), short].into_iter().flatten();
    each.flat_map(|tag| [tag.clone(), format!("v{tag}")])
        .collect()
}

/// The commit that `answer`, the references of a repository as git's host lists them, has for `version`: that of its tag ([`tags_of`]), and of an annotated one the commit it is of.
///
/// `None` when it has none, when it has a reference of one of these tags twice, and when it has another that SwiftPM can have taken for the same version: one of
/// them for a version of Swift alone, as `1.0.0@swift-5`, or with something else after a plus, which to SwiftPM makes no other version. `None` too when the answer is not to the last byte the lines of git, each with its length.
pub(super) fn commit_of(answer: &str, version: &str) -> Option<Id> {
    let tags = tags_of(version);
    let plain = tags_of(version.split('+').next()?);
    // Of each tag its own object, and the commit that an annotated one is of.
    let mut found: Vec<[Option<Id>; 2]> = vec![[None; 2]; tags.len()];
    let mut lines = Lines(answer);
    (lines.next()? == Line::Text("# service=git-upload-pack")).then_some(())?;
    (lines.next()? == Line::End).then_some(())?;
    let mut is_first = true;
    loop {
        let line = match lines.next()? {
            Line::End => break,
            Line::Text(line) => line,
        };
        // The first has what the host can do after its name.
        let line = match line.split_once('\0') {
            Some((line, _)) if is_first => line,
            None if !is_first => line,
            _ => return None,
        };
        is_first = false;
        let (id, name) = line.split_once(' ')?;
        let id = id_of(id)?;
        let Some(name) = name.strip_prefix("refs/tags/") else {
            continue;
        };
        let (name, place) = match name.strip_suffix("^{}") {
            Some(name) => (name, 1),
            None => (name, 0),
        };
        if let Some(nth) = tags.iter().position(|tag| tag == name) {
            if found[nth][place].replace(id).is_some() {
                return None;
            }
            continue;
        }
        let is_same =
            |rest: &str| rest.is_empty() || rest.starts_with('+') || rest.starts_with("@swift-");
        if plain
            .iter()
            .any(|tag| name.strip_prefix(&tag[..]).is_some_and(is_same))
        {
            return None;
        }
    }
    if !lines.0.is_empty() {
        return None;
    }
    let [tag, of] = found.into_iter().find(|[tag, _]| tag.is_some())?;
    of.or(tag)
}

/// The lines of an answer, each with its length before it in four digits.
struct Lines<'a>(&'a str);

#[derive(PartialEq, Eq)]
enum Line<'a> {
    Text(&'a str),
    /// The end of a part, which has the length zero.
    End,
}

impl<'a> Lines<'a> {
    /// `None` for one that is cut, that has another length than it says or no end of a line, or whose length is not written so.
    fn next(&mut self) -> Option<Line<'a>> {
        let digits = self.0.get(..4)?;
        let is_digit = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        digits.bytes().all(is_digit).then_some(())?;
        let size = usize::from_str_radix(digits, 16).ok()?;
        if size == 0 {
            self.0 = &self.0[4..];
            return Some(Line::End);
        }
        let line = self.0.get(4..size)?.strip_suffix('\n')?;
        self.0 = &self.0[size..];
        (!line.contains('\n')).then_some(Line::Text(line))
    }
}
