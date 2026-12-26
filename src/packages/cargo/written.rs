// SPDX-License-Identifier: Apache-2.0
//! `Cargo.lock` and a crate's `Cargo.toml`, as cargo writes them, and in no other form. TOML has many ways to write the same, and a line that is
//! an entry in one of them is a part of a text in another. So a file with a line that cargo does not write is not read at all.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::{CRATES_IO, bytes_of};
use crate::packages::Package;

/// Where a lockfile says that a crate is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    CratesIo,
    /// Another registry.
    Registry,
    /// A repository, or a place of a kind that is not known.
    Elsewhere,
    /// The project itself, or a path.
    Local,
}

/// What a lockfile says of one crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Locked {
    pub source: Source,
    /// The hash of its archive. Only one of a registry has any.
    pub sum: Option<[u8; 32]>,
}

/// What a lockfile has under one name and version. Cargo writes two entries where they are from two places, as for a crate of the project beside one of
/// a registry.
#[derive(Debug)]
struct Entries {
    /// The one entry, or of more the one that has a hash; `None` when that is none or two.
    one: Option<Locked>,
    is_sole: bool,
    /// How many have a hash.
    hashed: usize,
}

impl Entries {
    fn new(one: Locked) -> Entries {
        Entries {
            is_sole: true,
            hashed: usize::from(one.sum.is_some()),
            one: Some(one),
        }
    }

    fn add(&mut self, other: Locked) {
        self.is_sole = false;
        let has_hash = other.sum.is_some();
        self.hashed += usize::from(has_hash);
        if has_hash {
            self.one = Some(other);
        }
        if self.hashed != 1 {
            self.one = None;
        }
    }
}

/// The crates of a lockfile.
#[derive(Debug, Default)]
pub(super) struct Lock {
    /// By name and version.
    crates: BTreeMap<(String, String), Entries>,
    /// The names of those that are the project's own.
    locals: HashSet<String>,
    /// Those of `crates` whose archive has a hash, by that. A project can have as many that are looked for so as it has entries.
    by_sum: HashMap<[u8; 32], Vec<Package>>,
}

impl Lock {
    /// Reads `text`, which can be of any of the versions 1 to 4. `None` when any line is not as cargo writes one.
    pub(super) fn read(text: &str) -> Option<Lock> {
        // A tab, a CR and a mark of byte order are in none.
        if text.contains(|c: char| c.is_control() && c != '\n' || c == '\u{feff}') {
            return None;
        }
        let mut tables = Vec::new();
        let mut sums = HashMap::new();
        let mut table = Table::Head;
        let mut version = None;
        let mut in_list = false;
        let mut has_metadata = false;
        for line in text.split('\n') {
            if in_list {
                in_list = line != "]";
                if in_list {
                    word(line.strip_prefix(' ')?.strip_suffix(',')?)?;
                }
                continue;
            }
            match line {
                "" => continue,
                "[[package]]" | "[[patch.unused]]" => {
                    let is_unused = line != "[[package]]";
                    tables.extend(std::mem::replace(&mut table, Table::new(is_unused)).entry());
                    continue;
                }
                "[metadata]" => {
                    // A table has one place.
                    if std::mem::replace(&mut has_metadata, true) {
                        return None;
                    }
                    tables.extend(std::mem::replace(&mut table, Table::Metadata).entry());
                    continue;
                }
                _ if line.starts_with('#') => {
                    let is_first = matches!(table, Table::Head) && version.is_none();
                    is_first.then_some(())?;
                    continue;
                }
                _ => {}
            }
            let (key, value) = line.split_once(" = ")?;
            match &mut table {
                Table::Head => {
                    let is_known = key == "version" && matches!(value, "3" | "4");
                    (is_known && version.replace(value).is_none()).then_some(())?;
                }
                Table::Metadata => {
                    let key = word(key).or_else(|| is_bare(key).then_some(key))?;
                    sums.insert(key, word(value)?).is_none().then_some(())?;
                }
                Table::Entry { has, .. } => {
                    let known = ["name", "version", "source", "checksum"];
                    let known = [&known[..], &["dependencies", "replace"]].concat();
                    let key = *known.iter().find(|known| **known == key)?;
                    in_list = key == "dependencies";
                    let value = match in_list {
                        true => (value == "[").then_some(value),
                        false => word(value),
                    };
                    has.insert(key, value?).is_none().then_some(())?;
                }
            }
        }
        tables.extend(table.entry());
        if in_list {
            return None;
        }
        sums.retain(|key, _| key.starts_with("checksum "));
        // Before version 2 each hash is in a table of its own. In both places at once, cargo goes by neither.
        let has_own = tables.iter().any(|(_, has)| has.contains_key("checksum"));
        if !sums.is_empty() && (has_own || version.is_some()) {
            return None;
        }
        let mut lock = Lock::default();
        for (is_unused, has) in tables {
            let (name, version) = (*has.get("name")?, *has.get("version")?);
            // It names what the project does not use.
            if is_unused {
                continue;
            }
            let text = has.get("source").copied();
            let source = source_of(text);
            let sum = match text {
                Some(at) if !sums.is_empty() => sums
                    .get(&format!("checksum {name} {version} ({at})")[..])
                    .copied(),
                _ => has.get("checksum").copied(),
            };
            let is_registrys = matches!(source, Source::CratesIo | Source::Registry);
            let sum = sum.filter(|_| is_registrys).and_then(bytes_of);
            if source == Source::Local {
                lock.locals.insert(name.to_owned());
            }
            let one = Locked { source, sum };
            match lock.crates.entry((name.to_owned(), version.to_owned())) {
                Entry::Occupied(mut at) => at.get_mut().add(one),
                Entry::Vacant(at) => _ = at.insert(Entries::new(one)),
            }
        }
        for ((name, version), one) in &lock.crates {
            let Some(sum) = one.one.as_ref().and_then(|one| one.sum) else {
                continue;
            };
            lock.by_sum.entry(sum).or_default().push(Package {
                name: name.clone(),
                version: version.clone(),
            });
        }
        Some(lock)
    }

    /// The entry of `package`, and of more the one that has a hash; `None` when there is none, and when it is not known which.
    pub(super) fn get(&self, package: &Package) -> Option<&Locked> {
        let key = (package.name.clone(), package.version.clone());
        self.crates.get(&key)?.one.as_ref()
    }

    /// Whether it has `package` more than once: which of them a folder is, it does not say.
    pub(super) fn has_other(&self, package: &Package) -> bool {
        let key = (package.name.clone(), package.version.clone());
        self.crates.get(&key).is_some_and(|all| !all.is_sole)
    }

    /// Whether it has `package`, once or more.
    pub(super) fn has(&self, package: &Package) -> bool {
        let key = (package.name.clone(), package.version.clone());
        self.crates.contains_key(&key)
    }

    /// The entries whose archive has the hash `sum`, by name and version.
    pub(super) fn with_sum(&self, sum: &[u8; 32]) -> &[Package] {
        self.by_sum.get(sum).map_or(&[], Vec::as_slice)
    }

    /// Whether a package of the project's own has this name.
    pub(super) fn has_local(&self, name: &str) -> bool {
        self.locals.contains(name)
    }

    /// The package that belongs in a folder of crates under the name `folder`: the one with this name and version, or the newest of the name.
    /// `None` when it cannot be told which of two is newer.
    pub(super) fn named(&self, folder: &str) -> Option<Package> {
        let package = |name: &str, version: &str| Package {
            name: name.to_owned(),
            version: version.to_owned(),
        };
        let dashes = folder.match_indices('-').map(|(at, _)| at);
        let mut both = dashes.map(|at| package(&folder[..at], &folder[at + 1..]));
        if let Some(one) = both.find(|one| self.has(one)) {
            return Some(one);
        }
        let from = (folder.to_owned(), String::new());
        let all = self.crates.range(from..);
        let all = all.take_while(|((name, _), _)| name == folder);
        let mut all: Vec<_> = all
            .take(MAX_VERSIONS + 1)
            .map(|((_, version), _)| (numbers(version), &version[..]))
            .collect();
        if all.len() > MAX_VERSIONS {
            return None;
        }
        all.sort_unstable();
        let (newest, version) = all.pop()?;
        let is_sure = all.is_empty()
            || newest.is_some() && all.last().is_some_and(|(before, _)| *before != newest);
        is_sure.then(|| package(folder, version))
    }
}

/// The most versions of one crate that are told apart by their number.
const MAX_VERSIONS: usize = 256;

/// The numbers of `version`; `None` for one that is before a release, or no version.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let numbers = version.split('+').next()?.split('.');
    let numbers: Option<Vec<u64>> = numbers.map(|one| one.parse().ok()).collect();
    numbers?.try_into().ok()
}

/// Its keys, each with its text.
type Has<'a> = BTreeMap<&'static str, &'a str>;

/// The table that a line is in.
enum Table<'a> {
    Head,
    Metadata,
    Entry { is_unused: bool, has: Has<'a> },
}

impl<'a> Table<'a> {
    fn new(is_unused: bool) -> Table<'a> {
        let has = BTreeMap::new();
        Table::Entry { is_unused, has }
    }

    fn entry(self) -> Option<(bool, Has<'a>)> {
        match self {
            Table::Entry { is_unused, has } => Some((is_unused, has)),
            _ => None,
        }
    }
}

fn source_of(text: Option<&str>) -> Source {
    match text {
        None => Source::Local,
        Some(CRATES_IO) => Source::CratesIo,
        Some(at) if at.starts_with("registry+") || at.starts_with("sparse+") => Source::Registry,
        Some(_) => Source::Elsewhere,
    }
}

/// The text between the quotes that `text` is in; `None` when it has an escape, or is written in another way.
fn word(text: &str) -> Option<&str> {
    let text = text.strip_prefix('"')?.strip_suffix('"')?;
    (!text.contains(['"', '\\'])).then_some(text)
}

fn is_bare(key: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_".contains(&b);
    !key.is_empty() && key.bytes().all(plain)
}

/// The texts of the table `[package]` that are read, each when it is a plain one.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Manifest<'a> {
    pub name: Option<&'a str>,
    pub version: Option<&'a str>,
    pub readme: Option<&'a str>,
    pub license_file: Option<&'a str>,
}

impl<'a> Manifest<'a> {
    /// Reads `text`, whose first table has to be `[package]`. `None` when a line up to the end of that table could be read in two ways, when a key is
    /// there twice, and when the table is.
    pub(super) fn read(text: &'a str) -> Option<Manifest<'a>> {
        if text.contains(|c: char| c.is_control() && !"\n\t".contains(c) || c == '\u{feff}') {
            return None;
        }
        let mut lines = text.split('\n');
        let is_blank = |line: &str| line.is_empty() || line.starts_with('#');
        let first = lines.find(|line| !is_blank(line))?;
        (first == "[package]").then_some(())?;
        let mut found = Manifest::default();
        let mut met = HashSet::new();
        while let Some(line) = lines.next() {
            if is_blank(line) {
                continue;
            }
            if line.starts_with('[') {
                break;
            }
            let (key, value) = line.split_once('=')?;
            let (key, value) = (key.trim_end_matches(' '), value.trim_start_matches(' '));
            (is_bare(key) && met.insert(key)).then_some(())?;
            let long = ["\"\"\"", "'''"].into_iter();
            if let Some(quotes) = { long }.find(|quotes| value.starts_with(quotes)) {
                let mut rest = &value[quotes.len()..];
                while !ends(rest, quotes)? {
                    rest = lines.next()?;
                }
                continue;
            }
            let mut open = opened(value, 0)?;
            while open > 0 {
                open = opened(lines.next()?, open)?;
            }
            let place = match key {
                "name" => &mut found.name,
                "version" => &mut found.version,
                "readme" => &mut found.readme,
                "license-file" => &mut found.license_file,
                _ => continue,
            };
            *place = word(value);
        }
        // What follows can be a text that only looks like it, and then it is not read either.
        let is_second = |line: &str| line.trim_start().starts_with("[package]");
        (!lines.any(is_second)).then_some(found)
    }
}

/// Whether the long text that `line` is in ends with it; `None` when it ends before, or it cannot be told.
fn ends(line: &str, quotes: &str) -> Option<bool> {
    let Some(at) = line.find(quotes) else {
        return Some(false);
    };
    (at + quotes.len() == line.len() && !line[..at].ends_with('\\')).then_some(true)
}

/// How many lists and maps are open after `line`, with `open` of them before it. `None` for a text that does not end on it, a long one, a
/// comment, and one more end than there are.
fn opened(line: &str, mut open: usize) -> Option<usize> {
    let mut rest = line.chars();
    while let Some(c) = rest.next() {
        match c {
            '"' | '\'' => {
                let is_long = rest
                    .as_str()
                    .starts_with(&[c, c][..].iter().collect::<String>());
                (!is_long).then_some(())?;
                loop {
                    match rest.next()? {
                        '\\' if c == '"' => _ = rest.next()?,
                        end if end == c => break,
                        _ => {}
                    }
                }
            }
            '[' | '{' => open += 1,
            ']' | '}' => open = open.checked_sub(1)?,
            '#' => return None,
            _ => {}
        }
    }
    Some(open)
}
