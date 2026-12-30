// SPDX-License-Identifier: Apache-2.0
//! The list that fixes what a run started from: the commit the project is at, and what the stage holds otherwise.
//! The plan's "The members and the root" (`project/plans/006-run-provenance.md`) has the forms.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use ref_id::{BuildParts, FragmentParts, Pair, QualifierValue};

use crate::packages::compare::{Compared, Installed};
use crate::packages::{Found, Package, above};
use crate::repo::{Mode, NoCommit, Repo, hex};
use crate::spec::{TESTS, is_test};
use crate::stage::tree::{Entries, Id, Kind, folder_of, in_git, split};
use crate::stage::{Contents, json_len, swhid};
use crate::state::Incomplete;

/// The most bytes the members have together as JSON. With as many and a full list of changes, some 100 runs stay in the
/// journal just after it was rotated.
const MAX_BYTES: usize = 512 << 10;
/// The most entries of the commit's trees that are looked at, the most bytes their paths have together, and the longest
/// path of one: those the stage lacks are held in memory.
const MAX_TRACKED: (usize, usize) = (1_000_000, 64 << 20);
const MAX_PATH: usize = 4096;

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
    File {
        id: Id,
        exec: bool,
    },
    Link(Id),
    Dir(Id),
    /// A package, by the hash of its own files: what is installed in it is not in it.
    Package(Id),
    /// A file that is let through wherever it is.
    Tolerated(Id),
    /// A test file of the spec, which is no file of the project.
    Test(Id),
    /// What the package manager with this name put beside its packages in a folder of them and below it, as a folder that has nothing else.
    Links(Id, &'static str),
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

/// Files by their path in a folder, as [`folder_of`] takes them.
type Files = Vec<(String, Kind, Id)>;

/// The content of a stage, folder by folder.
struct Tree<'a> {
    entries: &'a Entries,
    ids: &'a HashMap<String, Id>,
    /// The packages, by their manager.
    found: &'a [Found],
    tolerated: &'a HashSet<String>,
    /// The test files.
    tests: &'a HashSet<String>,
    /// Those of [`Found::placed`] that are not tracked, met on the way.
    folded: RefCell<Vec<String>>,
    /// The names in each folder.
    names: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Tree<'a> {
    fn new(entries: &'a Entries, contents: &'a Contents) -> Tree<'a> {
        let mut names: HashMap<&str, Vec<&str>> = HashMap::new();
        for path in entries.keys().filter(|path| !in_git(path)) {
            let (folder, name) = split(path);
            names.entry(folder).or_default().push(name);
        }
        Tree {
            entries,
            ids: &contents.ids,
            found: &contents.packages,
            tolerated: &contents.tolerated,
            tests: &contents.tests,
            folded: RefCell::default(),
            names,
        }
    }

    /// The package at `path`, and what is known of those of its manager.
    fn package_at(&self, path: &str) -> Option<(&'a Found, &'a Installed)> {
        let mut each = self.found.iter();
        each.find_map(|found| Some((found, found.packages.get(path)?)))
    }

    /// `None` for a path that is not in the stage, and for one with no hash: a stage read whole has them all.
    fn what(&self, path: &str) -> Option<What> {
        let id = *self.ids.get(path)?;
        // Before packages and tolerated files: a test file is neither.
        if self.tests.contains(path) {
            return Some(What::Test(id));
        }
        if let Some((found, _)) = self.package_at(path) {
            return self.own(found, path).map(What::Package);
        }
        Some(match self.entries.get(path)?.kind {
            _ if self.tolerated.contains(path) => What::Tolerated(id),
            Kind::File { exec } => What::File { id, exec },
            Kind::Link => What::Link(id),
            Kind::Dir => What::Dir(id),
        })
    }

    /// The hash of the package's folder at `path`, by its files alone: without the packages installed in it, the
    /// files that are tolerated anywhere and empty folders, so that a package has one hash wherever it is and whatever is
    /// installed in it. The first two have members of their own, and so have the folders of a package that was not compared
    /// ([`Tree::bare`]).
    fn own(&self, found: &Found, path: &str) -> Option<Id> {
        let below = format!("{path}/");
        let inside = self.entries.range(below.clone()..);
        let inside = inside.take_while(|(path, _)| path.starts_with(&below));
        let own = inside.filter(|(path, e)| {
            let rest = &path[below.len()..];
            e.kind != Kind::Dir && !found.is_nested(rest) && !self.tolerated.contains(path.as_str())
        });
        let files: Option<Vec<_>> = own
            .map(|(path, e)| {
                let id = *self.ids.get(path)?;
                Some((path[below.len()..].to_owned(), e.kind, id))
            })
            .collect();
        folder_of(files?.into_iter())
    }

    /// The outermost folders of the package at `path` that have no file but those that are tolerated anywhere, without those of the packages
    /// installed in it. The hash of the package says nothing of them.
    fn bare(&self, found: &Found, path: &str) -> Vec<&'a str> {
        let below = format!("{path}/");
        let inside = self.entries.range(below.clone()..);
        let inside = inside.take_while(|(path, _)| path.starts_with(&below));
        let (mut folders, mut filled) = (Vec::new(), HashSet::new());
        for (path, entry) in inside.filter(|(path, _)| !found.is_nested(&path[below.len()..])) {
            if entry.kind == Kind::Dir {
                folders.push(path.as_str());
            } else if !self.tolerated.contains(path.as_str()) {
                filled.extend(above(path));
            }
        }
        // A folder comes before those in it.
        let mut bare: Vec<&str> = Vec::new();
        let mut met = HashSet::new();
        for folder in folders.into_iter().filter(|f| !filled.contains(f)) {
            if !above(folder).any(|up| met.contains(up)) {
                bare.push(folder);
                met.insert(folder);
            }
        }
        bare
    }

    /// Adds `path`, which the base has otherwise, and what is there.
    fn add_changed(&self, path: String, out: &mut Vec<Difference>) {
        self.add(path, true, out);
    }

    /// Adds `path`, which the base does not have.
    fn add_new(&self, path: String, out: &mut Vec<Difference>) {
        self.add(path, false, out);
    }

    /// Adds `path` and what is there. A folder that holds packages gives one
    /// difference for each.
    /// A link to a package is only noted when it is not `tracked`: one member stands for all of them.
    fn add(&self, path: String, tracked: bool, out: &mut Vec<Difference>) {
        let Some(what) = self.what(&path) else {
            return;
        };
        if !tracked && self.found.iter().any(|found| found.placed.contains(&path)) {
            self.folded.borrow_mut().push(path);
            return;
        }
        if let Some((found, package)) = self.package_at(&path) {
            // Of one that was compared it is known whether a folder without files is more than was published.
            let bare = match package.is_compared() {
                true => Vec::new(),
                false => self.bare(found, &path),
            };
            let installed = found.nested_in(&path);
            if let Some(installed) = installed.filter(|at| self.entries.contains_key(at)) {
                self.add(installed, tracked, out);
            }
            let below = format!("{path}/");
            let inside = self.entries.range(below.clone()..);
            let inside = inside.take_while(|(path, _)| path.starts_with(&below));
            for (path, _) in inside.filter(|(path, _)| self.tolerated.contains(path.as_str())) {
                let is_in = |bare: &&str| {
                    let rest = path.strip_prefix(*bare);
                    rest.is_some_and(|rest| rest.starts_with('/'))
                };
                // The member of a folder says all there is in it.
                if !found.is_nested(&path[below.len()..]) && !bare.iter().any(is_in) {
                    self.add(path.clone(), tracked, out);
                }
            }
            for bare in bare {
                self.add(bare.to_owned(), tracked, out);
            }
        }
        // A folder that holds packages or test files is not one difference, but what else is in it is.
        let is_open = self.found.iter().any(|f| f.holds.contains(&path))
            || !self.tests.is_empty() && near_tests(&path);
        if matches!(what, What::Dir(_)) && is_open {
            let before = (out.len(), self.folded.borrow().len());
            for name in self.names.get(path.as_str()).into_iter().flatten() {
                self.add(format!("{path}/{name}"), tracked, out);
            }
            if (out.len(), self.folded.borrow().len()) != before {
                return;
            }
        }
        out.push((path.into_bytes(), what));
    }

    /// One difference for the links noted below each outermost folder of packages.
    fn links(&self, out: &mut Vec<Difference>) {
        // Each is of one manager alone.
        let mut tops: BTreeMap<(String, &'static str), Files> = BTreeMap::new();
        for path in self.folded.take() {
            let mut each = self.found.iter();
            let top = each.find_map(|found| Some((found.top_of(&path)?, found.manager)));
            let what = self.ids.get(&path).zip(self.entries.get(&path));
            if let Some(((top, manager), (id, entry))) = top.zip(what) {
                let one = (path[top.len() + 1..].to_owned(), entry.kind, *id);
                tops.entry((top.to_owned(), manager)).or_default().push(one);
            }
        }
        for ((top, manager), links) in tops {
            if let Some(id) = folder_of(links.into_iter()) {
                out.push((top.into_bytes(), What::Links(id, manager)));
            }
        }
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
        for entry in repo.tree_within(tree, *left)? {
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
                (Mode::File { exec: false }, What::Tolerated(id)) => id == entry.id,
                (Mode::Link, What::Link(id)) | (Mode::Dir, What::Dir(id)) => id == entry.id,
                _ => false,
            };
            // The hash of a folder with a test file can be the commit's, and the test file is not.
            let same =
                same && !(entry.mode == Mode::Dir && !self.tests.is_empty() && near_tests(&here));
            let folder = matches!(what, What::Dir(_)) && !same;
            if folder && entry.mode == Mode::Dir {
                self.compare(repo, entry.id, &here, left, out)?;
            } else if !same {
                self.add_changed(here, out);
            }
            tracked.insert(entry.name);
        }
        for name in self.names.get(path).into_iter().flatten() {
            if !tracked.contains(name.as_bytes()) {
                self.add_new(join(path, name), out);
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
            let path = std::str::from_utf8(&folder).ok();
            let id = path.and_then(|path| self.ids.get(path));
            differences.push((folder, id.map_or(What::Absent, |id| What::Dir(*id))));
        }
        // The member of a folder covers what is installed in the package there, and the links in it.
        let order = |what: &What| match what {
            What::Package(_) => 1,
            What::Links(..) => 2,
            _ => 0,
        };
        differences.sort_by(|a, b| (&a.0, order(&a.1)).cmp(&(&b.0, order(&b.1))));
        differences.dedup_by(|a, b| a.0 == b.0);
    }

    /// The member of a difference; `None` when the scheme refuses it.
    fn member(&self, subject: (&str, &str), (path, what): &Difference) -> Option<String> {
        let mut by = None;
        let (state, kind) = match what {
            What::File { id, exec } => (
                swhid(Kind::File { exec: *exec }, id),
                exec.then_some("exec"),
            ),
            What::Link(id) => (swhid(Kind::Link, id), Some("link")),
            What::Tolerated(id) => (swhid(Kind::File { exec: false }, id), Some("tolerated")),
            What::Test(id) => (swhid(Kind::File { exec: false }, id), Some("test")),
            What::Dir(id) => (swhid(Kind::Dir, id), Some("dir")),
            What::Links(id, manager) => {
                by = Some(*manager);
                (swhid(Kind::Dir, id), Some("links"))
            }
            What::Package(id) => {
                let state = swhid(Kind::Dir, id);
                let path = std::str::from_utf8(path).ok()?;
                return self.package(subject, path, &state);
            }
            What::Absent => ("none".to_owned(), Some("absent")),
        };
        let refinements = [("kind", kind), ("manager", by)];
        build(subject, &state, Some(&encode(path)), &refinements)
    }

    /// The member of the package at `path`. Only one that is as its archive, that a cache says its host gave, and that its host may be asked
    /// about, is named as its host's; any other is a folder of the project, with what is known of it, its manager and the name its manifest
    /// declares. One that its host may not be asked about says when its lockfile has it at that host's address: by that only a contradiction can come of it. Each has
    /// the lockfile that names it: of one that is as its archive that is the one the archive was taken by.
    fn package(&self, subject: (&str, &str), path: &str, state: &str) -> Option<String> {
        let (found, installed) = self.package_at(path)?;
        let standing = installed.standing.is();
        let lock = installed.lock.as_ref().map(|lock| encode(lock.as_bytes()));
        let lock = lock.as_deref();
        if standing == Compared::Intact
            && installed.may_be_asked
            && installed.from_host
            && let Some(package) = &installed.package
            && let Some(member) = package_member(found, path, state, package, lock)
        {
            return Some(member);
        }
        let kind = match standing {
            Compared::Intact if installed.may_be_asked => "intact",
            Compared::Intact => "unasked",
            Compared::Altered => "altered",
            Compared::Claimed => "claimed",
            Compared::Unconfirmed => "unconfirmed",
        };
        let claims = installed.package.as_ref();
        let claims = claims.map(|package| encode(package.to_string().as_bytes()));
        let path = encode(path.as_bytes());
        let refinements = [
            ("kind", Some(kind)),
            ("manager", Some(found.manager)),
            ("claims", claims.as_deref()),
            ("lock", lock),
            ("address", installed.at_host.then_some("host")),
        ];
        build(subject, state, Some(&path), &refinements)
    }
}

/// Whether the folder at `path` is above [`TESTS`], is it, or is below it.
pub(crate) fn near_tests(path: &str) -> bool {
    let above = TESTS.strip_prefix(path);
    above.is_some_and(|rest| rest.is_empty() || rest.starts_with('/')) || is_test(path)
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Composes the members of a stage read whole. `subject` is the type and the locator of the run's identifier,
/// and `repo` the project's repository.
///
/// Gives up once `late()` is true, asked between steps: a list that depended on the time would give the same files
/// two roots. The scheme refuses no member, whatever a path or a name is; one it did would count as unread.
pub(crate) fn compose(
    subject: (&str, &str),
    entries: &Entries,
    contents: &Contents,
    repo: Result<Repo, NoCommit>,
    late: &dyn Fn() -> bool,
) -> Result<Members, Incomplete> {
    let tree = Tree::new(entries, contents);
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
            tree.folded.take();
            for name in tree.names.get("").into_iter().flatten() {
                tree.add_new((*name).to_owned(), &mut differences);
            }
            (None, differences, Some(why))
        }
    };
    tree.links(&mut differences);
    // A path has one difference of a kind, so a member is written once however often the list is.
    let mut written: HashMap<_, String> = HashMap::new();
    let mut write = |base: &Option<Base>, differences: &[Difference]| {
        let mut list = Vec::with_capacity(differences.len() + 1);
        for difference in differences {
            if late() {
                return Err(Incomplete::OutOfTime);
            }
            let key = (difference.0.clone(), std::mem::discriminant(&difference.1));
            let member = match written.get(&key) {
                Some(member) => member.clone(),
                None => tree
                    .member(subject, difference)
                    .ok_or(Incomplete::Unreadable)?,
            };
            written.entry(key).or_insert_with(|| member.clone());
            list.push(member);
        }
        list.sort_unstable();
        if let Some(Base { state, inside }) = base {
            // Which folder of the commit it is, or two folders of one repository would read alike.
            let inside = inside.as_deref().map(|path| encode(path.as_bytes()));
            let kind = inside.is_some().then_some("base");
            let base = build(subject, state, inside.as_deref(), &[("kind", kind)]);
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

fn build(
    (r#type, locator): (&str, &str),
    state: &str,
    path: Option<&str>,
    refinements: &[(&str, Option<&str>)],
) -> Option<String> {
    let fragment = path.map(|path| FragmentParts::Full {
        path: path.to_owned(),
        refinements: refinements
            .iter()
            .filter_map(|(key, value)| {
                Some(Pair {
                    key: (*key).into(),
                    value: (*value)?.into(),
                })
            })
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

/// The member of the folder at `path` as the published `package` of the manager of `found`, with the path of the lockfile that names it as
/// [`encode`] writes it; `None` when the scheme does not take it. The scheme passes on `lock`, a qualifier it does not know.
fn package_member(
    found: &Found,
    path: &str,
    state: &str,
    package: &Package,
    lock: Option<&str>,
) -> Option<String> {
    let Package { name, version } = package;
    let file = format!("{path}/{}", found.manifest);
    let name = match name.strip_prefix('@') {
        Some(rest) => format!("%40{rest}"),
        None => name.to_owned(),
    };
    let mut qualifiers = vec![
        ("state".into(), QualifierValue::Plain(state.into())),
        ("corpus".into(), QualifierValue::Plain(file.clone())),
    ];
    qualifiers.extend(lock.map(|lock| ("lock".into(), QualifierValue::Plain(lock.into()))));
    let built = ref_id::build(&BuildParts {
        r#type: "pkg".into(),
        locator: format!("{}/{name}@{version}", found.manager),
        qualifiers,
        fragment: None,
    })
    .ok()?;
    // The paths must come back from it as they are.
    let parsed = ref_id::parse(&built).ok().filter(|p| p.status == "ok")?;
    let value = |key: &str| {
        let found = parsed.qualifiers.iter().find(|q| q.key == key);
        found.map(|q| q.value.as_str())
    };
    (value("corpus") == Some(&file) && value("lock") == lock).then_some(built)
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
