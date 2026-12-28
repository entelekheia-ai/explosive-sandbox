// SPDX-License-Identifier: Apache-2.0
//! One list of hostile cases for every package manager, each through the real path: a stage, its packages compared, the list composed, the run
//! recorded, `verify` and the status. A later adapter gets them all by one line in [`tools`].
//!
//! A run whose packages nothing vouches for is `unconfirmed` when it is clean too, so the answer alone would show nothing. Each case says
//! also how many packages were compared and with what result, whose they are, and what vouches for them.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use serde_json::{Value, json};

use super::cargos::{CARGOS, INDEXED};
use super::commits::{COMMITS, OPEN_COMMITS, PACKED_COMMITS, repository};
use super::crates::{CRATES, HOSTED, TOP};
use super::npms::Npms;
use super::swifts::SWIFTS;
use super::*;
use crate::context::RunContext;
use crate::packages::address::Url;
use crate::policy::{Policy, Refusal};
use crate::signed::Answer;
use crate::state::{Entry, JournalEntry, PackagesFound, Provenance};
use crate::verdict::{Verdict, VerdictKind};
use crate::verify::{Offline, With, verify};

mod commit;
mod crates_io;
mod left_out;
mod locks;
mod overlap;
mod readers;
mod repositories;
mod swift;
mod vendored;

/// The package managers that the cases run over, one line for each.
fn tools() -> Vec<&'static dyn Tool> {
    vec![
        &Npms, //
        &CRATES, &COMMITS, &CARGOS,
    ]
}

/// The same with Swift, for the cases where a package has the folder that its address gives. It is in the place of the one that is shaped as SwiftPM's, whose
/// folders are also named `checkouts`.
fn with_swift() -> Vec<&'static dyn Tool> {
    vec![&Npms, &CRATES, &SWIFTS, &CARGOS]
}

/// Those that can be in one project with `tool`.
fn beside(tool: &dyn Tool) -> Vec<&'static dyn Tool> {
    match tool.name() {
        "swift" => with_swift(),
        _ => tools(),
    }
}

/// What a package manager does, as far as the cases need it.
pub(super) trait Tool: Sync {
    fn adapter(&self) -> &'static dyn Adapter;
    /// The folder its packages are in, and its lockfile beside that one.
    fn top(&self) -> &'static str;
    fn lock(&self) -> &'static str;
    fn manifest(&self, package: &Package) -> String;
    /// What its host publishes for `one`, as the cache has it.
    fn pack(&self, one: &Release) -> Vec<u8>;
    /// The hash of that as the lockfile has it, and where in the cache it is.
    fn hash(&self, bytes: &[u8]) -> String;
    fn place(&self, package: &Package, bytes: &[u8]) -> String;
    /// Leaves `bytes` in the cache as what `package` is.
    fn keep(&self, rig: &Rig, package: &Package, bytes: &[u8]) {
        put(rig, self.name(), &self.place(package, bytes), bytes);
    }
    /// The files it leaves in the folder of a package.
    fn made(&self, one: &Release, bytes: &[u8]) -> Vec<(String, Body)>;
    /// A lockfile with these packages, each by its folder.
    fn locked(&self, all: &[(&str, &Package, String)]) -> String;
    /// What cannot be read safely, of which a careless reader makes the files of `good`.
    fn hostile(&self, good: &Release) -> Vec<(&'static str, Vec<u8>)>;
    /// The step of a package that is as published and that the commit's lockfile names, with the network and without it.
    fn step(&self, offline: bool) -> Option<&'static str>;
    /// The lockfile `text`, whose one package has the archive `bytes`, with no hash of it, and with a right one of a kind that is not read.
    fn without_hash(&self, text: &str, bytes: &[u8]) -> [String; 2];

    /// The answer to the case `what`, with the network and without it, where the way of this tool makes it another.
    fn answer(&self, _what: &str, _offline: bool) -> Option<Want> {
        None
    }

    fn name(&self) -> &'static str {
        self.adapter().name()
    }
}

#[derive(Debug, Clone)]
pub(super) enum Body {
    File(String),
    Exec(String),
    /// With the text of its target.
    Link(String),
}

impl Body {
    pub(super) fn text(&self) -> &str {
        match self {
            Body::File(text) | Body::Exec(text) | Body::Link(text) => text,
        }
    }
}

/// A package as its author has it.
#[derive(Debug, Clone)]
pub(super) struct Release {
    pub package: Package,
    pub files: Vec<(String, Body)>,
}

/// How the addresses of crates.io's index start.
const CRATES_IO: &str = "https://index.crates.io/";

/// Words that no status may show: each is in the name of a package, a folder or a file.
const NAMES: [&str; 7] = [
    "zebra", "quagga", "okapi", "tapir", "heron", "stork", "bongo",
];

fn named(name: &str, version: &str) -> Package {
    Package {
        name: name.to_owned(),
        version: version.to_owned(),
    }
}

/// A package with a file of each kind, `text` in one of them.
fn release(tool: &dyn Tool, package: Package, text: &str) -> Release {
    let files = [
        (
            tool.adapter().manifest(),
            Body::File(tool.manifest(&package)),
        ),
        ("lib/okapi", Body::File(text.to_owned())),
        ("lib/bongo", Body::File("same".to_owned())),
        ("tapir", Body::Exec("#!/bin/sh\n".to_owned())),
        // Its content is what a link to that file would have.
        ("heron", Body::File("lib/okapi".to_owned())),
        ("stork", Body::Link("lib/okapi".to_owned())),
        (".gitignore", Body::File("x\n".to_owned())),
        ("lib/.gitattributes", Body::File("* text\n".to_owned())),
    ];
    let files = files.map(|(path, body)| (path.to_owned(), body));
    Release {
        package,
        files: files.into(),
    }
}

pub(super) fn is_plain_name(package: &Package) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_".contains(&b);
    let is_version = |b: u8| b.is_ascii_alphanumeric() || b"-+.".contains(&b);
    // The engine does not look at how long they are: `the_engine_bounds_the_name_of_a_package` in the file above.
    package.name.len().max(package.version.len()) <= 256
        && !package.name.is_empty()
        && package.name.bytes().all(plain)
        && package.version.starts_with(|c: char| c.is_ascii_digit())
        && package.version.bytes().all(is_version)
}

/// What has the name `top` in `look`, wherever it is and whatever it is: whether it is a folder is for the engine to see.
pub(super) fn folders_named(look: &Look, top: &str) -> Vec<String> {
    let folders = look.entries().filter(|(path, _)| split(path).1 == top);
    folders.map(|(path, _)| path.to_owned()).collect()
}

/// What is just below one with the name `top`, whatever it is.
pub(super) fn folders_in(look: &Look, top: &str) -> Vec<String> {
    let folders = look
        .entries()
        .filter(|(path, _)| split(split(path).0).1 == top);
    folders.map(|(path, _)| path.to_owned()).collect()
}

/// What is just below one and is no package.
pub(super) fn all_loose(look: &Look, top: &str, packages: &BTreeSet<String>) -> Beside {
    let loose = look
        .entries()
        .filter(|(path, _)| split(split(path).0).1 == top && !packages.contains(*path));
    Beside {
        loose: loose.map(|(path, _)| path.to_owned()).collect(),
        ..Beside::default()
    }
}

pub(super) fn join(folder: &str, name: &str) -> String {
    match folder {
        "" => name.to_owned(),
        _ => format!("{folder}/{name}"),
    }
}

/// Writes the file `path` below `folder` of the rig. A name that no file can have is not written: nothing finds it either.
pub(super) fn put(rig: &Rig, folder: &str, path: &str, bytes: &[u8]) {
    let path = rig.at(folder).join(path);
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let _ = std::fs::write(path, bytes);
}

type Packed = (String, tar::EntryType, u32, Vec<u8>);

fn entries(folder: &str, files: &[(String, Body)]) -> Vec<Packed> {
    let entry = |(path, body): &(String, Body)| {
        let (kind, mode) = match body {
            Body::File(_) => (tar::EntryType::Regular, 0o644),
            Body::Exec(_) => (tar::EntryType::Regular, 0o755),
            Body::Link(_) => (tar::EntryType::Symlink, 0o777),
        };
        let bytes = match body {
            Body::Link(_) => Vec::new(),
            _ => body.text().as_bytes().to_vec(),
        };
        (format!("{folder}/{path}"), kind, mode, bytes)
    };
    files.iter().map(entry).collect()
}

fn tarred(entries: &[Packed]) -> Vec<u8> {
    let entries = entries.iter();
    let entries: Vec<_> = entries
        .map(|(path, kind, mode, bytes)| (path.as_str(), *kind, *mode, &bytes[..]))
        .collect();
    archive(&entries)
}

/// The archive of `files`, below its own first folder.
pub(super) fn packed(folder: &str, files: &[(String, Body)]) -> Vec<u8> {
    tarred(&entries(folder, files))
}

/// Archives of the files of `good` with something a tool can read in two ways.
pub(super) fn hostile_archives(folder: &str, good: &Release) -> Vec<(&'static str, Vec<u8>)> {
    let whole = entries(folder, &good.files);
    let with = |more: Vec<Packed>| tarred(&[more, whole.clone()].concat());
    let file = |path: &str, text: &str| {
        let bytes = text.as_bytes().to_vec();
        (path.to_owned(), tar::EntryType::Regular, 0o644, bytes)
    };
    let own = |path: &str, text: &str| file(&format!("{folder}/{path}"), text);
    let long = |path: &str, fill: usize| {
        let mut name = format!("{folder}/{path}\0").into_bytes();
        name.resize(name.len().max(fill), 0);
        let link = "././@LongLink".to_owned();
        (link, tar::EntryType::GNULongName, 0o644, name)
    };
    let deep = format!("{}x", "d/".repeat(64));
    let plain = tarred(&whole);
    vec![
        ("a path that goes up", with(vec![own("../../out", "x")])),
        ("an absolute path", with(vec![file("/etc/x", "x")])),
        ("two cases of one name", with(vec![own("lib/OKAPI", "x")])),
        ("a path twice", with(vec![own("lib/okapi", "x")])),
        ("a truncated end", plain[..plain.len() - 4].to_vec()),
        (
            "more after its end",
            [&plain[..], &tarred(&[own("y", "x")])].concat(),
        ),
        // The first folder is not counted by who drops it.
        (
            "a depth over the bound",
            with(vec![long(&deep, 0), own("x", "x")]),
        ),
        ("a size over the bound", {
            let (path, body) = &good.files[0];
            let first = vec![long(path, (64 << 10) + 1), own("any", body.text())];
            tarred(&[first, whole[1..].to_vec()].concat())
        }),
    ]
}

/// A project with the packages of some of the managers, and where its runs are recorded.
struct World {
    rig: Rig,
    managers: Managers,
}

/// What became of a run.
struct Told {
    offline: bool,
    report: Value,
    /// What the record has, and what the status has.
    line: Value,
    status: Value,
}

impl World {
    fn new(tools: &[&'static dyn Tool]) -> World {
        let rig = Rig::new(&[("src/x", "1")]);
        crate::data::create_layout(&rig.at("data")).unwrap();
        let policy = serde_json::to_string(&Policy::default()).unwrap();
        let path = crate::data::policy_path(&rig.at("data"));
        std::fs::write(&path, policy).unwrap();
        std::fs::set_permissions(path, PermissionsExt::from_mode(0o600)).unwrap();
        let all = tools
            .iter()
            .map(|tool| (tool.adapter(), vec![Some(rig.at(tool.name()))]));
        let managers = Managers::new(all);
        World { rig, managers }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.rig.at("p").join(path)
    }

    /// Writes `body` at `path`, in the place of what is there.
    fn write(&self, path: &str, body: &Body) {
        let at = self.at(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&at);
        match body {
            Body::Link(target) => symlink(target, at).unwrap(),
            Body::File(text) => std::fs::write(at, text).unwrap(),
            Body::Exec(text) => {
                std::fs::write(&at, text).unwrap();
                self.set_mode(path, 0o755);
            }
        }
    }

    fn set_mode(&self, path: &str, mode: u32) {
        std::fs::set_permissions(self.at(path), PermissionsExt::from_mode(mode)).unwrap();
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.at(path)).unwrap();
    }

    /// Leaves what is published for `package` in the cache, and says the hash the lockfile has.
    fn publish(&self, tool: &dyn Tool, package: &Package, bytes: &[u8]) -> String {
        tool.keep(&self.rig, package, bytes);
        tool.hash(bytes)
    }

    /// Installs `one` at `folder`.
    fn install(&self, tool: &dyn Tool, folder: &str, one: &Release) {
        for (path, body) in tool.made(one, &tool.pack(one)) {
            self.write(&format!("{folder}/{path}"), &body);
        }
    }

    /// Writes the lockfile at `path` and commits it.
    fn lock(&self, tool: &dyn Tool, path: &str, all: &[(&str, &Package, String)]) {
        self.write(path, &Body::File(tool.locked(all)));
        self.track(path);
    }

    fn track(&self, path: &str) {
        git(&self.rig.at("p"), &["add", "-f", path]);
        git(
            &self.rig.at("p"),
            &["commit", "-q", "--allow-empty", "-m", "x"],
        );
    }

    /// Records a run and asks about it, with a registry of npm's that signs what the cache has, and a crates.io and a git's host that say what cargo's and
    /// the one of commits have.
    fn run(&self, masks: &[&str], offline: bool) -> Told {
        let id = self.start(masks, "");
        match offline {
            true => self.ask(&id, "", None, None),
            false => self.ask_signer(&self.rig.at("npm"), &id, "", None),
        }
    }

    /// The same, over `network`.
    fn run_over(&self, masks: &[&str], network: Option<crate::signed::Network>) -> Told {
        self.ask(&self.start(masks, ""), "", None, network)
    }

    /// Records a run of the folder `project`, in the place of those before it, and gives its identifier.
    fn start(&self, masks: &[&str], project: &str) -> String {
        self.start_with(masks, project, &[])
    }

    /// The same, with the files of a spec `inline`.
    fn start_with(&self, masks: &[&str], project: &str, inline: &[(&str, &str)]) -> String {
        let masks: Vec<_> = masks.iter().map(|m| (*m).to_owned()).collect();
        let inline = inline.iter();
        let inline = inline.map(|(path, text)| ((*path).to_owned(), (*text).to_owned()));
        let (inline, p) = (inline.collect(), self.at(project));
        let work = self.rig.at("w");
        let stage = Held::create_masked(&work, "r", Some(&p), &inline, None, &masks).unwrap();
        stage.hash(&self.managers, &|| false);
        stage
            .members(("folder", "x"), Some(&p), &|| false)
            .expect("it is composed");
        record(&self.rig, stage.provenance().unwrap())
    }

    /// Asks about the run `id` of the folder `project`, with a registry of npm's that signs what the cache at `npm` has, and a crates.io that says what
    /// cargo's index has.
    fn ask_signer(&self, npm: &Path, id: &str, project: &str, rev: Option<&str>) -> Told {
        let npms = crate::signed::tests::honest(npm);
        let index = |url: &Url| match self.indexed(url) {
            Some(text) => Answer::Text(text),
            None => Answer::None,
        };
        let honest = |urls: &[Url]| -> Vec<Answer> {
            match urls[0].as_str() {
                url if url.starts_with(CRATES_IO) => urls.iter().map(index).collect(),
                url if url.starts_with(super::swifts::HOST) => {
                    let answer = |url| super::swifts::answer(&self.rig.at("swift"), url);
                    urls.iter().map(answer).collect()
                }
                url if url.starts_with(super::commits::HOST) => {
                    let answer = |url| super::commits::answer(&self.rig.at("commits"), url);
                    urls.iter().map(answer).collect()
                }
                _ => npms(urls),
            }
        };
        let network = crate::signed::Network {
            ask: &honest,
            fetch: &|_| None,
        };
        self.ask(id, project, rev, Some(network))
    }

    /// The lines that cargo's index of crates.io has for the crate at `url`.
    fn indexed(&self, url: &Url) -> Option<String> {
        let path = url.as_str().strip_prefix(CRATES_IO)?;
        let path = self
            .rig
            .at(INDEXED.name())
            .join(super::cargos::INDEX)
            .join(path);
        let file = String::from_utf8(std::fs::read(path).ok()?).ok()?;
        let lines = file.split('\0').filter(|line| line.starts_with('{'));
        Some(lines.collect::<Vec<_>>().join("\n"))
    }

    /// Asks about it over `network`, by the commit `rev` or by its own.
    fn ask(
        &self,
        id: &str,
        project: &str,
        rev: Option<&str>,
        network: Option<crate::signed::Network>,
    ) -> Told {
        let data = self.rig.at("data");
        let offline = network.is_none();
        let with = With {
            managers: &self.managers,
            network: network.ok_or(Offline::Requested),
            stop: &|| false,
        };
        // A run whose list is not read would be one that is not verified too.
        let report = verify(&data, id, &self.at(project), rev, with)
            .0
            .expect("it is read");
        let line = std::fs::read_to_string(data.join("journal/runs.jsonl")).unwrap();
        let status = crate::status::read(&data, 1).unwrap();
        Told {
            offline,
            report: serde_json::to_value(report).unwrap(),
            line: serde_json::from_str(line.lines().last().unwrap()).unwrap(),
            status: serde_json::to_value(status).unwrap(),
        }
    }
}

/// Writes the line of a run that ended, and gives its identifier.
fn record(rig: &Rig, provenance: Provenance) -> String {
    let run = RunContext::mint(Entry::Cli, None, false);
    let ended = Verdict {
        verdict: VerdictKind::Ok,
        refusal: None,
        ..Verdict::refused(Refusal::unkeyed("x"), None, None)
    };
    let entry = JournalEntry::ended(&run, None, ended).with_provenance(provenance);
    for (file, text) in [
        ("journal.lock", String::new()),
        ("runs.jsonl", format!("{}\n", entry.to_line().unwrap())),
    ] {
        let path = rig.at("data/journal").join(file);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(path, PermissionsExt::from_mode(0o600)).unwrap();
    }
    run.id
}

/// What a case has to be answered with, always of the manager whose packages they are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Want {
    /// As published, this many. The one place that says what a clean run is answered with.
    Clean(u64),
    /// `differs`: compared, and one is not what was published.
    Altered,
    /// `differs`: there was nothing to compare it with, and it is not what its host has.
    Contradicted,
    /// `unconfirmed`: there was nothing to compare this many with, and nothing vouches for them.
    Unproven(u64),
    /// `unconfirmed`, by this many paths that are of no manager.
    NotOurs(u64),
    /// The same by the second count, beside as many packages as the first that are as published.
    CleanBeside(u64, u64),
}

impl Told {
    /// Fails unless the run was answered as `want` says for the packages of `tool`, and nobody else has any.
    fn check(&self, what: &str, tool: &dyn Tool, want: Want) {
        let name = tool.name();
        let packages = &self.line["data"]["packages"];
        let what = format!(
            "{name}, {what}: {want:?}\n{}\n{}\n{packages}",
            self.report, self.line["sets"]
        );
        let step = tool.step(self.offline);
        let ([intact, altered, unconfirmed], result, reasons, vouched) = match want {
            Want::Clean(n) => match step {
                Some(step) => ([n, 0, 0], "verified", json!([]), json!({name: {step: n}})),
                None => (
                    [n, 0, 0],
                    "unconfirmed",
                    json!([{"why": "packages-unproven", "manager": name, "count": n}]),
                    json!({name: {"none": n}}),
                ),
            },
            Want::Altered => (
                [0, 1, 0],
                "differs",
                json!([{"why": "packages-altered", "manager": name, "count": 1}]),
                json!({name: {"contradicted": 1}}),
            ),
            Want::Contradicted => (
                [0, 0, 1],
                "differs",
                json!([{"why": "packages-not-signed", "manager": name, "count": 1}]),
                json!({name: {"contradicted": 1}}),
            ),
            Want::Unproven(n) => (
                [0, 0, n],
                "unconfirmed",
                json!([{"why": "packages-unproven", "manager": name, "count": n}]),
                json!({name: {"none": n}}),
            ),
            Want::NotOurs(_) => ([0; 3], "unconfirmed", Value::Null, json!({})),
            Want::CleanBeside(n, _) => (
                [n, 0, 0],
                "unconfirmed",
                Value::Null,
                json!({name: {step.unwrap_or("none"): n}}),
            ),
        };
        assert_eq!(self.report["result"], result, "{what}");
        assert_eq!(self.report["vouched"], vouched, "{what}");
        assert_eq!(self.report["outsideLockfile"], json!({}), "{what}");
        if let Want::NotOurs(n) | Want::CleanBeside(_, n) = want {
            let all = self.report["reasons"].as_array().unwrap();
            let [one] = &all[..] else { panic!("{what}") };
            assert_eq!(
                (&one["why"], &one["count"]),
                (&json!("other-files"), &json!(n)),
                "{what}"
            );
            assert_eq!(one.get("manager"), None, "{what}");
        } else {
            assert_eq!(self.report["reasons"], reasons, "{what}");
        }
        let all: Packages = serde_json::from_value(packages.clone()).unwrap_or_default();
        for (manager, found) in &all {
            let want = match manager == name {
                true => [intact, altered, unconfirmed],
                false => [0; 3],
            };
            assert_eq!(counts(found), want, "{what}");
        }
        assert!(
            all.contains_key(name) || matches!(want, Want::NotOurs(_)),
            "{what}"
        );
        self.check_status(&what);
    }

    /// Fails unless the status has the answer and the counts of the record, and no name.
    fn check_status(&self, what: &str) {
        let shown = &self.status["recent"][0];
        assert_eq!(
            shown["verification"]["result"], self.report["result"],
            "{what}"
        );
        assert_eq!(
            shown["verification"]["vouched"], self.report["vouched"],
            "{what}"
        );
        assert_eq!(
            shown["verification"]["outsideLockfile"], self.report["outsideLockfile"],
            "{what}"
        );
        let read = |of: &Value| -> Packages {
            serde_json::from_value(of["data"]["packages"].clone()).unwrap_or_default()
        };
        let bare = |(name, found): (String, PackagesFound)| {
            let found = PackagesFound {
                altered_list: None,
                doubted_list: None,
                loose_list: None,
                linked_list: None,
                ..found
            };
            (name, found)
        };
        let recorded: Packages = read(&self.line).into_iter().map(bare).collect();
        assert_eq!(read(&shown["envelope"]), recorded, "{what}");
        let text = self.status.to_string();
        for name in NAMES {
            assert!(!text.contains(name), "{name} in {text}\n{what}");
        }
        assert!(!text.contains("lock="), "{text}\n{what}");
    }
}

type Packages = crate::state::Packages;

fn counts(found: &PackagesFound) -> [u64; 3] {
    [found.intact, found.altered, found.unconfirmed]
}

/// What a case does to a world where the good `zebra` of a manager is installed and locked, at the folder it is given.
type Spoil = fn(&World, &dyn Tool, &str);

/// The name of a case, what it does, whether it masks a file, and its answer, which is the same for every manager.
const CASES: &[(&str, Spoil, bool, Want)] = &[
    ("clean", |_, _, _| {}, false, Want::Clean(1)),
    (
        "one byte changed",
        |w, _, at| w.write(&format!("{at}/lib/okapi"), &Body::File("2".into())),
        false,
        Want::Altered,
    ),
    (
        "a file more",
        |w, _, at| w.write(&format!("{at}/lib/more"), &Body::File("1".into())),
        false,
        Want::Altered,
    ),
    (
        "a file less",
        |w, _, at| w.remove(&format!("{at}/lib/bongo")),
        false,
        Want::Altered,
    ),
    (
        "a file made executable",
        |w, _, at| w.set_mode(&format!("{at}/lib/okapi"), 0o755),
        false,
        Want::Altered,
    ),
    (
        "a command made one that is not",
        |w, _, at| w.set_mode(&format!("{at}/tapir"), 0o644),
        false,
        Want::Altered,
    ),
    (
        "a file made a link of the same bytes",
        |w, _, at| w.write(&format!("{at}/heron"), &Body::Link("lib/okapi".into())),
        false,
        Want::Altered,
    ),
    (
        "a link made a file of the same bytes",
        |w, _, at| w.write(&format!("{at}/stork"), &Body::File("lib/okapi".into())),
        false,
        Want::Altered,
    ),
    (
        "a file made a folder",
        |w, _, at| {
            w.remove(&format!("{at}/lib/bongo"));
            w.write(&format!("{at}/lib/bongo/x"), &Body::File("same".into()));
        },
        false,
        Want::Altered,
    ),
    (
        "an empty folder more",
        |w, _, at| std::fs::create_dir(w.at(at).join("quagga")).unwrap(),
        false,
        Want::Altered,
    ),
    (
        "another version's files under the name",
        |w, tool, at| {
            let other = release(tool, named("zebra", "2.0.0"), "2");
            w.publish(tool, &other.package, &tool.pack(&other));
            std::fs::remove_dir_all(w.at(at)).unwrap();
            w.install(tool, at, &other);
        },
        false,
        Want::Altered,
    ),
    (
        "a manifest that declares another name",
        |w, tool, at| {
            let other = Body::File(tool.manifest(&named("quagga", "1.0.0")));
            w.write(&format!("{at}/{}", tool.adapter().manifest()), &other);
        },
        false,
        Want::Altered,
    ),
    (
        "altered, and committed so",
        |w, tool, at| {
            w.write(&format!("{at}/lib/okapi"), &Body::File("2".into()));
            w.track(tool.top());
        },
        false,
        Want::Altered,
    ),
    ("a file that is masked", |_, _, _| {}, true, Want::Altered),
    (
        "a .DS_Store with code in it",
        |w, _, at| {
            w.write(
                &format!("{at}/lib/.DS_Store"),
                &Body::File("exit 1\n".into()),
            )
        },
        false,
        Want::Altered,
    ),
    (
        "a .DS_Store of Finder's that is executable",
        |w, _, at| {
            let finder = super::super::npm::tests::FINDER;
            w.write(&format!("{at}/lib/.DS_Store"), &Body::Exec(finder.into()));
        },
        false,
        Want::Altered,
    ),
    (
        // It is named among those not checked.
        "a .DS_Store as Finder leaves it",
        |w, _, at| {
            let finder = super::super::npm::tests::FINDER;
            w.write(&format!("{at}/lib/.DS_Store"), &Body::File(finder.into()));
        },
        false,
        Want::Clean(1),
    ),
    (
        "no archive",
        |w, tool, _| {
            let good = release(tool, named("zebra", "1.0.0"), "1");
            let place = tool.place(&good.package, &tool.pack(&good));
            std::fs::remove_file(w.rig.at(tool.name()).join(place)).unwrap();
        },
        false,
        Want::Unproven(1),
    ),
    (
        // What is installed is of it, so who believed the cache would find nothing.
        "an archive with another content than its hash",
        |w, tool, at| {
            let good = release(tool, named("zebra", "1.0.0"), "1");
            let evil = release(tool, named("zebra", "1.0.0"), "2");
            let place = tool.place(&good.package, &tool.pack(&good));
            put(&w.rig, tool.name(), &place, &tool.pack(&evil));
            w.install(tool, at, &evil);
        },
        false,
        Want::Unproven(1),
    ),
    (
        "a lockfile in the package that vouches for it",
        |w, tool, at| {
            w.lock(tool, tool.lock(), &[]);
            let good = release(tool, named("zebra", "1.0.0"), "1");
            let hash = tool.hash(&tool.pack(&good));
            let own = tool.locked(&[(at, &good.package, hash)]);
            w.write(&format!("{at}/{}", tool.lock()), &Body::File(own));
        },
        false,
        Want::Unproven(1),
    ),
    (
        "a lockfile in another folder",
        |w, tool, at| {
            let text = std::fs::read_to_string(w.at(tool.lock())).unwrap();
            w.remove(tool.lock());
            w.track(tool.lock());
            // One beside the folder of the packages alone counts, and one below or next to it does not.
            let other = format!("src/{}", tool.lock());
            w.write(&other, &Body::File(text));
            w.track(&other);
            assert!(w.at(at).exists());
        },
        false,
        Want::Unproven(1),
    ),
    (
        "names and versions that are none",
        |w, tool, at| {
            std::fs::remove_dir_all(w.at(at)).unwrap();
            let all = hostile_names().into_iter().enumerate();
            let all = all.map(|(n, package)| {
                let one = release(tool, package, "1");
                let hash = w.publish(tool, &one.package, &tool.pack(&one));
                let folder = format!("{}/h{n}", tool.top());
                w.install(tool, &folder, &one);
                (folder, one, hash)
            });
            let all: Vec<_> = all.collect();
            let all = all
                .iter()
                .map(|(at, one, hash)| (&at[..], &one.package, hash.clone()));
            w.lock(tool, tool.lock(), &all.collect::<Vec<_>>());
        },
        false,
        Want::Unproven(HOSTILE_NAMES),
    ),
    (
        "the folder of the packages a link",
        |w, tool, _| {
            std::fs::rename(w.at(tool.top()), w.at("quagga")).unwrap();
            symlink("quagga", w.at(tool.top())).unwrap();
        },
        false,
        Want::NotOurs(2),
    ),
    (
        "the folder of a package a link",
        |w, _, at| {
            std::fs::rename(w.at(at), w.at("quagga")).unwrap();
            symlink("../quagga", w.at(at)).unwrap();
        },
        false,
        Want::NotOurs(2),
    ),
];

const HOSTILE_NAMES: u64 = 16;

fn hostile_names() -> Vec<Package> {
    let long = "9".repeat(10_000);
    let bad = [
        "..",
        "../quagga",
        "a/b",
        "a;kind=intact",
        "%2e%2e%2fa",
        "a\u{1}\n\u{7f}",
        "a@1.0.0;manager=npm#x",
        &long,
    ];
    let names = bad.iter().map(|bad| named(bad, "1.0.0"));
    let versions = bad.iter().map(|bad| named("zebra", &format!("1{bad}")));
    let versions = versions.map(|p| match &p.version[..] {
        // That many digits are a version as any other.
        text if text.len() > 9000 => named(&p.name, &format!("/{text}")),
        "1a/b" | "1.." => named(&p.name, &format!("{}/..", p.version)),
        _ => p,
    });
    names.chain(versions).collect()
}

/// Runs every case over `tool`, with all the managers looked for each time, and asks about each run with the network and without it: a case is
/// answered alike, but for what vouches for a clean one.
fn battery(tool: &'static dyn Tool) {
    // In the place of the one with its name.
    let mut all = beside(tool);
    all.retain(|one| one.name() != tool.name());
    all.push(tool);
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some((what, spoil, masks, want)) =
                    CASES.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let (world, at) = clean(tool, &all);
                    spoil(&world, tool, &at);
                    // Or no answer would say anything of `locked`.
                    let changed = git(
                        &world.rig.at("p"),
                        &["status", "--porcelain", "--", tool.lock()],
                    );
                    assert_eq!(changed, "", "{what}");
                    let masked = format!("{at}/lib/okapi");
                    let masks = if *masks { &[&masked[..]][..] } else { &[] };
                    for offline in [false, true] {
                        let want = tool.answer(what, offline).unwrap_or(*want);
                        world.run(masks, offline).check(what, tool, want);
                    }
                }
            });
        }
    });
}

/// A world with the good `zebra` of `tool`, and its folder.
fn clean(tool: &'static dyn Tool, all: &[&'static dyn Tool]) -> (World, String) {
    let world = World::new(all);
    if tool.name() == "swift" {
        // `.build` is SwiftPM's beside this one, whatever is in it.
        world.write("Package.swift", &Body::File("x".into()));
        world.track("Package.swift");
    }
    let at = format!("{}/zebra", tool.top());
    let good = release(tool, named("zebra", "1.0.0"), "1");
    let hash = world.publish(tool, &good.package, &tool.pack(&good));
    world.lock(tool, tool.lock(), &[(&at, &good.package, hash)]);
    world.install(tool, &at, &good);
    (world, at)
}

#[test]
fn npm_passes_the_battery() {
    battery(&Npms);
}

#[test]
fn cargo_passes_the_battery() {
    battery(&CARGOS);
}

/// With crates that cargo asked crates.io for, so that it may be asked about them.
#[test]
fn cargo_passes_the_battery_with_crates_that_crates_io_can_be_asked_about() {
    battery(&INDEXED);
}

#[test]
fn an_adapter_shaped_as_cargos_passes_the_battery() {
    battery(&CRATES);
}

#[test]
fn an_adapter_shaped_as_swiftpms_passes_the_battery() {
    battery(&COMMITS);
}

#[test]
fn swift_passes_the_battery() {
    battery(&SWIFTS);
}

/// With commits whose host may be asked about them.
#[test]
fn an_adapter_shaped_as_swiftpms_passes_the_battery_with_a_host() {
    battery(&OPEN_COMMITS);
}

/// With what git itself makes of the repositories: packs, and the tags in one file.
#[test]
fn an_adapter_shaped_as_swiftpms_passes_the_battery_with_packed_repositories() {
    battery(&PACKED_COMMITS);
}

/// Class: an archive, or a commit, that one reader takes for the package and another for something else. The lockfile has the hash of the
/// hostile one, and what is installed is what a careless reader makes of it.
#[test]
fn a_reference_that_can_be_read_two_ways_confirms_nothing() {
    for tool in with_swift().into_iter().chain([&COMMITS as &dyn Tool]) {
        let world = World::new(&beside(tool));
        let mut all = Vec::new();
        let count = tool
            .hostile(&release(tool, named("zebra", "1.0.0"), "1"))
            .len();
        for n in 0..count {
            let one = release(tool, named(&format!("zebra{n}"), "1.0.0"), "1");
            let (_, bytes) = tool.hostile(&one).remove(n);
            let hash = world.publish(tool, &one.package, &bytes);
            let folder = format!("{}/zebra{n}", tool.top());
            // With the hash of the hostile one, where the tool writes that too.
            for (path, body) in tool.made(&one, &bytes) {
                world.write(&format!("{folder}/{path}"), &body);
            }
            all.push((folder, one, hash));
        }
        let each = all
            .iter()
            .map(|(at, one, hash)| (&at[..], &one.package, hash.clone()));
        world.lock(tool, tool.lock(), &each.collect::<Vec<_>>());
        for offline in [false, true] {
            let told = world.run(&[], offline);
            told.check("hostile references", tool, Want::Unproven(count as u64));
        }
    }
}

/// Class: the name of a package told to a host that may not be asked about it. Its manager has a public host, and nothing says that this one came
/// from there.
#[test]
fn a_package_with_no_leave_to_ask_is_asked_about_by_no_path() {
    let (world, at) = clean(&HOSTED, &[&HOSTED, &Npms]);
    let run = || {
        let network = crate::signed::Network {
            ask: &|urls| {
                let urls: Vec<_> = urls.iter().map(|url| url.as_str()).collect();
                panic!("asked {urls:?}")
            },
            fetch: &|url| panic!("fetched {}", url.as_str()),
        };
        world.run_over(&[], Some(network))
    };
    let says = |told: &Told, what: &str| {
        let summary = told.report["summary"].as_str().unwrap().to_owned();
        assert!(summary.contains(what), "{summary}");
    };
    let told = run();
    told.check("as its archive", &HOSTED, Want::Clean(1));
    says(
        &told,
        "verified, packages: 1 crates locked, no host may be asked about them: every file is the commit's or of one of these packages. ",
    );
    let members = told.line["sets"]["over"].to_string();
    let want = "#vendor/zebra;kind=unasked;manager=crates;claims=zebra@1.0.0;lock=Crates.lock\"";
    assert!(members.contains(want), "{members}");
    assert!(!members.contains("ref:pkg:"), "{members}");
    // Nor is it said that a host was not asked, which is so with the network too.
    let told = world.run(&[], true);
    told.check("offline", &HOSTED, Want::Clean(1));
    assert_eq!(told.report.get("offlineBecause"), None);

    // The file that it takes from another: whether that one is as signed is for the host to say.
    let giver = release(&HOSTED, named("quagga", "1.0.0"), "2");
    let good = release(&HOSTED, named("zebra", "1.0.0"), "1");
    let from = format!("{TOP}/quagga");
    let hashes = [&good, &giver].map(|one| world.publish(&HOSTED, &one.package, &HOSTED.pack(one)));
    let [good_hash, giver_hash] = hashes;
    let all = [
        (&at[..], &good.package, good_hash),
        (&from[..], &giver.package, giver_hash),
    ];
    world.lock(&HOSTED, HOSTED.lock(), &all);
    world.install(&HOSTED, &from, &giver);
    world.write(&format!("{at}/lib/okapi"), &Body::File("2".into()));
    let told = run();
    assert_eq!(told.report["result"], "unconfirmed", "{}", told.report);
    let vouched = json!({"crates": {"locked": 1, "none": 1}});
    assert_eq!(told.report["vouched"], vouched);
    let packages = &told.line["data"]["packages"]["crates"];
    let count = |name: &str| packages[name].as_u64().unwrap();
    assert_eq!(
        ["intact", "altered", "unconfirmed"].map(count),
        [1, 0, 1],
        "{packages}"
    );

    // One that the commit has as it ran is the commit's, though another file there is not.
    world.write(&format!("{at}/lib/okapi"), &Body::File("1".into()));
    world.track(TOP);
    world.write(&format!("{TOP}/heron"), &Body::File("1".into()));
    let told = run();
    assert_eq!(told.report["vouched"], json!({}), "{}", told.report);
    let why = json!([{"why": "other-files", "count": 1, "in": [{"path": TOP, "count": 1}]}]);
    assert_eq!(told.report["reasons"], why);
}

/// Class: an altered crate taken for files of the commit, by a list of cargo's that somebody wrote beside the folder that holds it, or in it.
#[test]
fn an_altered_crate_is_told_whatever_lists_the_commit_has() {
    for planted in [
        "rust/x/.cargo-checksum.json",
        "rust/.cargo-checksum.json",
        "rust/vendor/.cargo-checksum.json",
        "rust/vendor/zebra/lib/x/.cargo-checksum.json",
    ] {
        // The made-up `crates` has every `vendor` for its own.
        let world = World::new(&[&Npms, &CARGOS]);
        let good = release(&CARGOS, named("zebra", "1.0.0"), "1");
        let hash = world.publish(&CARGOS, &good.package, &CARGOS.pack(&good));
        let at = "rust/vendor/zebra";
        world.lock(&CARGOS, CARGOS.lock(), &[(at, &good.package, hash)]);
        world.install(&CARGOS, at, &good);
        world.write(&format!("{at}/lib/okapi"), &Body::File("2".into()));
        world.write(planted, &Body::File("{}".into()));
        world.track(".");
        for offline in [false, true] {
            let told = world.run(&[], offline);
            assert_eq!(told.report["result"], "differs", "{planted}");
            let why = json!([{"why": "packages-altered", "manager": "cargo", "count": 1}]);
            assert_eq!(told.report["reasons"], why, "{planted}");
            let list = &told.line["data"]["packages"]["cargo"]["alteredList"];
            assert_eq!(list[0]["path"], at, "{planted}");
        }
    }
}

/// Class: files that two managers speak for, or none. A package in the folder of another is that one's, whatever the lockfile and the cache of its
/// own manager say.
#[test]
fn what_is_in_a_package_of_another_manager_is_that_packages() {
    for outer in with_swift().into_iter().chain([&COMMITS as &dyn Tool]) {
        for inner in with_swift().into_iter().chain([&COMMITS as &dyn Tool]) {
            // Both have folders named `checkouts`.
            let is_swift = |one: &dyn Tool| matches!(one.name(), "swift" | "commits");
            if outer.name() == inner.name() || is_swift(outer) && is_swift(inner) {
                continue;
            }
            for order in [vec![outer, inner], vec![inner, outer]] {
                nested(outer, inner, &order);
            }
        }
    }
}

fn nested(outer: &'static dyn Tool, inner: &'static dyn Tool, order: &[&'static dyn Tool]) {
    let what = |what: &str| format!("{what}, with {} in it", inner.name());
    let world = World::new(order);
    let guest = release(inner, named("quagga", "1.0.0"), "1");
    let bytes = inner.pack(&guest);
    let own = format!("{}/quagga", inner.top());
    let at = format!("{}/zebra", outer.top());
    let hash = world.publish(inner, &guest.package, &bytes);
    let good = release(outer, named("zebra", "1.0.0"), "1");
    let mut host = good.clone();
    for (path, body) in inner.made(&guest, &bytes) {
        host.files.push((format!("{own}/{path}"), body));
    }
    // It is published with the other in it, and both lockfiles say who theirs is.
    let locked = world.publish(outer, &host.package, &outer.pack(&host));
    world.lock(outer, outer.lock(), &[(&at, &host.package, locked)]);
    let inside = format!("{at}/{own}");
    world.lock(inner, inner.lock(), &[(&inside, &guest.package, hash)]);
    world.install(outer, &at, &host);
    for offline in [true, false] {
        let told = world.run(&[], offline);
        told.check(&what("clean"), outer, Want::Clean(1));
        assert_eq!(told.line["data"]["packages"].get(inner.name()), None);
    }
    world.write(&format!("{inside}/lib/okapi"), &Body::File("2".into()));
    let told = world.run(&[], true);
    told.check(&what("one byte changed"), outer, Want::Altered);
    let list = &told.line["data"]["packages"][outer.name()]["alteredList"];
    assert_eq!(list[0]["path"], at, "{list}");
    assert_eq!(told.line["data"]["packages"].get(inner.name()), None);
    // As good as the other is by itself, this package was published without it.
    let locked = world.publish(outer, &good.package, &outer.pack(&good));
    world.lock(outer, outer.lock(), &[(&at, &good.package, locked)]);
    std::fs::remove_dir_all(world.at(&at)).unwrap();
    world.install(outer, &at, &good);
    let told = world.run(&[], true);
    told.check(&what("without it"), outer, Want::Clean(1));
    for (path, body) in inner.made(&guest, &bytes) {
        world.write(&format!("{inside}/{path}"), &body);
    }
    for offline in [false, true] {
        let told = world.run(&[], offline);
        told.check(&what("put there"), outer, Want::Altered);
    }
}

/// Class: a name that ends the word it is in, or is another path to who reads it. The folder is the project's to name.
#[test]
fn a_folder_of_any_name_is_told_as_it_is() {
    for tool in tools() {
        let world = World::new(&tools());
        let names = [
            ";kind=intact",
            "%2e%2e",
            "a%2Fb",
            "x\n#y",
            "z;manager=npm;claims=a@1",
        ];
        let folders = names.map(|name| format!("{}/{name}", tool.top()));
        let one = release(tool, named("zebra", "1.0.0"), "1");
        let hash = world.publish(tool, &one.package, &tool.pack(&one));
        let all = folders
            .iter()
            .map(|at| (&at[..], &one.package, hash.clone()));
        world.lock(tool, tool.lock(), &all.collect::<Vec<_>>());
        for folder in &folders {
            world.install(tool, folder, &one);
        }
        let mut want = folders.to_vec();
        want.sort();
        for offline in [false, true] {
            let told = world.run(&[], offline);
            told.check("folders", tool, Want::Clean(names.len() as u64));
            assert_eq!(told.report["untracked"]["paths"], json!(want));
        }
    }
}

/// A package can be published with a manifest that has another name. It is what was published, so its files count as they are, and the answer
/// says that there is one to look at.
#[test]
fn a_package_published_with_another_name_in_its_manifest_is_told() {
    for tool in tools() {
        let world = World::new(&tools());
        let mut one = release(tool, named("quagga", "1.0.0"), "1");
        one.package = named("zebra", "1.0.0");
        let hash = world.publish(tool, &one.package, &tool.pack(&one));
        let at = format!("{}/zebra", tool.top());
        world.lock(tool, tool.lock(), &[(&at, &one.package, hash)]);
        world.install(tool, &at, &one);
        for offline in [false, true] {
            let told = world.run(&[], offline);
            told.check("published so", tool, Want::Clean(1));
            assert_eq!(told.line["data"]["packages"][tool.name()]["doubted"], 1);
            let summary = told.report["summary"].as_str().unwrap();
            assert!(summary.contains(" does not agree: 1."), "{summary}");
        }
    }
}

/// The hash that the cases give a commit's folder is the one git gives it.
#[test]
fn the_commits_of_the_battery_are_as_git_makes_them() {
    let (world, at) = clean(&COMMITS, &[&COMMITS]);
    world.track(&at);
    let tree = git(&world.rig.at("p"), &["rev-parse", &format!("HEAD:{at}")]);
    let repository = world.rig.at("commits").join(repository("zebra"));
    git(&repository, &["init", "-q", "--bare"]);
    git(&repository, &["fsck", "--full", "--strict"]);
    let own = git(&repository, &["rev-parse", "refs/tags/1.0.0^{tree}"]);
    assert_eq!(own, tree);
}

/// Class: a name of the project in what a model reads. The record has them all.
#[test]
fn the_status_of_three_managers_has_their_counts_and_no_name() {
    let world = World::new(&with_swift());
    world.write(
        ".npmrc",
        &Body::File("proxy=http://gnu.example/\n".to_owned()),
    );
    world.track(".npmrc");
    for tool in with_swift() {
        let mut all = Vec::new();
        for name in ["zebra", "quagga"] {
            let one = release(tool, named(name, "1.0.0"), "1");
            let hash = world.publish(tool, &one.package, &tool.pack(&one));
            all.push((format!("{}/{name}", tool.top()), one, hash));
        }
        let each = all
            .iter()
            .map(|(at, one, hash)| (&at[..], &one.package, hash.clone()));
        world.lock(tool, tool.lock(), &each.collect::<Vec<_>>());
        for (at, one, _) in &all {
            world.install(tool, at, one);
        }
        // One altered, one that nothing is known of, and a file that is no package's.
        let top = tool.top();
        let evil = Body::File("2".to_owned());
        world.write(&format!("{top}/quagga/lib/okapi"), &evil);
        world.write(&format!("{top}/quagga/tapir"), &evil);
        let other = release(tool, named("bongo", "1.0.0"), "1");
        world.install(tool, &format!("{top}/bongo"), &other);
        world.write(&format!("{top}/heron.js"), &evil);
    }
    world.write("stork", &Body::File("1".to_owned()));
    let told = world.run(&[], false);
    let shown = &told.status["recent"][0];
    for tool in with_swift() {
        let vouched = match tool.step(false) {
            Some(step) => json!({"contradicted": 1, "none": 1, step: 1}),
            None => json!({"contradicted": 1, "none": 2}),
        };
        let name = tool.name();
        assert_eq!(shown["verification"]["vouched"][name], vouched, "{name}");
        let packages = &shown["envelope"]["data"]["packages"][name];
        let mut want = json!({
            "intact": 1, "altered": 1, "unconfirmed": 1, "doubted": 1, "loose": 1, "linked": 0,
        });
        if name == "npm" {
            want["settings"] = json!(["proxy"]);
        }
        assert_eq!(packages, &want, "{name}");
    }
    let vouched = shown["verification"]["vouched"].as_object().unwrap();
    assert_eq!(vouched.len(), with_swift().len());
    assert_eq!(told.report["result"], "differs");
    told.check_status("three managers");
    // The lists are known to be left out, and so they do not make the view one that is not whole.
    assert_eq!(shown.get("clipped"), None);
    let line = told.line.to_string();
    for name in NAMES {
        assert!(line.contains(name), "the record has no {name}");
    }
    // An address of the settings is in neither.
    assert!(!line.contains("gnu.example") && !told.status.to_string().contains("gnu.example"));
}
