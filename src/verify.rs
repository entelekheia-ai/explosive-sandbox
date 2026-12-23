// SPDX-License-Identifier: Apache-2.0
//! Compares what a recorded run started from with a commit. Nothing is checked out, no `git` runs and no filter is
//! applied: hashes are compared with hashes.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::compose::decode;
use crate::journal;
use crate::policy::Refusal;
use crate::repo::{Mode, NoCommit, Repo, hex};
use crate::stage::tree::Id;
use crate::state::StoredEntry;

/// How long the reading of the repository may take.
const BUDGET: Duration = Duration::from_secs(60);
/// The deepest folder of a commit that is read: a repository can nest them without end.
const MAX_DEPTH: usize = 256;
/// The most paths one list has.
const MAX_LISTED: usize = 1000;

/// What a comparison found. The paths come from the project: show them as data.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    /// Whether every file the commit tracks ran with the commit's content.
    pub verified: bool,
    pub summary: String,
    /// The run's identifier.
    pub run: String,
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
    /// tracked. A submodule is one, whatever it holds.
    pub folders: Paths,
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
    Absent,
}

/// What a run started from, as its members say.
#[derive(Debug, Default)]
struct Content {
    /// The commit under the rest.
    commit: Option<Id>,
    /// The hash of all of it, when that is the only member.
    root: Option<Id>,
    /// What replaces the commit's, or is all there is, by path.
    at: BTreeMap<Vec<u8>, Had>,
}

/// Compares the run `name` of the data directory `data`, by its local name or its identifier, with the commit `rev`
/// of the repository that holds `project`, at that folder of it.
///
/// Refuses a run that is not in the journal, one of which no list of files was kept, a commit that cannot be read, and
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
    let commit = repo
        .resolve(rev)
        .map_err(|e| unread("the commit asked for", e))?;
    let tree = |commit| repo.tree_of(commit);
    let target = tree(commit).map_err(|e| unread("the commit asked for", e))?;
    let base = content
        .commit
        .map(tree)
        .transpose()
        .map_err(|e| unread("the commit the run started from", e))?;
    let mut report = Report {
        run: entry.id.clone(),
        commit: hex(&commit),
        run_commit: content.commit.map(|c| hex(&c)),
        ..Default::default()
    };
    let mut compare = Compare {
        repo: &repo,
        content: &content,
        report: &mut report,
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
    let bad = report.differing.count + report.missing.count + report.folders.count;
    report.verified = bad == 0;
    report.summary = format!(
        "{} tracked files ran with the commit's content, {} differ, {} are missing, {} folders differ, {} paths are not tracked; the project's .git is not covered",
        report.matched,
        report.differing.count,
        report.missing.count,
        report.folders.count,
        report.untracked.count,
    );
    Ok(report)
}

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
    if entry.data.pointer("/files/root").is_some() {
        return Err(
            "the run was secure: only one hash over all its files was kept, and no list of them",
        );
    }
    let broken = "the list of the run's files is not one this version reads";
    let Some(members) = entry.sets.as_ref().and_then(|sets| sets.get("over")) else {
        return Err(
            "no list of files was kept for the run: it was refused before it had them, they were not read whole, or an earlier version recorded it",
        );
    };
    let line = serde_json::to_value(entry).map_err(|_| broken)?;
    if !ref_id::validate_envelope(&entry.id, &line).is_ok_and(|v| v.admissible) {
        return Err("the run's list of files is not the one its identifier was made from");
    }
    let mut content = Content::default();
    for (n, member) in members.iter().enumerate() {
        read_member(member, n == 0, &mut content).ok_or(broken)?;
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
        (path, Had::At(Mode::Dir, id("swh:1:dir:")?))
    } else if let Some(fragment) = &parsed.fragment {
        let kind = fragment.refinements.iter().find(|r| r.key == "kind");
        let had = match kind.map(|k| k.value.as_str()) {
            None => Had::At(Mode::File { exec: false }, id("swh:1:cnt:")?),
            Some("exec") => Had::At(Mode::File { exec: true }, id("swh:1:cnt:")?),
            Some("link") => Had::At(Mode::Link, id("swh:1:cnt:")?),
            Some("dir") => Had::At(Mode::Dir, id("swh:1:dir:")?),
            Some("absent") => Had::Absent,
            _ => return None,
        };
        (decode(&fragment.path)?, had)
    } else if first && state.starts_with("git:") {
        content.commit = Some(id("git:")?);
        return Some(());
    } else {
        content.root = Some(id("swh:1:dir:").filter(|_| first)?);
        return Some(());
    };
    content.at.insert(path, had).is_none().then_some(())
}

fn in_depth(prefix: &[u8]) -> Result<(), NoCommit> {
    if prefix.iter().filter(|b| **b == b'/').count() > MAX_DEPTH {
        return Err(NoCommit::Unreadable);
    }
    Ok(())
}

struct Compare<'a> {
    repo: &'a Repo,
    content: &'a Content,
    report: &'a mut Report,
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
        in_depth(prefix)?;
        let mut names: BTreeMap<Vec<u8>, [Option<(Mode, Id)>; 2]> = BTreeMap::new();
        for (side, tree) in [target, base].into_iter().enumerate() {
            for entry in tree.map_or(Ok(Vec::new()), |tree| self.repo.tree(tree))? {
                names.entry(entry.name).or_default()[side] = Some((entry.mode, entry.id));
            }
        }
        for path in self.under(prefix) {
            let rest = &path[prefix.len()..];
            let name = rest.split(|b| *b == b'/').next().unwrap_or(rest);
            names.entry(name.to_vec()).or_default();
        }
        for (name, [want, base]) in names {
            let path = [prefix, &name].concat();
            let had = match self.content.at.get(&path) {
                Some(had) => *had,
                None => base.map_or(Had::Absent, |(mode, id)| Had::At(mode, id)),
            };
            let recorded = self.content.at.contains_key(&path);
            let inside = [&path[..], b"/"].concat();
            // A folder that is not one member has its parts compared, unless both commits have it and nothing in it
            // is recorded apart.
            let apart = !recorded && self.under(&inside).next().is_some();
            let tree = |entry: Option<(Mode, Id)>| {
                entry
                    .filter(|(mode, _)| *mode == Mode::Dir)
                    .map(|(_, id)| id)
            };
            let is = match had {
                Had::At(mode, id) => Some((mode, id)),
                Had::Absent => None,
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
                (None, Some(_)) => self.report.untracked.add(&path),
                (Some((Mode::Submodule, _)), _) => self.report.folders.add(&path),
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
        in_depth(prefix)?;
        for entry in self.repo.tree(tree)? {
            let path = [prefix, &entry.name].concat();
            match entry.mode {
                Mode::Dir => self.each(entry.id, &[&path[..], b"/"].concat(), matched)?,
                Mode::Submodule => self.report.folders.add(&path),
                _ if matched => self.report.matched += 1,
                _ => self.report.missing.add(&path),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
