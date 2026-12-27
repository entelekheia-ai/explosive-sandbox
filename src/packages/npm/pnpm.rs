// SPDX-License-Identifier: Apache-2.0
//! What pnpm writes: its lockfile, the scripts it makes of commands, and what says which registry it installed from.

mod shape;

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use crate::spec::passes_tests;

use super::signatures::{REGISTRY, is_version};
use super::{MAX_ENTRIES, Package, folded};
use shape::Value;

/// The lockfile. As npm's, the nearest one above a package's outermost `node_modules` speaks for it.
pub(crate) const LOCK: &str = "pnpm-lock.yaml";
/// What pnpm keeps of an installation, in the `node_modules` it is in.
pub(crate) const MODULES_FILE: &str = ".modules.yaml";

/// What a lockfile says.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Lock {
    /// The packages, as `name@version`, that came from the registry pnpm goes to for their name: it writes no address for
    /// these, whichever registry that is. Each with the hash of its archive. One of a lockfile that is not read by its shape is a guess, which
    /// is enough to compare a package with, and to say that it was asked for before.
    pub packages: HashMap<String, String>,
    /// The names a package is installed under that are not its own, each with the package.
    pub aliases: HashSet<(String, String)>,
    /// Every package it has, with the hash of the one archive it asks for; `None` for one with no such hash, with two, that is installed
    /// with a patch, or that version 9 has no entry for in `snapshots`, where it has what is installed. All of it is `None` when the lockfile is not, to its last line, as pnpm writes it: it then vouches for no package.
    pub archives: Option<HashMap<String, Option<String>>>,
    /// The folders it is the lockfile of, from its own, which is `.`: each [`folded`], and as it is written.
    pub importers: HashMap<String, String>,
    /// What each folder and each package has under a name: every package, as `name@version`, that some entry of it has there, as one with
    /// other peers can have another. An empty one stands for what is no version, as a folder, of which nothing can be told.
    pub needs: HashMap<Holder, Needs>,
}

/// What one holder has, by the name it has it under. Its key is held once, however much it needs: a lockfile can give it any length.
pub(crate) type Needs = HashMap<String, BTreeSet<String>>;

/// Who has a package installed for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Holder {
    /// A folder of the lockfile, as it writes it.
    Folder(String),
    /// A package, as its folder in pnpm's store starts ([`holder_in`]).
    Package(String),
}

impl Lock {
    /// Whether it is the lockfile of `folder`, the one that holds the packages, as it is from the lockfile's own, empty for that one: a folder that it
    /// has. Its own is one when it has any: pnpm keeps the packages of all of them beside the lockfile, and writes no `.` where that folder has no manifest.
    pub(crate) fn is_of(&self, folder: &str) -> bool {
        if folder.is_empty() {
            return !self.importers.is_empty();
        }
        let of = self.importers.get(&folded(folder));
        of.is_some_and(|is| is == folder)
    }
}

/// Reads the lockfile `text`; `None` for one of another version than those known. `room` is how many needs the lockfiles of a project may still
/// have together, and one that has more vouches for no package.
///
/// A project writes it, with keys of any length. So a key is hashed and copied once, and never for a line below it.
pub(crate) fn locked(text: &str, room: &mut usize) -> Option<Lock> {
    let version = text.lines().next()?.strip_prefix("lockfileVersion: ")?;
    if !matches!(plain(version), "9.0" | "6.0" | "6.1") {
        return None;
    }
    Some(by_shape(text, room).unwrap_or_else(|| Lock {
        packages: by_line(text),
        ..Lock::default()
    }))
}

/// The hash in a `resolution` that has nothing else.
fn hash_in(resolution: &str) -> Option<String> {
    let hash = resolution.strip_prefix("{integrity: sha512-")?;
    let hash = hash.strip_suffix('}')?;
    let is_hash = |b: u8| b.is_ascii_alphanumeric() || b"+/=".contains(&b);
    hash.bytes().all(is_hash).then(|| format!("sha512-{hash}"))
}

/// Reads a lockfile as pnpm does; `None` for one with a line that pnpm does not write.
fn by_shape<'a>(text: &'a str, room: &mut usize) -> Option<Lock> {
    // What an entry of `packages` has: its hash, and whether it says of itself what its key is to say.
    let mut entries: Vec<(&str, (Option<String>, bool))> = Vec::new();
    let mut patched: HashSet<&str> = HashSet::new();
    let (mut aliases, mut version, mut is_whole) = (HashSet::new(), None, true);
    let (mut importers, mut has_importers) = (HashMap::new(), false);
    let mut installed: HashSet<&str> = HashSet::new();
    let is_group = |key: &str| {
        matches!(
            key,
            "dependencies" | "devDependencies" | "optionalDependencies"
        )
    };
    let mut alias = |name: &str, to: &str| {
        // Another package than one of the name has the name before the version.
        let to = package(to);
        if to.rfind('@').is_some_and(|at| at > 0) {
            aliases.insert((name.to_owned(), to.to_owned()));
        }
    };
    let mut needs: Vec<(&str, bool, Needs)> = Vec::new();
    let mut need = |holder: &'a str, is_folder: bool, name: &str, to: &str| {
        let Some(left) = room.checked_sub(1) else {
            return false;
        };
        *room = left;
        let to = package(to);
        let full = match to.rfind('@').is_some_and(|at| at > 0) {
            true => to.to_owned(),
            false => format!("{name}@{to}"),
        };
        let is_plain = { full.rsplit_once('@') }.is_some_and(|(_, version)| is_version(version));
        let full = if is_plain { full } else { String::new() };
        // The lines of one holder come together, and are told by where its key is in the text: to read it for each would cost its length.
        if !{ needs.last() }.is_some_and(|(last, ..)| std::ptr::eq(*last, holder)) {
            needs.push((holder, is_folder, Needs::new()));
        }
        let of = needs.last_mut().map(|(.., of)| of);
        of.into_iter()
            .for_each(|of| _ = of.entry(name.to_owned()).or_default().insert(full.clone()));
        true
    };
    // Notes what a line says is needed, and whether there is room for it.
    let mut fits = |path: &[&'a str], value: Value| match (path, value) {
        (["importers", folder, group, name, "version"], Value::Word(to)) if is_group(group) => {
            need(folder, true, name, to)
        }
        ([group, name, "version"], Value::Word(to)) if is_group(group) => need(".", true, name, to),
        (["snapshots" | "packages", key, group, name], Value::Word(to)) if is_group(group) => {
            need(key, false, name, to)
        }
        _ => true,
    };
    shape::read(text, &mut |path, value| match (path, value) {
        _ if !fits(path, value) => is_whole = false,
        (["lockfileVersion"], Value::Word(word)) => version = Some(word),
        // A section on one line has nothing in it.
        ([section @ ("packages" | "importers" | "snapshots" | "patchedDependencies")], value) => {
            is_whole &= matches!(value, Value::Open | Value::Inline("{}"));
            has_importers |= *section == "importers";
        }
        // Each of these costs more than its line.
        (["importers", _], _) if importers.len() >= MAX_ENTRIES => is_whole = false,
        (["snapshots", _], _) if installed.len() >= MAX_ENTRIES => is_whole = false,
        (["importers", key], _) => _ = importers.insert(folded(key), (*key).to_owned()),
        (["snapshots", key], _) if !key.starts_with('/') => _ = installed.insert(package(key)),
        (["patchedDependencies", key], _) => {
            patched.insert(name_of(key));
        }
        (["packages", _], _) if entries.len() >= MAX_ENTRIES => is_whole = false,
        // No map has a key twice, so each is a new one.
        (["packages", key], _) => entries.push((key, (None, false))),
        (["packages", _, field], value) => {
            // Its key was the last one met.
            let Some((_, entry)) = entries.last_mut() else {
                return;
            };
            match (*field, value) {
                ("resolution", Value::Inline(text)) => entry.0 = hash_in(text),
                ("name" | "version" | "id", _) => entry.1 = true,
                _ => {}
            }
        }
        (["importers", _, group, name, "version"], Value::Word(to))
        | ([group, name, "version"], Value::Word(to))
        | (["snapshots", _, group, name], Value::Word(to))
            if is_group(group) =>
        {
            alias(name, to);
        }
        _ => {}
    })?;
    let is_six = version? != "9.0";
    is_whole.then_some(())?;
    if is_six && !has_importers {
        // It then has the packages of its own folder alone, beside `packages`.
        importers.insert(".".to_owned(), ".".to_owned());
    }
    // What is said once, or the same each time.
    let add =
        |all: &mut HashMap<_, _>, of: &str, hash: Option<String>| match all.entry(of.to_owned()) {
            Entry::Vacant(at) => _ = at.insert(hash),
            Entry::Occupied(mut at) if *at.get() != hash => _ = at.insert(None),
            Entry::Occupied(_) => {}
        };
    let (mut packages, mut archives) = (HashMap::new(), HashMap::new());
    for (key, (hash, is_told)) in entries {
        // Version 9 has a package once, whatever its peers are. Version 6 has it for each set of them.
        let is_key = key.starts_with('/') == is_six && (is_six || !key.contains('('));
        let of = package(key);
        let is_installed = is_six || installed.contains(of);
        let is_patched = patched.contains(name_of(of));
        add(&mut packages, of, hash.clone());
        add(
            &mut archives,
            of,
            hash.filter(|_| is_key && is_installed && !is_told && !is_patched),
        );
    }
    let mut held: HashMap<Holder, Needs> = HashMap::new();
    for (key, is_folder, of) in needs {
        let holder = match is_folder {
            true => Holder::Folder(key.to_owned()),
            false => Holder::Package(package(key).replace('/', "+")),
        };
        let all = held.entry(holder).or_default();
        for (name, to) in of {
            all.entry(name).or_default().extend(to);
        }
    }
    let known = packages.into_iter();
    Some(Lock {
        packages: known.filter_map(|(of, hash)| Some((of, hash?))).collect(),
        aliases,
        archives: Some(archives),
        importers,
        needs: held,
    })
}

/// The packages in a lockfile that is not as pnpm writes it, with their hashes: any line that looks like one says so.
fn by_line(text: &str) -> HashMap<String, String> {
    let mut packages = HashMap::new();
    let (mut section, mut of) = ("", "");
    for line in text.lines().filter(|line| !line.is_empty()) {
        let inner = line.trim_start();
        let Some((key, value)) = inner
            .split_once(": ")
            .or(inner.strip_suffix(':').map(|k| (k, "")))
        else {
            continue;
        };
        let (key, value) = (plain(key), plain(value));
        if inner.len() == line.len() {
            section = key;
        } else if value.is_empty() {
            of = key;
        } else if section == "packages"
            && key == "resolution"
            && let Some(hash) = hash_in(value)
        {
            // The first one counts.
            packages.insert(package(std::mem::take(&mut of)).to_owned(), hash);
        }
    }
    packages
}

/// A word without the quotes it can have.
fn plain(word: &str) -> &str {
    word.trim().trim_matches(['\'', '"'])
}

/// The name in `text`, a package with its version, a range or nothing after it. A scope starts with the same sign as these.
fn name_of(text: &str) -> &str {
    let mut signs = text.match_indices('@').filter(|(at, _)| *at > 0);
    signs.next().map_or(text, |(at, _)| &text[..at])
}

/// A package without what the lockfile says of its peers. Version 6 starts it with a slash.
fn package(text: &str) -> &str {
    let text = text.strip_prefix('/').unwrap_or(text);
    text.split('(').next().unwrap_or(text)
}

/// Whether `step` is the folder of pnpm's store that `package` belongs in: its name with each slash as a plus, and its version. After an underscore
/// come its peers, or a hash. A name too long for pnpm is cut, and then says nothing. One that has the hash of a patch is not the folder of
/// the package as it was published; where that is cut off, the lockfile still has the patch ([`Lock::archives`]).
pub(crate) fn is_kept_in(step: &str, package: &Package) -> bool {
    let own = package.to_string().replace('/', "+");
    let rest = step.strip_prefix(&own);
    rest.is_some_and(|rest| {
        rest.is_empty() || rest.starts_with('_') && !rest.contains("_patch_hash=")
    })
}

/// The package that `step`, a folder of pnpm's store, is of, with each slash as a plus. One whose name was cut is of none that a lockfile has.
pub(crate) fn holder_in(step: &str) -> &str {
    let mut signs = step.match_indices('@').filter(|(at, _)| *at > 0);
    let Some((sign, _)) = signs.next() else {
        return step;
    };
    // No version has an underscore, and a name can.
    let end = step[sign..].find('_').map_or(step.len(), |at| sign + at);
    &step[..end]
}

/// The registries pnpm installed from, as its versions to 11.22 keep them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Registries {
    /// Whether the one for each scope is the public one, the one for all other names under `default`.
    public: BTreeMap<String, bool>,
}

impl Registries {
    /// Reads what pnpm keeps of an installation. One that says nothing of a registry speaks for no name.
    pub(crate) fn read(text: &str) -> Registries {
        let mut public = BTreeMap::new();
        let depth = |line: &str| line.len() - line.trim_start().len();
        let is_start = |line: &&str| {
            matches!(
                line.trim().trim_end_matches('{').trim(),
                "registries:" | "\"registries\":"
            )
        };
        let mut lines = text.lines().skip_while(|line| !is_start(line));
        let start = lines.next().map_or(0, depth);
        for line in lines.take_while(|line| depth(line) > start) {
            if let Some((scope, address)) = line.split_once(": ") {
                let address = plain(address.trim().trim_end_matches(','));
                let is_public = address.trim_end_matches('/') == REGISTRY;
                public.insert(plain(scope).to_ascii_lowercase(), is_public);
            }
        }
        Registries { public }
    }

    /// Whether the package `name` came from the public registry. Any other could be private, and is not to be told to it.
    pub(crate) fn has_public(&self, name: &str) -> bool {
        let scope = name
            .split_once('/')
            .map(|(scope, _)| scope.to_ascii_lowercase());
        let own = scope.and_then(|scope| self.public.get(&scope));
        *own.or_else(|| self.public.get("default")).unwrap_or(&false)
    }
}

/// Where pnpm keeps what the public registry said of a package, in its cache: a folder for each registry, and the end of the file's name.
/// Those of version 10, then of 11 and 12. What it needs more of, as of a package for some machines, is in the folders called full.
const RECORDS: &[(&str, &str)] = &[
    ("metadata-v1.3/registry.npmjs.org", "json"),
    ("metadata-full-v1.3/registry.npmjs.org", "json"),
    ("v11/metadata/registry.npmjs.org", "jsonl"),
    ("v11/metadata-full/registry.npmjs.org", "jsonl"),
    ("v11/metadata/https%3A+registry.npmjs.org", "jsonl"),
    ("v11/metadata-full/https%3A+registry.npmjs.org", "jsonl"),
    ("v12/metadata/https%3A+registry.npmjs.org", "jsonl"),
    ("v12/metadata-full/https%3A+registry.npmjs.org", "jsonl"),
];

/// The files in pnpm's cache that can have what the public registry said of the package `name`. One that has the hash the
/// lockfile gives says that the package is there, and that the registry was asked for it before. A later version keeps nothing else that
/// tells the registry when the one for all names is another.
pub(crate) fn records(name: &str) -> impl Iterator<Item = String> {
    let file = move |(folder, end): &(&str, &str)| format!("{folder}/{name}.{end}");
    RECORDS.iter().map(file)
}

/// pnpm's cache of this user.
pub(crate) fn cache() -> Option<PathBuf> {
    let own = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let own = own.or_else(|| Some(std::env::home_dir()?.join("Library/Caches")));
    own.map(|dir| dir.join("pnpm"))
        .filter(|path| path.is_absolute())
}

/// What a script pnpm makes for a command does.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Script<'a> {
    /// The file it runs, from the folder the script is in.
    pub target: &'a str,
    /// The folders where Node looks for more, from that folder too; none when it names them whole.
    pub folders: Vec<String>,
}

/// Reads the script `text`; `None` for one that is not as a known version of pnpm writes it.
///
/// What is the project's in it, the folders, the target and the comment that ends it, is taken out and judged, and the rest is known by its
/// hash, to the last character ([`KNOWN`]).
pub(crate) fn script(text: &str) -> Option<Script<'_>> {
    script_of(text, &|hash| KNOWN.iter().any(|(known, _)| *known == hash))
}

fn script_of<'a>(text: &'a str, is_known: &dyn Fn(&str) -> bool) -> Option<Script<'a>> {
    // Marks of what was taken out.
    if text.contains(['\u{1}', '\u{2}', '\u{3}']) {
        return None;
    }
    let is_plain = |text: &str| {
        !text.is_empty()
            && !text.contains(['"', '\'', '$', '`', '\\'])
            && !text.contains(char::is_control)
    };
    let (head, rest) = text.split_once("if [ -z \"$NODE_PATH\" ]; then\n  export NODE_PATH=")?;
    let (first, rest) = rest.split_once('\n')?;
    // However it is quoted, which the form says.
    let bare = first.replace(['"', '\''], "");
    let (form, second) = quoted(&bare, first)?;
    let rest = rest.strip_prefix("else\n  export NODE_PATH=")?;
    let rest = rest.strip_prefix(second.as_str())?.strip_prefix('\n')?;
    let mut folders = Vec::new();
    let mut root = None;
    for folder in bare.split(':') {
        // From the script's own folder.
        if let Some(folder) = folder.strip_prefix(OWN) {
            folders.push(folder.to_owned());
            if !is_plain(folder) {
                return None;
            }
            continue;
        }
        // Among the test files nothing is compared.
        if passes_tests(folder) {
            return None;
        }
        // All in the `node_modules` of one project, wherever it was.
        let (above, _) = folder.split_once("/node_modules/.pnpm/")?;
        let is_up = folder.split('/').any(|step| step == "..");
        let is_one = folder.starts_with('/') && folder.ends_with("/node_modules") && !is_up;
        if !is_one || !is_plain(folder) || root.get_or_insert(above.to_owned()) != above {
            return None;
        }
    }
    let comment = rest.rsplit_once("# cmd-shim-target=");
    let (body, ends) = match comment {
        Some((body, line)) if is_plain(line.strip_suffix('\n')?) => {
            (body, "# cmd-shim-target=\u{3}\n")
        }
        Some(_) => return None,
        None => (rest, ""),
    };
    let starts = [
        ("\"$basedir_abs\"/'", '\''),
        ("\"$basedir_abs/", '"'),
        ("\"$basedir/", '"'),
    ];
    let last = starts
        .iter()
        .filter_map(|(start, end)| Some((body.rfind(start)? + start.len(), *end)));
    let (at, end) = last.max()?;
    let (target, _) = body[at..].split_once(end)?;
    let template = format!("{head}\u{1}{form}{}{ends}", body.replace(target, "\u{2}"));
    let hash: String = Sha256::digest(template)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    (is_plain(target) && is_known(&hash)).then_some(Script { target, folders })
}

/// How a script names its own folder in front of another.
const OWN: &str = "$basedir_abs/";

/// The form in which `first` quotes the folders `bare`, and how the same form adds those that were set before. In each every folder is
/// between quotes, whatever it is: outside of them a shell reads commands.
fn quoted(bare: &str, first: &str) -> Option<(char, String)> {
    let each: Option<Vec<_>> = bare
        .split(':')
        .map(|folder| Some(format!("\"$basedir_abs\"/'{}'", folder.strip_prefix(OWN)?)))
        .collect();
    let forms = [
        Some(('a', format!("\"{bare}\""), format!("\"{bare}:$NODE_PATH\""))),
        Some(('b', format!("'{bare}'"), format!("'{bare}':\"$NODE_PATH\""))),
        // Each by itself: only for those from the script's own folder.
        each.map(|each| {
            let each = each.join(":");
            ('c', each.clone(), format!("{each}:\"$NODE_PATH\""))
        }),
    ];
    let mut forms = forms
        .into_iter()
        .flatten()
        .filter(|(_, one, _)| one == first);
    forms.next().map(|(form, _, second)| (form, second))
}

/// The scripts of pnpm 10.0 to 12.30, by the hash of each with what is the project's taken out, and the first and last version it was seen in:
/// for a script of Node's, and for a program. `scripts/pnpm-scripts.py` prints those of another version.
const KNOWN: &[(&str, &str)] = &[
    (
        "bef86acbc7fd2736093956d9a313c424e5c89dabfff7d52f5fb9fcd090f8c537",
        "Node, 10.0.0 to 10.9.0",
    ),
    (
        "28257a42e9fa1315a86fbf01996d251b7dbb3d7eb99bb06ece4fd550c1e3c4e8",
        "a program, 10.0.0 to 10.9.0",
    ),
    (
        "43bf778fec6277a727e7ac6a5d3756882a464a562619d88ce209a7120ea73bc4",
        "Node, 10.10.0 to 10.34.10",
    ),
    (
        "33776480ed49ab4f37dd338f20ce7624cec2b412c85d9de12d9af050e8088ef2",
        "a program, 10.10.0 to 10.34.10",
    ),
    (
        "f470d8e4a339d1541d8091029e81b1407e5d07569a1feaabceea7abe4103bf62",
        "Node, 11.0.9 to 11.6.0",
    ),
    (
        "55d0d559b23c04336f12dd0bc3b86afc05fe9dd2e32e15132bc92fb76d68bf5f",
        "a program, 11.0.9 to 11.0.9",
    ),
    (
        "5e163c1d0126de32c6dff6249b922160264760501f26c9d08556c226189b0b4d",
        "a program, 11.1.3 to 11.6.0",
    ),
    (
        "81fac0c2bafb01bae79ab74386b7418e1347d4658de898fb78f55f0ac02857d4",
        "Node, 11.7.0 to 11.20.0",
    ),
    (
        "d1f4065a49ae99c553d5777d0098cfda49ce0dfe5a2e776e25052ea398c92f57",
        "a program, 11.7.0 to 11.20.0",
    ),
    (
        "b41728d5f34627ca33aa34a865899308264394eaa45f4f1eee0c792dc6a0d49b",
        "Node, 11.21.0 to 12.3.4",
    ),
    (
        "59cd4c305e85a4338801229811a87fc8830a2b5c54fc45a937eee8175770d304",
        "a program, 11.21.0 to 11.26.0",
    ),
    (
        "4b92405da14dba7fecb1f0ec84c25adb87c175e59072fd23baf5916fed5ccd92",
        "Node, 11.27.1 to 11.27.1",
    ),
    (
        "624ff034a93e019ab6025b9d33d26a49dcdc7a0c7c3f3e6bc4491048f7a5bf00",
        "a program, 11.27.1 to 11.27.1",
    ),
    (
        "73a72437f0946828aaac3097e78bfbf3a2477c7d0479d34bd2ad4f3454f35441",
        "Node, 11.28.13 to 11.29.1",
    ),
    (
        "84f5fdd607f9c8998313b35fcab20b2a73884e999d29e25759a160b80dac25f1",
        "a program, 11.28.13 to 11.29.1",
    ),
    (
        "7b405d409fa1370af782c7517e782bcc8c4f21cfa25c098618c47e2b14164df3",
        "a program, 12.0.0 to 12.3.4",
    ),
    (
        "0c193717e9e57028586487183c21876b0d058a545ce7020f90121b3fb18d7fa1",
        "Node, 12.4.2 to 12.4.2",
    ),
    (
        "983d1d63667b6da1eca742ad831777980491afb2b5896290ad17bb4885f7f923",
        "a program, 12.4.2 to 12.4.2",
    ),
    (
        "dba4a54fef096dd711891b7aa352a31283b6e2d57dab1a67f14f83105065b99a",
        "Node, 12.5.1 to 12.5.1",
    ),
    (
        "816f98020e85bc91c3bc9489570f4fe7c2a24c56c90a1d225cbaa26bbb1c347d",
        "a program, 12.5.1 to 12.5.1",
    ),
    (
        "600985de6ef26fe972dc05441686dbdb69408ee07e58e5f0003fee1dea71ea3c",
        "Node, 12.6.0 to 12.6.0",
    ),
    (
        "e20a25a65cee7e8b07005ab372dccc96f82a22cca719b43fb96a161b29b55763",
        "a program, 12.6.0 to 12.6.0",
    ),
    (
        "0d1840dbcca8931b43fbc529a46ffe7cfe4846a9eb649cbb801ce2ded55ab5b1",
        "Node, 12.7.0 to 12.7.0",
    ),
    (
        "8bb4629bcda474a3ebb04130e5723e1ddbd77d13017cf48aafd7b12087bac58f",
        "a program, 12.7.0 to 12.7.0",
    ),
    (
        "c39cfcc470df3aa6fcfb52c720648cf82c2536924441b89b969f94b1e34cf372",
        "Node, 12.8.2 to 12.17.0",
    ),
    (
        "c9ba62a6bf8414b630d0556b2a6a18360140d805f703d65f1eb60797cd33537f",
        "a program, 12.8.2 to 12.17.0",
    ),
    (
        "042ca01c53742d863ec9ed66480798a47c9d2174755e570be81c3486dfb8ea37",
        "Node, 12.18.0 to 12.18.0",
    ),
    (
        "c35d104c48f21cbad923a29cec8f3ffee500f8b440d279ab8342a79d43679c02",
        "a program, 12.18.0 to 12.18.0",
    ),
    (
        "39277f3c9fb2a4342c1dbb0818f59759fdf6d6f22071ed829d798d5937ab0752",
        "Node, 12.19.0 to 12.30.1",
    ),
    (
        "f5d794462e967c4a65021844dd3318907548dbb526d828d9efbd26af730f1b14",
        "a program, 12.19.0 to 12.30.1",
    ),
];

/// The lockfiles of a stage, by their folder.
pub(crate) type Locks = BTreeMap<String, Lock>;

#[cfg(test)]
mod tests;
