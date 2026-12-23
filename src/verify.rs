// SPDX-License-Identifier: Apache-2.0
//! Compares what a recorded run started from with a commit. Nothing is checked out, no `git` runs and no filter is
//! applied: hashes are compared with hashes.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::compose::decode;
use crate::journal;
use crate::packages::{is_tolerated, led_to};
use crate::policy::Refusal;
use crate::repo::{Mode, NoCommit, Repo, TreeEntry, hex};
use crate::stage::tree::{Id, object, split};
use crate::state::{FORMAT_VERSION, PackagesFound, StoredEntry};

/// How long the reading of the repository may take.
const BUDGET: Duration = Duration::from_secs(60);
/// The deepest folder of a commit that is read: a repository can nest them without end.
const MAX_DEPTH: usize = 256;
/// The longest path of a commit that is read, as the system's own bound is lower.
const MAX_PATH: usize = 4096;
/// The most entries of trees read in one comparison: the names of every folder on the way down are held in memory.
const MAX_ENTRIES: usize = 2_000_000;
/// The most paths one list has.
const MAX_LISTED: usize = 1000;

/// The answer in a word.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Outcome {
    /// Something is not as the commit or the published package has it.
    #[default]
    Differs,
    /// Nothing differs, and there was nothing to compare a part with: a file that is neither the commit's nor a
    /// published package's, an installed package, or a submodule.
    Unconfirmed,
    /// Every file the run had is the commit's or a published package's, and every one the commit tracks was there. Only
    /// what npm itself writes beside the packages is neither: its own list, and the links to their commands.
    Verified,
}

/// What a comparison found. The paths come from the project: show them as data.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    pub result: Outcome,
    pub summary: String,
    /// The run's identifier.
    pub run: String,
    /// How the run ended; after `interrupted` its command may not have started.
    pub verdict: String,
    pub commit: String,
    /// The commit the project was at when it ran; absent when it was at none that could be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_commit: Option<String>,
    /// The files the commit tracks that ran with its content.
    pub matched: u64,
    /// Tracked, and other content, kind or mode ran.
    pub differing: Paths,
    /// Tracked, and not there when it ran.
    pub missing: Paths,
    /// Folders recorded as one, which differ from the commit's: a file in them differs, is missing or is not
    /// tracked.
    pub folders: Paths,
    /// The commit's submodules: each names a commit of another repository, which is not read, so none is verified.
    pub submodules: Paths,
    /// How the installed npm packages compared with the published ones when it ran, with their names; absent when there
    /// was none. The names are what the packages declare.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packages: Option<serde_json::Value>,
    /// There when it ran, and not tracked by the commit. A folder stands for all in it.
    pub untracked: Paths,
}

/// Some paths, and how many there are.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Paths {
    pub count: u64,
    /// The first 1000.
    pub paths: Vec<String>,
}

impl Paths {
    fn add(&mut self, path: &[u8]) {
        self.count += 1;
        if self.paths.len() < MAX_LISTED {
            self.paths.push(String::from_utf8_lossy(path).into_owned());
        }
    }
}

/// What a run had at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Had {
    At(Mode, Id),
    /// A package, by the hash of its own files.
    Package(Id),
    Absent,
}

/// What a run started from, as its members say.
#[derive(Debug, Default)]
struct Content {
    /// The commit under the rest, and the project's folder in it.
    commit: Option<(Id, Vec<u8>)>,
    /// The hash of all of it, when that is the only member.
    root: Option<Id>,
    /// The members that say of a package that it was altered.
    altered: u64,
    /// And of one that nothing confirms.
    unconfirmed: u64,
    /// What replaces the commit's, or is all there is, by path.
    at: BTreeMap<Vec<u8>, Had>,
}

/// Compares the run `name` of the data directory `data`, by its local name or its identifier, with the commit `rev`
/// of the repository that holds `project`, at that folder of it.
///
/// Refuses a run that is not in the journal, one no command of which ran, one of another folder of the repository, one of which no list of files was kept, a commit that cannot be read, and
/// a repository that lacks the commit the run started from.
pub(crate) fn verify(
    data: &Path,
    name: &str,
    project: &Path,
    rev: &str,
) -> Result<Report, Refusal> {
    crate::data::check_private(&crate::data::canonical(data))?;
    let refuse = |why: &str| Refusal::unkeyed(why.to_owned());
    let entry = journal::find(data, name)
        .map_err(|e| Refusal::unkeyed(format!("cannot read the journal: {e}")))?
        .ok_or_else(|| refuse("the journal has no such run; it keeps the latest ones"))?;
    let content = content_of(&entry).map_err(refuse)?;
    let repo = Repo::of(project, BUDGET).map_err(|e| unread("the repository", e))?;
    if let Some((_, inside)) = &content.commit
        && inside != repo.inside().as_bytes()
    {
        return Err(Refusal::unkeyed(format!(
            "the run was of the folder {:?} of its repository, and --repo is {:?}",
            String::from_utf8_lossy(inside),
            repo.inside()
        )));
    }
    let commit = repo
        .resolve(rev)
        .map_err(|e| unread("the commit asked for", e))?;
    let tree = |commit| repo.tree_of(commit);
    let target = tree(commit).map_err(|e| unread("the commit asked for", e))?;
    let base = content
        .commit
        .as_ref()
        .map(|(commit, _)| tree(*commit))
        .transpose()
        .map_err(|e| unread("the commit the run started from", e))?;
    let mut report = Report {
        run: entry.id.clone(),
        verdict: entry
            .data
            .pointer("/verdict/verdict")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned(),
        commit: hex(&commit),
        run_commit: content.commit.as_ref().map(|(c, _)| hex(c)),
        ..Default::default()
    };
    let mut unknown = 0;
    let mut compare = Compare {
        unknown: &mut unknown,
        repo: &repo,
        content: &content,
        report: &mut report,
        left: MAX_ENTRIES,
    };
    let done = match content.root {
        Some(root) if root != target => {
            compare.report.folders.add(b".");
            Ok(())
        }
        Some(_) => compare.all_match(target),
        None => compare.folder(Some(target), base, b""),
    };
    done.map_err(|e| unread("a folder of the repository", e))?;
    let packages = packages_of(&entry)?;
    // A folder can stand for packages in the list, and the counts are not under the identifier.
    let altered = packages.as_ref().map_or(0, |p| p.altered);
    let altered = altered.max(content.altered);
    let unconfirmed = packages.as_ref().map_or(0, |p| p.unconfirmed);
    let links = compare
        .links(target, packages.as_ref())
        .map_err(|e| unread("a folder of the repository", e))?;
    let settings = packages.as_ref().map_or(0, |p| p.npmrc.len() as u64);
    let unconfirmed = unconfirmed.max(content.unconfirmed)
        + packages.as_ref().map_or(0, |p| p.loose)
        + unknown
        + links
        + settings
        + report.submodules.count;
    let packages = packages.map_or(String::new(), |p| {
        format!(
            " of the installed packages {} are as published, {} are altered and {} could not be confirmed, {} are doubtful by their name or source, {} paths beside them are no package, and {} are links to the project's folders, {links} of them not known to be the commit's;{}",
            p.intact, p.altered, p.unconfirmed, p.doubted, p.loose, p.linked,
            if p.npmrc.is_empty() { "" } else { " a .npmrc of the project has settings by which npm can have been given other packages than the registry's;" }
        )
    });
    report.packages = entry.data.get("packages").cloned();
    let bad = altered + report.differing.count + report.missing.count + report.folders.count;
    report.result = match (bad, unconfirmed) {
        (0, 0) => Outcome::Verified,
        (0, _) => Outcome::Unconfirmed,
        _ => Outcome::Differs,
    };
    let from = match report.run_commit {
        Some(_) => "",
        None => "the run started from no commit, and was compared by its hashes alone: ",
    };
    report.summary = format!(
        "{from}{} tracked files ran with the commit's content, {} differ, {} are missing, {} folders differ, {} submodules cannot be compared, {} paths are not tracked,{packages} the project's .git is not covered",
        report.matched,
        report.differing.count,
        report.missing.count,
        report.folders.count,
        report.submodules.count,
        report.untracked.count,
    );
    Ok(report)
}

/// The counts of packages in `entry`; `None` when it has none.
fn packages_of(entry: &StoredEntry) -> Result<Option<PackagesFound>, Refusal> {
    let packages = entry.data.get("packages").cloned();
    packages
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| Refusal::unkeyed(UNKNOWN_FORM.to_owned()))
}

/// Why an entry that says something this version does not know is not judged.
const UNKNOWN_FORM: &str = "the list of the run's files is not one this version reads";

fn unread(what: &str, why: NoCommit) -> Refusal {
    Refusal::unkeyed(match why {
        NoCommit::NoRepository => "the folder is in no git repository".to_owned(),
        NoCommit::NoSuchCommit => format!("{what} is not in the repository, or has no such folder"),
        NoCommit::Unreadable => format!("{what} cannot be read, or is not in the repository"),
        NoCommit::OutOfTime => format!("{what} could not be read within {BUDGET:?}"),
    })
}

/// What the members of `entry` say, or why they say nothing.
fn content_of(entry: &StoredEntry) -> Result<Content, &'static str> {
    let data = &entry.data;
    if data.pointer("/verdict/verdict").and_then(|v| v.as_str()) == Some("refused") {
        return Err("the run was refused: no command ran on any file");
    }
    if data.pointer("/files/root").is_some() {
        return Err(
            "the run was secure: only one hash over all its files was kept, and no list of them",
        );
    }
    let broken = UNKNOWN_FORM;
    let Some(members) = entry.sets.as_ref().and_then(|sets| sets.get("over")) else {
        return Err(
            "no list of files was kept for the run: it was refused before it had them, they were not read whole, or an earlier version recorded it",
        );
    };
    let ours = data.get("formatVersion").and_then(|v| v.as_u64()) == Some(FORMAT_VERSION.into());
    if !ours || !entry.id.contains(";over=sha256:") || data.pointer("/files/incomplete").is_some() {
        return Err(broken);
    }
    let line = serde_json::to_value(entry).map_err(|_| broken)?;
    if !ref_id::validate_envelope(&entry.id, &line).is_ok_and(|v| v.admissible) {
        return Err("the run's list of files is not the one its identifier was made from");
    }
    let mut content = Content::default();
    for (n, member) in members.iter().enumerate() {
        read_member(member, n == 0, &mut content).ok_or(broken)?;
    }
    // A folder that is one member says all there is in it, and the root of all says everything.
    let above = |path: &[u8]| {
        let mut ends = (0..path.len()).filter(|i| path[*i] == b'/');
        // A package's hash says nothing of those installed in it.
        ends.any(|end| !matches!(content.at.get(&path[..end]), None | Some(Had::Package(_))))
    };
    if content.root.is_some() && members.len() > 1 || content.at.keys().any(|p| above(p)) {
        return Err(broken);
    }
    Ok(content)
}

/// Adds what `member` says to `content`; `None` when it has another form than the composition writes.
fn read_member(member: &str, first: bool, content: &mut Content) -> Option<()> {
    let parsed = ref_id::parse(member).ok().filter(|p| p.status == "ok")?;
    let qualifier = |key: &str| {
        let found = parsed.qualifiers.iter().find(|q| q.key == key);
        found.map(|q| q.value.as_str())
    };
    let state = qualifier("state")?;
    let id = |form: &str| crate::repo::id_of(state.strip_prefix(form)?);
    let (path, had) = if let Some(file) = qualifier("corpus") {
        let path = file.strip_suffix("/package.json")?.as_bytes().to_vec();
        let had = Had::Package(id("swh:1:dir:")?);
        (path, had)
    } else if let Some(fragment) = &parsed.fragment {
        let kind = fragment.refinements.iter().find(|r| r.key == "kind");
        let had = match kind.map(|k| k.value.as_str()) {
            None => Had::At(Mode::File { exec: false }, id("swh:1:cnt:")?),
            Some("exec") => Had::At(Mode::File { exec: true }, id("swh:1:cnt:")?),
            Some("link") => Had::At(Mode::Link, id("swh:1:cnt:")?),
            Some("dir") => Had::At(Mode::Dir, id("swh:1:dir:")?),
            Some(standing @ ("intact" | "altered" | "unconfirmed")) => {
                content.altered += u64::from(standing == "altered");
                content.unconfirmed += u64::from(standing == "unconfirmed");
                Had::Package(id("swh:1:dir:")?)
            }
            Some("absent") => Had::Absent,
            Some("base") if first => {
                content.commit = Some((id("git:")?, decode(&fragment.path)?));
                return Some(());
            }
            _ => return None,
        };
        (decode(&fragment.path)?, had)
    } else if first && state.starts_with("git:") {
        content.commit = Some((id("git:")?, Vec::new()));
        return Some(());
    } else {
        content.root = Some(id("swh:1:dir:").filter(|_| first)?);
        return Some(());
    };
    content.at.insert(path, had).is_none().then_some(())
}

/// An error for a path over the bounds.
fn within(path: &[u8]) -> Result<(), NoCommit> {
    let depth = path.iter().filter(|b| **b == b'/').count();
    if depth > MAX_DEPTH || path.len() > MAX_PATH {
        return Err(NoCommit::Unreadable);
    }
    Ok(())
}

struct Compare<'a> {
    repo: &'a Repo,
    content: &'a Content,
    report: &'a mut Report,
    /// How many of the untracked are not known to be anyone's: neither a published package nor npm's own.
    unknown: &'a mut u64,
    /// The entries of trees that may still be read.
    left: usize,
}

impl Compare<'_> {
    /// Compares the folder at `prefix`, which ends in a slash or is empty: `target` is the tree the commit has there,
    /// `base` the one the run's own commit has.
    fn folder(
        &mut self,
        target: Option<Id>,
        base: Option<Id>,
        prefix: &[u8],
    ) -> Result<(), NoCommit> {
        // Each name with what the commit has at it, and what the run had by its own commit.
        within(prefix)?;
        let mut names: BTreeMap<Vec<u8>, [Option<(Mode, Id)>; 2]> = BTreeMap::new();
        for (side, tree) in [target, base].into_iter().enumerate() {
            for entry in tree.map_or(Ok(Vec::new()), |tree| self.read(tree))? {
                names.entry(entry.name).or_default()[side] = Some((entry.mode, entry.id));
            }
        }
        for path in self.under(prefix) {
            let rest = &path[prefix.len()..];
            let name = rest.split(|b| *b == b'/').next().unwrap_or(rest);
            names.entry(name.to_vec()).or_default();
        }
        for (name, [want, base]) in names {
            self.repo.in_time()?;
            within(&name)?;
            let path = [prefix, &name].concat();
            let had = match self.content.at.get(&path) {
                Some(had) => *had,
                None => base.map_or(Had::Absent, |(mode, id)| Had::At(mode, id)),
            };
            let recorded = self.content.at.contains_key(&path);
            let inside = [&path[..], b"/"].concat();
            // A folder that is not one member has its parts compared, unless both commits have it and nothing in it
            // is recorded apart.
            let is_package = matches!(had, Had::Package(_));
            let apart = (!recorded || is_package) && self.under(&inside).next().is_some();
            let tree = |entry: Option<(Mode, Id)>| {
                entry
                    .filter(|(mode, _)| *mode == Mode::Dir)
                    .map(|(_, id)| id)
            };
            let is = match had {
                Had::At(mode, id) => Some((mode, id)),
                Had::Absent => None,
                Had::Package(id) => {
                    match want {
                        // It is the commit's when nothing is installed in it, on either side.
                        Some((Mode::Dir, tracked)) if tracked == id && !apart => {
                            self.all_match(id)?;
                        }
                        Some(_) => self.report.folders.add(&path),
                        // An intact one is known, and any other has been counted by its standing.
                        None => self.report.untracked.add(&path),
                    }
                    if apart {
                        self.folder(None, None, &inside)?;
                    }
                    continue;
                }
            };
            if apart {
                if want.is_some() && tree(want).is_none() {
                    self.report.differing.add(&path);
                }
                self.folder(tree(want), tree(is), &inside)?;
                continue;
            }
            match (want, is) {
                (None, None) => {}
                (None, Some((mode, _))) => {
                    self.report.untracked.add(&path);
                    *self.unknown += u64::from(!self.is_npms(&path, mode));
                }
                (Some((Mode::Submodule, _)), _) => self.report.submodules.add(&path),
                (Some((Mode::Dir, id)), None) => self.each(id, &inside, false)?,
                (Some(_), None) => self.report.missing.add(&path),
                (Some((Mode::Dir, a)), Some((Mode::Dir, b))) if a == b => self.all_match(a)?,
                (Some((Mode::Dir, _)), Some((Mode::Dir, _))) if recorded => {
                    self.report.folders.add(&path);
                }
                (Some((Mode::Dir, a)), Some((Mode::Dir, b))) => {
                    self.folder(Some(a), Some(b), &inside)?;
                }
                (Some(want), Some(is)) if want == is => self.report.matched += 1,
                // A folder where the commit has a file, or the other way round, differs as one path.
                (Some(_), Some(_)) => self.report.differing.add(&path),
            }
        }
        Ok(())
    }

    fn read(&mut self, tree: Id) -> Result<Vec<TreeEntry>, NoCommit> {
        let entries = self.repo.tree(tree)?;
        self.left = self
            .left
            .checked_sub(entries.len())
            .ok_or(NoCommit::Unreadable)?;
        Ok(entries)
    }

    /// Whether what is at `path` is there by npm, or by a rule: its own list, a link beside the packages and the folder
    /// of links to their commands, both judged when the run was recorded and counted as loose if they were not that, and a
    /// file whose name is tolerated.
    fn is_npms(&self, path: &[u8], mode: Mode) -> bool {
        let Ok(path) = std::str::from_utf8(path) else {
            return false;
        };
        let (folder, name) = split(path);
        let in_modules = |path: &str| split(path).1 == "node_modules";
        let is_file = matches!(mode, Mode::File { .. });
        let scoped = split(folder).1.starts_with('@') && in_modules(split(folder).0);
        let beside = in_modules(folder) || scoped;
        let command = split(folder).1 == ".bin" && in_modules(split(folder).0);
        is_file && (is_tolerated(path) || in_modules(folder) && name == ".package-lock.json")
            || mode == Mode::Link && (beside || command)
            || mode == Mode::Dir && in_modules(folder) && name == ".bin"
    }

    /// How many of the links of `packages` are not known to lead to a folder the commit tracks: the target is not the
    /// one the list of files has, or it was recorded apart, or it is not in the tree `target`.
    fn links(&mut self, target: Id, packages: Option<&PackagesFound>) -> Result<u64, NoCommit> {
        let Some(packages) = packages else {
            return Ok(0);
        };
        let mut known = 0;
        for link in packages.linked_list.iter().flatten() {
            let written = object("blob", link.target.as_bytes()).ok();
            // One with no member of its own is the commit's.
            let at = self.content.at.get(link.path.as_bytes());
            let is_it =
                written.is_some_and(|id| at.is_none_or(|had| *had == Had::At(Mode::Link, id)));
            let Some(to) = led_to(&link.path, &link.target).filter(|_| is_it) else {
                continue;
            };
            let mut ends = to.match_indices('/').map(|(at, _)| at).chain([to.len()]);
            let apart = ends.any(|end| self.content.at.contains_key(&to.as_bytes()[..end]));
            if !apart && !to.is_empty() && self.is_folder(target, &to)? {
                known += 1;
            }
        }
        Ok(packages.linked.saturating_sub(known))
    }

    /// Whether `path` is a folder in the tree `tree`.
    fn is_folder(&mut self, mut tree: Id, path: &str) -> Result<bool, NoCommit> {
        for step in path.split('/') {
            let entry = self.read(tree)?;
            let below = entry.into_iter().find(|e| e.name == step.as_bytes());
            let Some(below) = below.filter(|e| e.mode == Mode::Dir) else {
                return Ok(false);
            };
            tree = below.id;
        }
        Ok(true)
    }

    /// The paths recorded apart that start with `prefix`.
    fn under<'b>(&'b self, prefix: &'b [u8]) -> impl Iterator<Item = &'b Vec<u8>> {
        self.content
            .at
            .range(prefix.to_vec()..)
            .map(|(path, _)| path)
            .take_while(move |path| path.starts_with(prefix))
    }

    /// Counts the files of `tree` as matched.
    fn all_match(&mut self, tree: Id) -> Result<(), NoCommit> {
        self.each(tree, b"", true)
    }

    /// Counts every file of `tree`, which is at `prefix`, as matched or adds it as missing. A submodule in it is a
    /// folder that cannot be compared.
    fn each(&mut self, tree: Id, prefix: &[u8], matched: bool) -> Result<(), NoCommit> {
        within(prefix)?;
        for entry in self.read(tree)? {
            self.repo.in_time()?;
            within(&entry.name)?;
            let path = [prefix, &entry.name].concat();
            match entry.mode {
                Mode::Dir => self.each(entry.id, &[&path[..], b"/"].concat(), matched)?,
                Mode::Submodule => self.report.submodules.add(&path),
                _ if matched => self.report.matched += 1,
                _ => self.report.missing.add(&path),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
