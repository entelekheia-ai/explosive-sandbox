// SPDX-License-Identifier: Apache-2.0
//! What a stage holds, and its hashes: a file as git hashes a blob, a symlink as its target's text, a folder as a
//! git tree. The hash is SHA-1 with collision detection.
//!
//! The rules of the [stage](super) hold here: everything goes through descriptors that follow no symlink.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::io::Read;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use sha1_checked::{Digest, Sha1};

use super::cache::Record;
use super::{MAX_DEPTH, descend, file_type, fstat_dev, open_regular, stat_at, step_dir};
use crate::dirs::list_names;
pub(crate) use crate::state::Incomplete as Gap;

/// The hash of a git object.
pub(crate) type Id = [u8; 20];

/// The project's own repository, whose content is no part of the project's.
pub(crate) const GIT: &str = ".git";

/// How long the hashing of a stage before its run may take, apart from the time the composition has. It bounds the start
/// of a run, never whether it runs. The largest project measured, 152,000 files, took five to seven seconds.
pub(super) const BUDGET: Duration = Duration::from_secs(30);

/// How long the hashing of what a run changed may take: the workload chooses the files, and the verdict waits.
pub(super) const BUDGET_AFTER: Duration = Duration::from_secs(2);

/// The most entries a walk visits, and the most bytes their paths have together: a listing is held in memory.
const MAX_ENTRIES: usize = 1_000_000;
const MAX_PATHS: usize = 64 << 20;

/// The most threads that hash.
const MAX_THREADS: usize = 8;
/// The files one thread takes at a time.
const BATCH: usize = 256;

/// Whether `path` is the project's own repository or in it.
pub(crate) fn in_git(path: &str) -> bool {
    path.strip_prefix(GIT)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    File { exec: bool },
    Link,
    Dir,
}

/// What the file system says of an entry. Any write moves the `ctime`, which no process can set back; an
/// `mtime` can be set, and a write through `mmap` can leave it as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stat {
    pub dev: libc::dev_t,
    pub ino: u64,
    pub size: u64,
    pub mtime_ns: i128,
    pub ctime_ns: i128,
}

impl Stat {
    pub(super) fn of(st: &libc::stat) -> Stat {
        let ns = |s: libc::time_t, n: libc::c_long| i128::from(s) * 1_000_000_000 + i128::from(n);
        Stat {
            dev: st.st_dev,
            ino: st.st_ino,
            size: st.st_size as u64,
            mtime_ns: ns(st.st_mtime, st.st_mtime_nsec),
            ctime_ns: ns(st.st_ctime, st.st_ctime_nsec),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    pub kind: Kind,
    pub stat: Stat,
}

/// The entries of a tree by their path in it.
pub(crate) type Entries = BTreeMap<String, Entry>;

/// What was not read, of the project and of its repository apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Gaps {
    pub project: Option<Gap>,
    pub git: Option<Gap>,
    /// Whether what is in some folder, or at some path, is not known at all. A pipe or a socket is known, and has no
    /// content.
    pub blind: bool,
}

impl Gaps {
    /// Records `gap` at `path`; the first of each stands.
    pub(super) fn add(&mut self, path: &str, gap: Gap) {
        let at = if in_git(path) {
            &mut self.git
        } else {
            &mut self.project
        };
        at.get_or_insert(gap);
    }

    pub(super) fn or(mut self, other: Gaps) -> Gaps {
        self.project = self.project.or(other.project);
        self.git = self.git.or(other.git);
        self.blind |= other.blind;
        self
    }

    /// Records `gap` at `path`, where there may be anything.
    fn blind(&mut self, path: &str, gap: Gap) {
        self.add(path, gap);
        self.blind = true;
    }

    /// What was not read of the part `path` is in.
    pub(super) fn of(&self, path: &str) -> Option<Gap> {
        if in_git(path) { self.git } else { self.project }
    }

    pub(super) fn any(&self) -> Option<Gap> {
        self.project.or(self.git)
    }
}

/// Visits every file, symlink and folder under `dir`, a folder before what is in it, and says what it could not
/// visit. Folders are entered without following links and never across a device boundary. `visit` gets the parent's
/// descriptor, the name, the path from the walk's root and the entry.
pub(super) fn walk(dir: &OwnedFd, visit: &mut dyn FnMut(&OwnedFd, &CStr, &str, Entry)) -> Gaps {
    walk_within(dir, (MAX_ENTRIES, MAX_PATHS), visit)
}

/// [`walk`] with the number of entries and the bytes of paths after which it stops. The project's own repository
/// comes last, with as much again of its own: however large it is, it takes nothing from the project's.
pub(super) fn walk_within(
    dir: &OwnedFd,
    left: (usize, usize),
    visit: &mut dyn FnMut(&OwnedFd, &CStr, &str, Entry),
) -> Gaps {
    let mut walk = Walk {
        dev: fstat_dev(dir),
        left: Some(left),
        gaps: Gaps::default(),
        visit,
    };
    let Ok(mut names) = list_names(dir) else {
        walk.gaps.blind("", Gap::Unreadable);
        return walk.gaps;
    };
    let git = names
        .iter()
        .position(|name| name.to_bytes() == GIT.as_bytes());
    let git = git.map(|at| names.swap_remove(at));
    walk.entries(dir, names, "", 0);
    walk.left = Some(left);
    walk.entries(dir, git.into_iter().collect(), "", 0);
    walk.gaps
}

struct Walk<'a> {
    dev: Option<libc::dev_t>,
    /// The entries and the bytes of paths still allowed; `None` once one ran out.
    left: Option<(usize, usize)>,
    gaps: Gaps,
    visit: &'a mut dyn FnMut(&OwnedFd, &CStr, &str, Entry),
}

impl Walk<'_> {
    fn level(&mut self, dir: &OwnedFd, prefix: &str, depth: usize) {
        match list_names(dir) {
            Ok(names) => self.entries(dir, names, prefix, depth),
            Err(_) => self.gaps.blind(prefix, Gap::Unreadable),
        }
    }

    fn entries(&mut self, dir: &OwnedFd, names: Vec<CString>, prefix: &str, depth: usize) {
        for name in names {
            let Some((entries, bytes)) = self.left else {
                return;
            };
            let rel = join(prefix, &name.to_string_lossy());
            self.left = entries.checked_sub(1).zip(bytes.checked_sub(rel.len()));
            if self.left.is_none() {
                return self.gaps.blind(&rel, Gap::TooMany);
            }
            let st = stat_at(dir, &name).filter(|_| name.to_str().is_ok());
            let Some(st) = st else {
                self.gaps.blind(&rel, Gap::Unreadable);
                continue;
            };
            let kind = match file_type(&st) {
                libc::S_IFDIR if self.dev == Some(st.st_dev) => Kind::Dir,
                libc::S_IFDIR => {
                    self.gaps.blind(&rel, Gap::Unreadable);
                    continue;
                }
                libc::S_IFLNK => Kind::Link,
                libc::S_IFREG => Kind::File {
                    exec: st.st_mode & 0o100 != 0,
                },
                _ => {
                    self.gaps.add(&rel, Gap::Unreadable);
                    continue;
                }
            };
            let stat = Stat::of(&st);
            (self.visit)(dir, &name, &rel, Entry { kind, stat });
            if kind != Kind::Dir {
                continue;
            }
            if depth >= MAX_DEPTH {
                self.gaps.blind(&rel, Gap::TooDeep);
                continue;
            }
            match step_dir(dir, &name, false) {
                Ok(sub) => self.level(&sub, &rel, depth + 1),
                Err(_) => self.gaps.blind(&rel, Gap::Unreadable),
            }
        }
    }
}

fn join(prefix: &str, leaf: &str) -> String {
    if prefix.is_empty() {
        leaf.to_owned()
    } else {
        format!("{prefix}/{leaf}")
    }
}

/// The folder of `path`, empty at the root, and its name.
pub(crate) fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// Every entry under `dir`, and what could not be listed.
pub(super) fn list(dir: &OwnedFd) -> (Entries, Gaps) {
    let mut entries = Entries::new();
    let gaps = walk(dir, &mut |_, _, rel, entry| {
        entries.insert(rel.to_owned(), entry);
    });
    (entries, gaps)
}

/// The hash of the git object of type `kind` whose content is `parts`.
pub(crate) fn object(kind: &str, content: &[u8]) -> Result<Id, Gap> {
    let mut hasher = Sha1::new();
    hasher.update(format!("{kind} {}\0", content.len()));
    hasher.update(content);
    finish(hasher)
}

fn finish(hasher: Sha1) -> Result<Id, Gap> {
    let done = hasher.try_finalize();
    if done.has_collision() {
        return Err(Gap::Collision);
    }
    Ok((*done.hash()).into())
}

/// The hash of the regular file `name` of `parent`, read as far as the size it opens with; a file that turns
/// out to have another is not read. `late` is asked between reads.
pub(super) fn hash_file(parent: &OwnedFd, name: &CStr, late: &dyn Fn() -> bool) -> Result<Id, Gap> {
    if late() {
        return Err(Gap::OutOfTime);
    }
    #[cfg(test)]
    READS.with(|reads| reads.fetch_add(1, Ordering::Relaxed));
    let file = open_regular(parent, name).ok_or(Gap::Unreadable)?;
    let size = file.metadata().map_err(|_| Gap::Unreadable)?.len();
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {size}\0"));
    let mut file = file.take(size.saturating_add(1));
    let mut buf = vec![0u8; 128 * 1024];
    let mut total = 0;
    loop {
        if late() {
            return Err(Gap::OutOfTime);
        }
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n as u64;
                hasher.update(&buf[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(Gap::Unreadable),
        }
    }
    if total != size {
        return Err(Gap::Unreadable);
    }
    finish(hasher)
}

/// The hash of the target's text of the symlink `name` of `parent`.
pub(super) fn hash_link(parent: &OwnedFd, name: &CStr) -> Result<Id, Gap> {
    let mut buf = vec![0u8; libc::PATH_MAX as usize + 1];
    // SAFETY: a valid descriptor and C string; at most `buf.len()` bytes are written.
    let n = unsafe {
        libc::readlinkat(
            parent.as_raw_fd(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    let n = usize::try_from(n).map_err(|_| Gap::Unreadable)?;
    object("blob", &buf[..n])
}

#[cfg(test)]
thread_local! {
    /// The files read by [`hash_file`] for the readings this thread starts.
    pub(super) static READS: std::sync::Arc<AtomicUsize> = std::sync::Arc::default();
}

/// The original a stage was made from, as far as its hashes can be known without reading.
pub(super) struct Original<'a> {
    pub root: &'a OwnedFd,
    /// The hashes known, by path.
    pub known: &'a HashMap<String, Record>,
    /// When the copy began, less a margin: an original whose `ctime` is before it did not change since.
    pub settled_ns: i128,
}

/// The hashes of a listing.
#[derive(Debug, Default)]
pub(super) struct Hashes {
    pub ids: HashMap<String, Id>,
    pub gaps: Gaps,
    /// What the cache can hold of them.
    pub records: HashMap<String, Record>,
    /// Whether any record is not one that was known.
    pub learned: bool,
}

impl Hashes {
    fn join(&mut self, other: Hashes) {
        self.ids.extend(other.ids);
        self.gaps = self.gaps.or(other.gaps);
        self.records.extend(other.records);
        self.learned |= other.learned;
    }
}

/// Hashes the files and links of `entries`, which lists `root`, on several threads, until `deadline` or until
/// `cancelled()`. The hash of a file is taken from `original` when it is known there, except for the inodes in
/// `written`, which are not copies. The project goes before its repository.
pub(super) fn hash(
    root: &OwnedFd,
    entries: &Entries,
    written: &HashSet<u64>,
    original: Option<Original>,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Hashes {
    let mut folders: BTreeMap<(bool, &str), Vec<(&str, &Entry)>> = BTreeMap::new();
    for (path, entry) in entries.iter().filter(|(_, e)| e.kind != Kind::Dir) {
        let folder = folders.entry((in_git(path), split(path).0)).or_default();
        folder.push((path, entry));
    }
    let batches: Vec<_> = folders
        .iter()
        .flat_map(|((_, folder), files)| files.chunks(BATCH).map(move |files| (*folder, files)))
        .collect();
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MAX_THREADS)
        .min(batches.len());
    let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    let late = || stop.load(Ordering::Relaxed) || Instant::now() >= deadline;
    #[cfg(test)]
    let reads = READS.with(std::sync::Arc::clone);
    let work = || {
        #[cfg(test)]
        let before = READS.with(|r| r.load(Ordering::Relaxed));
        let mut done = Hashes::default();
        while let Some((folder, files)) = batches.get(next.fetch_add(1, Ordering::Relaxed)) {
            hash_batch(
                root,
                folder,
                files,
                written,
                original.as_ref(),
                &late,
                &mut done,
            );
        }
        #[cfg(test)]
        reads.fetch_add(
            READS.with(|r| r.load(Ordering::Relaxed)) - before,
            Ordering::Relaxed,
        );
        done
    };
    let mut all = Hashes::default();
    std::thread::scope(|scope| {
        let (send, receive) = channel();
        for _ in 0..threads {
            let send = send.clone();
            let work = &work;
            scope.spawn(move || {
                // The receiver lives until every sender is gone.
                let _ = send.send(work());
            });
        }
        drop(send);
        loop {
            match receive.recv_timeout(Duration::from_millis(20)) {
                Ok(done) => all.join(done),
                Err(RecvTimeoutError::Timeout) if cancelled() => {
                    stop.store(true, Ordering::Relaxed);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    all
}

fn hash_batch(
    root: &OwnedFd,
    folder: &str,
    files: &[(&str, &Entry)],
    written: &HashSet<u64>,
    original: Option<&Original>,
    late: &dyn Fn() -> bool,
    done: &mut Hashes,
) {
    if late() {
        return done.gaps.add(files[0].0, Gap::OutOfTime);
    }
    let steps: Vec<CString> = folder
        .split('/')
        .filter(|step| !step.is_empty())
        .map(|step| CString::new(step).expect("a name the system gave has no NUL"))
        .collect();
    let Ok(dir) = descend(root, &steps, false) else {
        return done.gaps.add(files[0].0, Gap::Unreadable);
    };
    let source = original.and_then(|o| Some((o, descend(o.root, &steps, false).ok()?)));
    for (path, entry) in files {
        let name = CString::new(split(path).1).expect("a name the system gave has no NUL");
        let id = if entry.kind == Kind::Link {
            hash_link(&dir, &name)
        } else {
            // What the original says of the file, when the stage's is a copy of it as it is now.
            let settled = source
                .as_ref()
                .filter(|_| !written.contains(&entry.stat.ino))
                .and_then(|(original, dir)| {
                    let st = stat_at(dir, &name).filter(|st| file_type(st) == libc::S_IFREG)?;
                    let stat = Stat::of(&st);
                    (stat.size == entry.stat.size && stat.ctime_ns < original.settled_ns)
                        .then_some((original, stat))
                });
            let known = settled
                .and_then(|(original, stat)| original.known.get(*path).filter(|r| r.is_of(&stat)));
            if let Some(record) = known {
                done.records.insert((*path).to_owned(), *record);
                Ok(record.id)
            } else {
                let id = hash_file(&dir, &name, late);
                if let (Ok(id), Some((_, stat))) = (id, settled) {
                    done.records
                        .insert((*path).to_owned(), Record::new(&stat, id));
                    done.learned = true;
                }
                id
            }
        };
        match id {
            Ok(id) => {
                done.ids.insert((*path).to_owned(), id);
            }
            Err(gap) => done.gaps.add(path, gap),
        }
    }
}

/// The hash of every folder of `entries` as a git tree, by path, the root's under the empty one. A folder with a
/// file that has no hash in `ids` has none. The project's own repository is not in the root's.
pub(super) fn trees(entries: &Entries, ids: &HashMap<String, Id>) -> HashMap<String, Id> {
    let mut children: HashMap<&str, Vec<(&str, Kind)>> = HashMap::from([("", Vec::new())]);
    for (path, entry) in entries {
        if path != GIT {
            let (folder, name) = split(path);
            children.entry(folder).or_default().push((name, entry.kind));
        }
        if entry.kind == Kind::Dir {
            children.entry(path).or_default();
        }
    }
    let mut folders: Vec<_> = children.into_iter().collect();
    // The deepest first, so a folder comes after those in it.
    let depth = |path: &str| (!path.is_empty()).then(|| path.matches('/').count());
    folders.sort_by_key(|(path, _)| std::cmp::Reverse(depth(path)));
    let mut out: HashMap<String, Id> = HashMap::new();
    for (folder, mut names) in folders {
        // Git sorts a folder's name as if it ended in a slash.
        names.sort_by_cached_key(|(name, kind)| {
            let end = if *kind == Kind::Dir { "/" } else { "" };
            format!("{name}{end}").into_bytes()
        });
        let mut content = Vec::new();
        let whole = names.iter().all(|(name, kind)| {
            let path = join(folder, name);
            let (mode, id) = match kind {
                Kind::Dir => ("40000", out.get(&path)),
                Kind::Link => ("120000", ids.get(&path)),
                Kind::File { exec: true } => ("100755", ids.get(&path)),
                Kind::File { exec: false } => ("100644", ids.get(&path)),
            };
            let Some(id) = id else { return false };
            content.extend_from_slice(format!("{mode} {name}\0").as_bytes());
            content.extend_from_slice(id);
            true
        });
        if whole && let Ok(id) = object("tree", &content) {
            out.insert(folder.to_owned(), id);
        }
    }
    out
}
