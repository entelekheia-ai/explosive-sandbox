// SPDX-License-Identifier: Apache-2.0
//! The list that fixes what a run started from: the commit the project is at, and what the stage holds otherwise.
//! The plan's "The members and the root" (`project/plans/006-run-provenance.md`) has the forms.

use std::collections::{HashMap, HashSet};

use ref_id::{BuildParts, FragmentParts, Pair, QualifierValue};

use crate::repo::{Mode, NoCommit, Repo, hex};
use crate::stage::tree::{Entries, Id, Kind, in_git, split};
use crate::stage::{Contents, json_len, swhid};
use crate::state::Incomplete;

/// The most bytes the members have together as JSON. With as many and a full list of changes, some 200 runs stay in the
/// journal just after it was rotated.
const MAX_BYTES: usize = 256 << 10;
/// The most entries of the commit's trees that are looked at, the most bytes their paths have together, and the longest
/// path of one: those the stage lacks are held in memory.
const MAX_TRACKED: (usize, usize) = (1_000_000, 64 << 20);
const MAX_PATH: usize = 4096;
/// The most bytes of a package's name, and of its version.
const MAX_CLAIM: usize = 256;

/// The members of a run's `over=`, and the digest of them that is its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Members {
    pub list: Vec<String>,
    pub root: String,
    /// Why the list starts from no commit; `None` when it does.
    pub no_commit: Option<NoCommit>,
    /// Whether folders stand for members the bound left no room for.
    pub coarse: bool,
}

/// What is at a path that the base does not have so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    File { id: Id, exec: bool },
    Link(Id),
    Dir(Id),
    Absent,
}

/// What the other members replace parts of.
struct Base {
    state: String,
    /// The project's folder in the commit, when it is not the root.
    inside: Option<String>,
}

/// A path from the project's root, as the bytes git has it in, and what is there.
type Difference = (Vec<u8>, What);

/// The content of a stage, folder by folder.
struct Tree<'a> {
    entries: &'a Entries,
    ids: &'a HashMap<String, Id>,
    /// The names in each folder.
    names: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Tree<'a> {
    fn new(entries: &'a Entries, ids: &'a HashMap<String, Id>) -> Tree<'a> {
        let mut names: HashMap<&str, Vec<&str>> = HashMap::new();
        for path in entries.keys().filter(|path| !in_git(path)) {
            let (folder, name) = split(path);
            names.entry(folder).or_default().push(name);
        }
        Tree {
            entries,
            ids,
            names,
        }
    }

    /// `None` for a path that is not in the stage, and for one with no hash: a stage read whole has them all.
    fn what(&self, path: &str) -> Option<What> {
        let id = *self.ids.get(path)?;
        Some(match self.entries.get(path)?.kind {
            Kind::File { exec } => What::File { id, exec },
            Kind::Link => What::Link(id),
            Kind::Dir => What::Dir(id),
        })
    }

    /// Adds `path`, which the base does not have, and what is there. A folder that holds packages gives one
    /// difference for each.
    fn add(&self, path: String, out: &mut Vec<Difference>) {
        let Some(what) = self.what(&path) else {
            return;
        };
        if matches!(what, What::Dir(_)) && holds_packages(&path) {
            let names = self.names.get(path.as_str()).into_iter().flatten();
            let before = out.len();
            for name in names {
                self.add(format!("{path}/{name}"), out);
            }
            if out.len() > before {
                return;
            }
        }
        out.push((path.into_bytes(), what));
    }

    /// Adds what the folder at `path`, empty at the root, has otherwise than the tree object `tree`.
    fn compare(
        &self,
        repo: &Repo,
        tree: Id,
        path: &str,
        left: &mut (usize, usize),
        out: &mut Vec<Difference>,
    ) -> Result<(), NoCommit> {
        let mut tracked = HashSet::new();
        for entry in repo.tree(tree)? {
            let len = path.len() + 1 + entry.name.len();
            let rest = left.0.checked_sub(1).zip(left.1.checked_sub(len));
            *left = rest
                .filter(|_| len <= MAX_PATH)
                .ok_or(NoCommit::Unreadable)?;
            let mut bytes = path.as_bytes().to_vec();
            if !path.is_empty() {
                bytes.push(b'/');
            }
            bytes.extend(&entry.name);
            let here = std::str::from_utf8(&bytes).ok().map(str::to_owned);
            let Some((here, what)) = here.and_then(|p| self.what(&p).map(|what| (p, what))) else {
                out.push((bytes, What::Absent));
                continue;
            };
            let same = match (entry.mode, what) {
                (Mode::File { exec }, What::File { id, exec: is }) => id == entry.id && is == exec,
                (Mode::Link, What::Link(id)) | (Mode::Dir, What::Dir(id)) => id == entry.id,
                _ => false,
            };
            if !same && entry.mode == Mode::Dir && matches!(what, What::Dir(_)) {
                self.compare(repo, entry.id, &here, left, out)?;
            } else if !same {
                self.add(here, out);
            }
            tracked.insert(entry.name);
        }
        for name in self.names.get(path).into_iter().flatten() {
            if !tracked.contains(name.as_bytes()) {
                self.add(join(path, name), out);
            }
        }
        Ok(())
    }

    /// Puts the folders `depth` levels down in the place of the differences below them.
    fn coarsen(&self, differences: &mut Vec<Difference>, depth: usize) {
        let mut folders = HashSet::new();
        differences.retain(|(path, _)| {
            let mut slashes = path.iter().enumerate().filter(|(_, b)| **b == b'/');
            let Some((end, _)) = slashes.nth(depth - 1) else {
                return true;
            };
            folders.insert(path[..end].to_vec());
            false
        });
        for folder in folders {
            // A difference is below a folder of the stage, whose names are text.
            let what = std::str::from_utf8(&folder).ok().and_then(|f| self.what(f));
            differences.push((folder, what.unwrap_or(What::Absent)));
        }
    }
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Whether the folder at `path` has packages in it and is none: a `node_modules`, a scope in one, and pnpm's store.
fn holds_packages(path: &str) -> bool {
    let (above, name) = split(path);
    let in_modules = split(above).1 == "node_modules";
    name == "node_modules" || in_modules && (name.starts_with('@') || name == ".pnpm")
}

/// Composes the members of a stage read whole. `subject` is the type and the locator of the run's identifier,
/// `repo` the project's repository, and `manifest` gives the text of a file of the stage.
///
/// Gives up once `late()` is true, asked between steps: a list that depended on the time would give the same files
/// two roots. The scheme refuses no member, whatever a path or a name is; one it did would count as unread.
pub(crate) fn compose(
    subject: (&str, &str),
    entries: &Entries,
    contents: &Contents,
    repo: Result<Repo, NoCommit>,
    manifest: &dyn Fn(&str) -> Option<String>,
    late: &dyn Fn() -> bool,
) -> Result<Members, Incomplete> {
    let tree = Tree::new(entries, &contents.ids);
    let from_commit = repo.and_then(|repo| {
        let commit = repo.head()?;
        let mut differences = Vec::new();
        let mut left = MAX_TRACKED;
        tree.compare(
            &repo,
            repo.tree_of(commit)?,
            "",
            &mut left,
            &mut differences,
        )?;
        let base = Base {
            state: format!("git:{}", hex(&commit)),
            inside: Some(repo.inside().to_owned()).filter(|inside| !inside.is_empty()),
        };
        Ok((base, differences))
    });
    let (mut base, mut differences, no_commit) = match from_commit {
        Ok((commit, differences)) => (Some(commit), differences, None),
        // Next time it may be read in time, and the same files would have another root.
        Err(NoCommit::OutOfTime) => return Err(Incomplete::OutOfTime),
        Err(why) => {
            let mut differences = Vec::new();
            for name in tree.names.get("").into_iter().flatten() {
                tree.add((*name).to_owned(), &mut differences);
            }
            (None, differences, Some(why))
        }
    };
    // A path has one difference, so a member is written once however often the list is.
    let mut written: HashMap<Vec<u8>, String> = HashMap::new();
    let mut write = |base: &Option<Base>, differences: &[Difference]| {
        let mut list = Vec::with_capacity(differences.len() + 1);
        for difference in differences {
            if late() {
                return Err(Incomplete::OutOfTime);
            }
            let member = match written.get(&difference.0) {
                Some(member) => member.clone(),
                None => member(subject, difference, manifest).ok_or(Incomplete::Unreadable)?,
            };
            written
                .entry(difference.0.clone())
                .or_insert_with(|| member.clone());
            list.push(member);
        }
        list.sort_unstable();
        if let Some(Base { state, inside }) = base {
            // Which folder of the commit it is, or two folders of one repository would read alike.
            let inside = inside.as_deref().map(|path| encode(path.as_bytes()));
            let kind = inside.is_some().then_some("base");
            let base = build(subject, state, inside.as_deref(), kind);
            list.insert(0, base.ok_or(Incomplete::Unreadable)?);
        }
        Ok(list)
    };
    let fits = |list: &[String]| list.iter().map(|m| json_len(m) + 1).sum::<usize>() <= MAX_BYTES;
    // A member takes over 64 bytes, so more than this are not written only to be thrown away.
    let may_fit = |differences: &[Difference]| differences.len() <= MAX_BYTES / 64;
    let mut coarse = false;
    let deepest = differences
        .iter()
        .map(|(path, _)| path.iter().filter(|b| **b == b'/').count())
        .max();
    let mut list = Vec::new();
    for depth in (1..=deepest.unwrap_or(0) + 1).rev() {
        if late() {
            return Err(Incomplete::OutOfTime);
        }
        tree.coarsen(&mut differences, depth);
        coarse = depth <= deepest.unwrap_or(0);
        if may_fit(&differences) {
            list = write(&base, &differences)?;
            if fits(&list) {
                break;
            }
        }
        if depth == 1 {
            // The root folder alone has too many: one member for all of it.
            base = Some(Base {
                state: swhid(
                    Kind::Dir,
                    contents.ids.get("").ok_or(Incomplete::Unreadable)?,
                ),
                inside: None,
            });
            differences.clear();
            list = write(&base, &differences)?;
            coarse = true;
        }
    }
    Ok(Members {
        root: ref_id::digest(&list).map_err(|_| Incomplete::Unreadable)?,
        list,
        no_commit,
        coarse,
    })
}

fn member(
    subject: (&str, &str),
    (path, what): &Difference,
    manifest: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let (state, kind) = match what {
        What::File { id, exec } => (
            swhid(Kind::File { exec: *exec }, id),
            exec.then_some("exec"),
        ),
        What::Link(id) => (swhid(Kind::Link, id), Some("link")),
        What::Dir(id) => (swhid(Kind::Dir, id), Some("dir")),
        What::Absent => ("none".to_owned(), Some("absent")),
    };
    if matches!(what, What::Dir(_))
        && let Ok(path) = std::str::from_utf8(path)
        && let Some(package) = package(path, &state, manifest)
    {
        return Some(package);
    }
    build(subject, &state, Some(&encode(path)), kind)
}

fn build(
    (r#type, locator): (&str, &str),
    state: &str,
    path: Option<&str>,
    kind: Option<&str>,
) -> Option<String> {
    let fragment = path.map(|path| FragmentParts::Full {
        path: path.to_owned(),
        refinements: kind
            .map(|kind| Pair {
                key: "kind".into(),
                value: kind.into(),
            })
            .into_iter()
            .collect(),
    });
    ref_id::build(&BuildParts {
        r#type: r#type.into(),
        locator: locator.into(),
        qualifiers: vec![("state".into(), QualifierValue::Plain(state.into()))],
        fragment,
    })
    .ok()
}

/// The member of the folder at `path` as the package it says it is; `None` when it is in no `node_modules`, or says
/// nothing the scheme takes.
fn package(path: &str, state: &str, manifest: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let above = split(path).0;
    let scope = split(above);
    let modules = if scope.1.starts_with('@') {
        scope.0
    } else {
        above
    };
    if split(modules).1 != "node_modules" {
        return None;
    }
    let file = format!("{path}/package.json");
    let json: serde_json::Value = serde_json::from_str(&manifest(&file)?).ok()?;
    let text = |key: &str| json.get(key)?.as_str().filter(|t| t.len() <= MAX_CLAIM);
    let (name, version) = (text("name")?, text("version")?);
    let name = match name.strip_prefix('@') {
        Some(rest) => format!("%40{rest}"),
        None => name.to_owned(),
    };
    let built = ref_id::build(&BuildParts {
        r#type: "pkg".into(),
        locator: format!("npm/{name}@{version}"),
        qualifiers: vec![
            ("state".into(), QualifierValue::Plain(state.into())),
            ("corpus".into(), QualifierValue::Plain(file.clone())),
        ],
        fragment: None,
    })
    .ok()?;
    // The path must come back from it as it is.
    let parsed = ref_id::parse(&built).ok().filter(|p| p.status == "ok")?;
    let corpus = parsed.qualifiers.iter().find(|q| q.key == "corpus")?;
    (corpus.value == file).then_some(built)
}

/// The path [`encode`] wrote as `text`; `None` when it wrote no such text.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let mut digit = || char::from(bytes.next()?).to_digit(16);
        out.push((digit()? << 4 | digit()?) as u8);
    }
    (encode(&out) == text).then_some(out)
}

/// A path as a member's fragment holds it: `%`, `;`, control characters and bytes that are not UTF-8 as `%XX`, so two
/// paths never read alike.
pub(crate) fn encode(path: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(path.len());
    for chunk in path.utf8_chunks() {
        for c in chunk.valid().chars() {
            if matches!(c, '%' | ';') || c.is_control() {
                for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                    let _ = write!(out, "%{byte:02X}");
                }
            } else {
                out.push(c);
            }
        }
        for byte in chunk.invalid() {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests;
