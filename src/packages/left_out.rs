// SPDX-License-Identifier: Apache-2.0
//! What of a project a build does not need, by what an adapter knows of its tool ([`Unneeded`](super::Unneeded)): the stage is made without it.
//!
//! The project is looked at before anything is copied, and is only read. No link is followed. Where something is not sure, nothing is left out: the run
//! has then a file that nothing vouches for, and its answer says so.
//!
//! A stage holds each of its masks against every path, letter by letter. So what is left out goes by few globs, however many packages there are, and each is
//! held here against every path of the project first: it counts only when it takes the folders that are meant, and nothing else.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::fs::File;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{ALL, Adapter, Managers, Mask, Owners, Stage, Whole, above, tops, up_from};
use crate::dirs::{list_names, own};
use crate::repo::Repos;
use crate::stage::tree::{Entries, Entry, Kind, Stat, in_git, split};

/// What the look at a project may take.
#[derive(Clone, Copy)]
pub(super) struct Bounds {
    /// The entries, and the bytes that their paths have together.
    pub entries: usize,
    pub paths: usize,
    /// The bytes of all the files that are read, one that is read twice counted twice.
    pub read: u64,
    /// The globs, times the bytes of all paths: what a stage has to compare to hold each against every path.
    pub work: usize,
    pub time: Duration,
}

pub(super) const BOUNDS: Bounds = Bounds {
    entries: 1_000_000,
    paths: 64 << 20,
    read: 64 << 20,
    work: 384 << 20,
    time: Duration::from_secs(5),
};

/// How a stage matches its masks, which is private to it. A test there holds the two to the same.
pub(crate) const MASK_OPTIONS: glob::MatchOptions = glob::MatchOptions {
    case_sensitive: false,
    require_literal_separator: true,
    require_literal_leading_dot: false,
};

/// The deepest folder that masks are applied to. A stage with a mask is refused where there is one below it, and one with none is not.
const MAX_DEPTH: usize = 64;

#[cfg(test)]
thread_local! {
    /// An adapter that a test has asked beside those there are, for the stages of its thread.
    pub(super) static ALSO: std::cell::Cell<Option<&'static dyn Adapter>> =
        const { std::cell::Cell::new(None) };
}

/// The bounds of a look at a project. The tests of the product get more time, since the machine that runs them may be slower than any that runs it;
/// the tests of the bounds give their own.
fn bounds() -> Bounds {
    #[cfg(test)]
    let bounds = Bounds {
        time: Duration::from_secs(60),
        ..BOUNDS
    };
    #[cfg(not(test))]
    let bounds = BOUNDS;
    bounds
}

fn adapters() -> Vec<&'static dyn Adapter> {
    let all = ALL.iter().copied();
    #[cfg(test)]
    let all = all.chain(ALSO.get());
    all.collect()
}

/// The masks that take out of `project` what a build does not need. They are matched as every mask is, without regard to the case of ASCII letters, and in
/// the project as it is now each takes folders that are not needed and nothing else. Empty when there are none, and when the project cannot be looked at
/// whole and within the bounds. A project that is as it was looked at is never refused for them. Nothing is written.
pub(crate) fn left_out(project: Option<&OwnedFd>) -> Vec<glob::Pattern> {
    let masks = project.and_then(|project| found(project, &adapters(), bounds()));
    let masks = masks.unwrap_or_default();
    masks.iter().filter_map(Mask::pattern).collect()
}

impl Mask {
    /// The glob that a stage is given.
    pub(crate) fn pattern(&self) -> Option<glob::Pattern> {
        let above = glob::Pattern::escape(&self.above);
        let glob = match &above[..] {
            "" => self.below.to_owned(),
            _ => format!("{above}/{}", self.below),
        };
        glob::Pattern::new(&glob).ok()
    }

    /// Those of `entries` that a stage takes out by this mask, with what each is.
    pub(crate) fn takes<'a>(
        &'a self,
        entries: &'a Entries,
    ) -> impl Iterator<Item = (&'a str, Kind)> {
        let pattern = self.pattern();
        let last = split(self.below).1;
        let is_plain = !last.contains(['*', '?', '[']);
        // Most paths have another end or another start, and to see that takes a small part of the time.
        let can_be = move |path: &str| {
            let start = path.as_bytes().get(..self.above.len());
            (!is_plain || split(path).1.eq_ignore_ascii_case(last))
                && start.is_some_and(|start| start.eq_ignore_ascii_case(self.above.as_bytes()))
        };
        let is_taken = move |path: &str| {
            let pattern = pattern.as_ref();
            can_be(path) && pattern.is_some_and(|one| one.matches_with(path, MASK_OPTIONS))
        };
        let taken = entries.iter().filter(move |(path, _)| is_taken(path));
        taken.map(|(path, entry)| (&path[..], entry.kind))
    }

    /// Whether what it takes of `entries` is all of its folders, each a folder that can be taken out of the one it is in, and nothing else. On a disk that tells
    /// the case of letters apart another name can go with one of them.
    pub(super) fn is_exact(&self, entries: &Entries, shut: &HashSet<String>) -> bool {
        let meant: HashSet<&str> = self.folders.iter().map(String::as_str).collect();
        let mut taken = 0;
        let is_meant = |(path, kind): (&str, Kind)| {
            taken += 1;
            kind == Kind::Dir && meant.contains(path) && !shut.contains(split(path).0)
        };
        self.takes(entries).all(is_meant) && taken == meant.len()
    }
}

/// The masks themselves by what `adapters` say, each with the folders that it takes, in order; `None` when a bound was met or not every folder could be read.
pub(super) fn found(
    root: &OwnedFd,
    adapters: &[&'static dyn Adapter],
    bounds: Bounds,
) -> Option<Vec<Mask>> {
    if adapters.iter().all(|one| one.unneeded().is_none()) {
        return Some(Vec::new());
    }
    let deadline = Instant::now() + bounds.time;
    let late = || Instant::now() >= deadline;
    let top = stat(root, c".")?;
    let mut walk = Walk {
        dev: top.st_dev,
        entries: Entries::new(),
        shut: HashSet::new(),
        left: (bounds.entries, bounds.paths),
        late: &late,
    };
    if is_shut(&top) {
        walk.shut.insert(String::new());
    }
    walk.folder(root, "", 0)?;
    let bytes = bounds.paths - walk.left.1;
    let (entries, shut) = (walk.entries, walk.shut);

    let left = Mutex::new(Some(bounds.read));
    let stage = Stage {
        entries: &entries,
        ids: &HashMap::new(),
        masked: &[],
        tolerated: &HashSet::new(),
        // One folder of packages can have many that ask for a file each.
        open: &|path| (!late()).then(|| open(root, path, &left)).flatten(),
        target: &|_| None,
    };
    let managers = Managers::new(adapters.iter().map(|one| (*one, Vec::new())));
    let (nobody, repos) = (Owners::new(), Repos::until(deadline));
    let whole = Whole::of(&stage, &managers, &nobody, &repos, &late);
    let looks = whole.looks();
    let all: Result<Vec<BTreeSet<String>>, _> = looks.iter().map(tops).collect();
    let all = all.ok()?;
    let mut masks: Vec<Mask> = Vec::new();
    let mut named = 0_usize;
    for (n, look) in looks.iter().enumerate() {
        let Some(unneeded) = look.manager.adapter.unneeded() else {
            continue;
        };
        // What is in a package of another manager is of that package, and to take it out would alter it.
        let is_in_others = |top: &str| {
            let mut others = all.iter().enumerate().filter(|(other, _)| *other != n);
            others.any(|(_, tops)| above(top).any(|up| tops.contains(up)))
        };
        for top in all[n].iter().filter(|top| !is_in_others(top)) {
            // One that goes with these folders.
            let is_place = |path: &String| {
                let with = unneeded.top_of(path);
                with.is_some_and(|with| up_from(&with).any(|up| up == top)) && !in_git(path)
            };
            for mut mask in unneeded.of(look, top) {
                named += 1;
                mask.folders.retain(|path| entries.contains_key(path));
                if !mask.folders.is_empty() && mask.folders.iter().all(is_place) {
                    masks.push(mask);
                }
            }
            // There can be as many of these folders as entries.
            if named.saturating_mul(bytes) > bounds.work || late() {
                return None;
            }
        }
    }
    let mut exact = Vec::new();
    for mask in masks {
        if late() {
            return None;
        }
        if mask.is_exact(&entries, &shut) {
            exact.push(mask);
        }
    }
    let is_read = left.lock().is_ok_and(|left| left.is_some());
    (is_read && !late()).then_some(exact)
}

/// Lists a project. Each step is `None` when a bound is met, and when there is a folder that masks could not be applied to: with one path to leave out
/// the stage would be refused.
struct Walk<'a> {
    dev: libc::dev_t,
    entries: Entries,
    /// The folders that nothing can be taken out of, in a copy with the same mode and flags. The empty path is the project.
    shut: HashSet<String>,
    /// The entries and the bytes of paths still allowed.
    left: (usize, usize),
    late: &'a dyn Fn() -> bool,
}

impl Walk<'_> {
    fn folder(&mut self, dir: &OwnedFd, prefix: &str, depth: usize) -> Option<()> {
        for name in list_names(dir).ok()? {
            let leaf = name.to_str().ok()?;
            let path = match prefix {
                "" => leaf.to_owned(),
                _ => format!("{prefix}/{leaf}"),
            };
            let (entries, bytes) = self.left;
            self.left = (entries.checked_sub(1)?, bytes.checked_sub(path.len())?);
            if (self.late)() {
                return None;
            }
            let st = stat(dir, &name)?;
            let kind = match st.st_mode & libc::S_IFMT {
                libc::S_IFDIR => Kind::Dir,
                libc::S_IFLNK => Kind::Link,
                libc::S_IFREG => Kind::File {
                    exec: st.st_mode & 0o100 != 0,
                },
                // A pipe or a socket is as a link here, neither a file nor a folder. A mask takes it as it takes any other.
                _ => Kind::Link,
            };
            if kind == Kind::Dir {
                // What is on another disk is not in a clone, and is in a copy.
                if depth >= MAX_DEPTH || st.st_dev != self.dev {
                    return None;
                }
                if is_shut(&st) {
                    self.shut.insert(path.clone());
                }
                let sub = open_at(dir, &name, libc::O_DIRECTORY)?;
                self.folder(&sub, &path, depth + 1)?;
            }
            let stat = Stat::NONE;
            self.entries.insert(path, Entry { kind, stat });
        }
        Some(())
    }
}

/// The regular file at `path` below `root`, whose bytes are taken off what is `left`; with too few of them `left` is `None` from then on, and so is this.
fn open(root: &OwnedFd, path: &str, left: &Mutex<Option<u64>>) -> Option<File> {
    let (folder, name) = split(path);
    let mut at = root.try_clone().ok()?;
    for step in folder.split('/').filter(|step| !step.is_empty()) {
        at = open_at(&at, &CString::new(step).ok()?, libc::O_DIRECTORY)?;
    }
    // A pipe that took its place since is opened at once, and is no regular file.
    let file = File::from(open_at(&at, &CString::new(name).ok()?, libc::O_NONBLOCK)?);
    let meta = file.metadata().ok().filter(|meta| meta.is_file())?;
    let mut left = left.lock().ok()?;
    *left = left.and_then(|left| left.checked_sub(meta.len()));
    left.is_some().then_some(file)
}

/// Whether the owner cannot take an entry out of a folder with this mode and these flags.
fn is_shut(st: &libc::stat) -> bool {
    const APPEND: libc::c_uint = 0x0004_0004;
    st.st_mode & 0o300 != 0o300
        || st.st_flags & (libc::UF_IMMUTABLE | libc::SF_IMMUTABLE | APPEND) != 0
}

/// Opens `name` of `dir` to be read, following no link.
fn open_at(dir: &OwnedFd, name: &CStr, flags: libc::c_int) -> Option<OwnedFd> {
    let flags = flags | libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: a valid descriptor and a C string that outlive the call; the returned descriptor is owned by `own`.
    own(unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) }).ok()
}

/// What `name` of `dir` is, a link as itself.
fn stat(dir: &OwnedFd, name: &CStr) -> Option<libc::stat> {
    // SAFETY: a valid descriptor and a C string that outlive the call; `st` is written whole when it returns 0.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        let done = libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            &mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        );
        (done == 0).then_some(st)
    }
}
