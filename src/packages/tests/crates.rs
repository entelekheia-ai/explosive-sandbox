// SPDX-License-Identifier: Apache-2.0
//! An adapter shaped as cargo's, and what `cargo vendor` does with a crate. It is made up: it has no host, and reads just the lines it needs.
//! It checks nothing the engine is to check: a name goes into a path as it is.

use std::path::PathBuf;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::battery::{Body, Release, Tool, hostile_archives, packed};
use super::*;
use crate::packages::address::Address;

pub(super) const TOP: &str = "vendor";
/// Not cargo's own names, or the real adapter would find these crates too.
const LOCK: &str = "Crates.lock";
const SUMS: &str = ".crates-checksum.json";

/// As it is in the battery, or with a public host and a file that one crate takes from another. No claim of these two says that a host may be
/// asked. Those of the other two say it of every crate the lockfile has.
pub(super) struct Crates {
    is_hosted: bool,
    may_ask: bool,
    /// Whether a folder of crates is known by what is in it, as cargo's adapter has it, and not by its name.
    is_marked: bool,
}

pub(super) static CRATES: Crates = Crates {
    is_hosted: false,
    may_ask: false,
    is_marked: false,
};
pub(super) static HOSTED: Crates = Crates {
    is_hosted: true,
    may_ask: false,
    is_marked: false,
};
pub(super) static OPEN: Crates = Crates {
    is_hosted: false,
    may_ask: true,
    is_marked: false,
};
pub(super) static OPEN_HOSTED: Crates = Crates {
    is_hosted: true,
    may_ask: true,
    is_marked: false,
};

/// Its folders are those that have, right in them, a folder with [`SUMS`], and in these a crate is a folder with that file or a manifest. So the
/// project makes any folder one, by one file.
pub(super) static MARKED: Crates = Crates {
    is_hosted: false,
    may_ask: false,
    is_marked: true,
};
/// The same, with a public host that may be asked about every crate the lockfile has.
pub(super) static OPEN_MARKED: Crates = Crates {
    is_hosted: true,
    may_ask: true,
    is_marked: true,
};

/// The folders of crates by what is in them.
fn marked(look: &Look) -> BTreeSet<String> {
    let sums = look.entries().filter(|(path, _)| split(path).1 == SUMS);
    let above = sums.map(|(path, _)| split(split(path).0).0);
    above
        .filter(|above| !above.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A public host, which has a word on every crate and signs none.
struct Public;

impl Host for Public {
    fn keys(&self) -> &[(&str, &str)] {
        &[]
    }
    fn word_at(&self, _: &Files, package: &Package) -> Address {
        Address {
            host: "public.example".to_owned(),
            path: format!("/{}", package.name),
            query: None,
        }
    }
    fn archive_at(&self, package: &Package) -> Address {
        self.word_at(&files(&[]), package)
    }
    fn message(&self, package: &Package, _: &Hash) -> String {
        package.to_string()
    }
    /// The name, the version and the hash, with a blank between them.
    fn word(&self, package: &Package, answer: &str) -> Option<Word> {
        let sum = answer.strip_prefix(&format!("{} {} ", package.name, package.version)[..])?;
        Some(Word {
            reference: Ok(Hash::Sha256(bytes_of(sum)?)),
            signed: None,
            withdrawn: false,
        })
    }
    fn cached_word(&self, _: &Files, _: &Package) -> Option<Word> {
        None
    }
    fn cached_archive(&self, _: &Files, _: &Package, _: &Hash) -> Option<Place> {
        None
    }
    fn cached_as(&self, _: &Files, _: &Package) -> Option<Hash> {
        None
    }
}

impl Adapter for Crates {
    fn name(&self) -> &'static str {
        "crates"
    }
    fn manifest(&self) -> &'static str {
        "Cargo.toml"
    }
    fn caches(&self) -> Vec<Option<PathBuf>> {
        Vec::new()
    }
    fn is_package(&self, package: &Package) -> bool {
        super::battery::is_plain_name(package)
    }
    fn tops(&self, look: &Look) -> Result<Vec<String>, Incomplete> {
        Ok(match self.is_marked {
            true => marked(look).into_iter().collect(),
            false => super::battery::folders_named(look, TOP),
        })
    }
    fn project<'a>(&'a self, look: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete> {
        Ok(Box::new(Vendored(
            look,
            self.may_ask,
            self.is_marked.then(|| marked(look)),
        )))
    }
    fn wants(&self) -> Wants {
        Wants {
            sha256: true,
            ..Wants::default()
        }
    }
    /// Without git's own two files, wherever they are, and with the list of hashes that cargo adds.
    fn layouts<'a>(&'a self, archive: &'a Archive) -> Layouts<'a> {
        let mut files = archive.files().clone();
        files.retain(|path, _| !is_left_out(path));
        let sum = |file: &archive::File| hex_of(file.sha256().unwrap());
        let each = files.iter().map(|(path, file)| (path.clone(), sum(file)));
        let Hash::Sha256(whole) = archive.hash() else {
            return Box::new(std::iter::empty());
        };
        let sums = sums(each.collect(), &hex_of(whole));
        files.insert(
            SUMS.to_owned(),
            archive::File::made(sums.as_bytes()).unwrap(),
        );
        Box::new(std::iter::once(Layout(files)))
    }
    fn lockfile(&self, name: &str) -> Option<&'static str> {
        (folded(name) == folded(LOCK)).then_some(LOCK)
    }
    fn swap(&self) -> Option<&'static Swap> {
        const SWAP: Swap = Swap {
            name: "zebra",
            path: "lib/okapi",
            from: "quagga",
        };
        self.is_hosted.then_some(&SWAP)
    }
    fn host(&self) -> Option<&dyn Host> {
        self.is_hosted.then_some(&Public)
    }
}

fn is_left_out(path: &str) -> bool {
    matches!(split(path).1, ".gitignore" | ".gitattributes")
}

fn sums(files: BTreeMap<String, String>, whole: &str) -> String {
    json!({"files": files, "package": whole}).to_string()
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The text of `key` in the lines of a table, up to the next one.
fn value(table: &str, key: &str) -> Option<String> {
    let lines = table
        .lines()
        .skip(1)
        .take_while(|line| !line.starts_with('['));
    let mut pairs = lines.filter_map(|line| line.split_once(" = "));
    let (_, text) = pairs.find(|(name, _)| *name == key)?;
    serde_json::from_str(text).ok()
}

/// The project, whether a host may be asked about what its lockfile has, and the folders of crates when they are not known by name.
struct Vendored<'a>(&'a Look<'a>, bool, Option<BTreeSet<String>>);

impl Vendored<'_> {
    /// The packages of the lockfile beside the folder that `folder` is in, with their hashes.
    fn locked(&self, folder: &str) -> Vec<(Package, String)> {
        let above = split(split(folder).0).0;
        let path = super::battery::join(above, LOCK);
        let text = self.0.text(&path, 1 << 20).unwrap_or_default();
        let tables = text.split("[[package]]").skip(1).map(|table| {
            let name = value(table, "name")?;
            let version = value(table, "version")?;
            Some((Package { name, version }, value(table, "checksum")?))
        });
        tables.flatten().collect()
    }
}

impl Project for Vendored<'_> {
    fn packages(&self) -> Vec<String> {
        let Some(marked) = &self.2 else {
            return super::battery::folders_in(self.0, TOP);
        };
        let own = self.0.entries().filter(|(path, _)| {
            let is = |name| self.0.kind(&format!("{path}/{name}")).is_some();
            marked.contains(split(path).0) && (is(SUMS) || is("Cargo.toml"))
        });
        own.map(|(path, _)| path.to_owned()).collect()
    }
    fn holds(&self, path: &str) -> bool {
        match &self.2 {
            Some(marked) => marked.contains(path),
            None => split(path).1 == TOP,
        }
    }
    fn named<'b>(&self, folder: &'b str) -> Option<&'b str> {
        Some(split(folder).1)
    }
    fn beside(
        &self,
        packages: &BTreeSet<String>,
        _: &dyn Fn() -> bool,
    ) -> Result<Beside, Incomplete> {
        let Some(marked) = &self.2 else {
            return Ok(super::battery::all_loose(self.0, TOP, packages));
        };
        let loose = self.0.entries().map(|(path, _)| path);
        let loose =
            loose.filter(|path| marked.contains(split(path).0) && !packages.contains(*path));
        Ok(Beside {
            loose: loose.map(str::to_owned).collect(),
            ..Beside::default()
        })
    }
    /// By what the manifest says when the lockfile has that, else by the folder's name.
    fn claim(&self, folder: &str) -> Claim {
        let text = self.0.text(&format!("{folder}/Cargo.toml"), 1 << 20);
        let declared = text.and_then(|text| {
            let name = value(&text, "name")?;
            let version = value(&text, "version")?;
            Some(Package { name, version })
        });
        let locked = self.locked(folder);
        let path = super::battery::join(split(split(folder).0).0, LOCK);
        let is_named = |p: &Package| p.name == split(folder).1;
        let own = locked
            .iter()
            .find(|(package, _)| Some(package) == declared.as_ref())
            .or_else(|| locked.iter().find(|(package, _)| is_named(package)));
        let mut doubts = Vec::new();
        if own.is_none() {
            doubts.push(PackageDoubt::NotInLockfile);
        }
        if !declared.as_ref().is_some_and(is_named) {
            doubts.push(PackageDoubt::OtherName);
        }
        let reference = own.and_then(|(package, sum)| {
            Some(Reference::Archive {
                package: package.clone(),
                at: Place::Cache(0, format!("{}-{}.crate", package.name, package.version)),
                hash: Hash::Sha256(bytes_of(sum)?),
                integrity: format!("sha256:{sum}"),
            })
        });
        Claim {
            lockfile: own.map(|(package, _)| package.clone()),
            declared,
            ask: match own.filter(|_| self.1) {
                Some((package, _)) => Ok(package.clone()),
                None => Err(NotAsked::NoEvidence),
            },
            ask_as_reference: None,
            at_host: false,
            doubts,
            reference,
            from_host: false,
            lock: own.and_then(|(package, sum)| {
                Some(Lock {
                    path,
                    package: package.clone(),
                    hash: Hash::Sha256(bytes_of(sum)?),
                })
            }),
        }
    }
}

fn bytes_of(hex: &str) -> Option<[u8; 32]> {
    let digit = |n: usize| u8::from_str_radix(hex.get(2 * n..2 * n + 2)?, 16).ok();
    let bytes: Option<Vec<u8>> = (0..32).map(digit).collect();
    bytes?.try_into().ok()
}

impl Tool for Crates {
    fn adapter(&self) -> &'static dyn Adapter {
        match (self.is_marked, self.is_hosted, self.may_ask) {
            (true, _, false) => &MARKED,
            (true, _, true) => &OPEN_MARKED,
            (false, false, false) => &CRATES,
            (false, true, false) => &HOSTED,
            (false, false, true) => &OPEN,
            (false, true, true) => &OPEN_HOSTED,
        }
    }
    fn top(&self) -> &'static str {
        TOP
    }
    fn lock(&self) -> &'static str {
        LOCK
    }
    fn manifest(&self, package: &Package) -> String {
        let (name, version) = (json!(package.name), json!(package.version));
        format!("[package]\nname = {name}\nversion = {version}\n")
    }
    fn pack(&self, one: &Release) -> Vec<u8> {
        packed("zebra-1.0.0", &one.files)
    }
    fn hash(&self, bytes: &[u8]) -> String {
        hex_of(&Sha256::digest(bytes))
    }
    fn place(&self, package: &Package, _: &[u8]) -> String {
        format!("{}-{}.crate", package.name, package.version)
    }
    fn made(&self, one: &Release, bytes: &[u8]) -> Vec<(String, Body)> {
        let mut files = one.files.clone();
        files.retain(|(path, body)| !is_left_out(path) && !matches!(body, Body::Link(_)));
        let sum = |body: &Body| self.hash(body.text().as_bytes());
        let each = files.iter().map(|(path, body)| (path.clone(), sum(body)));
        let sums = sums(each.collect(), &self.hash(bytes));
        files.push((SUMS.to_owned(), Body::File(sums)));
        files
    }
    fn locked(&self, all: &[(&str, &Package, String)]) -> String {
        let table = |(_, package, sum): &(&str, &Package, String)| {
            let (name, version, sum): (Value, Value, Value) =
                (json!(package.name), json!(package.version), json!(sum));
            format!("\n[[package]]\nname = {name}\nversion = {version}\nchecksum = {sum}\n")
        };
        format!("version = 4\n{}", all.iter().map(table).collect::<String>())
    }
    /// Nobody can be asked about them, or may be.
    fn step(&self, _: bool) -> Option<&'static str> {
        Some("locked")
    }
    fn without_hash(&self, text: &str, bytes: &[u8]) -> [String; 2] {
        use sha1_checked::Digest;
        let sha1 = hex_of(&sha1_checked::Sha1::digest(bytes));
        [String::new(), format!("checksum = \"{sha1}\"\n")].map(|line| {
            let own = format!("checksum = \"{}\"\n", self.hash(bytes));
            assert!(text.contains(&own));
            text.replace(&own, &line)
        })
    }
    fn hostile(&self, good: &Release) -> Vec<(&'static str, Vec<u8>)> {
        hostile_archives("zebra-1.0.0", good)
    }
}
