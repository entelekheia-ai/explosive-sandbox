// SPDX-License-Identifier: Apache-2.0
//! The commits and trees of a repository, read as data: that of a project, and a bare one in a cache of the user's.
//!
//! The repository is as hostile as the project. No `git` runs, no configuration is read, no index and no alternate
//! store. Every object is hashed again and must be the one asked for, so what a name gives is what it names or an
//! error; every read has a bound in bytes, and the whole a deadline. Only packs are mapped in memory, after a look
//! that they are regular files.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gix_pack::data::entry::Header;

use crate::project_name::{Checkout, checkout, read_text};
use crate::stage::tree::{Id, object};
pub(crate) use crate::state::NoCommit;

/// How long the reading of a repository may hold a run back.
pub(crate) const BUDGET: Duration = Duration::from_secs(5);
/// The largest object read, and the largest any object it is a delta of may be.
const MAX_OBJECT: usize = 32 << 20;
/// The longest chain of deltas; git writes none over 4095.
const MAX_CHAIN: usize = 4096;
/// The largest index of a pack read: it is looked through whole when opened.
const MAX_INDEX: u64 = 1 << 30;
/// The most packs looked at.
const MAX_PACKS: usize = 1024;
/// The most bytes read of `packed-refs`.
const MAX_REFS: u64 = 64 << 20;

type Got<T> = Result<T, NoCommit>;

/// An entry of a tree object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TreeEntry {
    pub mode: Mode,
    pub name: Vec<u8>,
    pub id: Id,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    File {
        exec: bool,
    },
    Link,
    Dir,
    /// A submodule: `id` is a commit of another repository.
    Submodule,
}

type Pack = (gix_pack::index::File<gix_pack::MMap>, PathBuf);

pub(crate) struct Repo {
    at: Checkout,
    /// Looked for once, also when it failed.
    packs: OnceLock<Got<Vec<Pack>>>,
    deadline: Instant,
}

impl Repo {
    /// The repository that holds `project`, to be read within `budget` from now.
    pub fn of(project: &Path, budget: Duration) -> Got<Repo> {
        Ok(Repo {
            at: checkout(project).ok_or(NoCommit::NoRepository)?,
            packs: OnceLock::new(),
            deadline: Instant::now() + budget,
        })
    }

    /// The bare repository whose folder is `path`, to be read until `deadline`. Only its objects are looked for: one that keeps its references in
    /// reftables is refused as a project's is, and one with SHA-256 names has no object that is asked for.
    fn bare(path: &Path, deadline: Instant) -> Got<Repo> {
        let repo = Repo {
            at: Checkout {
                own: path.to_owned(),
                common: path.to_owned(),
                inside: String::new(),
            },
            packs: OnceLock::new(),
            deadline,
        };
        repo.folder("objects").ok_or(NoCommit::NoRepository)?;
        match path.join("reftable").symlink_metadata() {
            Ok(_) => Err(NoCommit::ReftableRefs),
            Err(_) => Ok(repo),
        }
    }

    /// The folder at `path` in the repository, `None` when a link is on the way to it: what the repository holds is read,
    /// and not what it points at.
    fn folder(&self, path: &str) -> Option<PathBuf> {
        let mut at = self.at.common.clone();
        for step in path.split('/') {
            at.push(step);
            at.symlink_metadata().ok().filter(|m| m.is_dir())?;
        }
        Some(at)
    }

    /// The commit the checkout is at.
    pub fn head(&self) -> Got<Id> {
        let head = read_text(&self.at.own.join("HEAD")).ok_or(NoCommit::NoSuchCommit)?;
        self.follow(head.trim_end())
    }

    /// The commit `name` is: `HEAD`, a branch, a tag, a full reference, or an object name of at least seven digits.
    pub fn resolve(&self, name: &str) -> Got<Id> {
        if name == "HEAD" {
            return self.head();
        }
        // A full object name is that object, whatever a branch is called, and a tag goes before a branch, as for git.
        let full = id_of(&name.to_ascii_lowercase());
        let known = ["", "refs/tags/", "refs/heads/", "refs/remotes/"]
            .iter()
            .find_map(|under| self.reference(&format!("{under}{name}")).ok());
        let mut id = match full.or(known) {
            Some(id) => id,
            // The form of the repository says more than that there is no such name.
            None => self.abbreviated(name).map_err(|why| match self.head() {
                Err(form @ (NoCommit::Sha256Repository | NoCommit::ReftableRefs)) => form,
                _ => why,
            })?,
        };
        // An annotated tag is an object that names another; tags of tags are rare and short.
        for _ in 0..8 {
            let Ok(content) = self.object(id, "tag") else {
                break;
            };
            id = named(&content, "object ").ok_or(NoCommit::NoSuchCommit)?;
        }
        self.object(id, "commit")
            .map(|_| id)
            .map_err(|_| NoCommit::NoSuchCommit)
    }

    /// The one object whose name starts with `text`.
    fn abbreviated(&self, text: &str) -> Got<Id> {
        let text = text.to_ascii_lowercase();
        if !(7..=40).contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(NoCommit::NoSuchCommit);
        }
        let mut found = std::collections::BTreeSet::new();
        let loose = self.folder(&format!("objects/{}", &text[..2]));
        for file in loose
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .flatten()
        {
            self.in_time()?;
            let rest = file.file_name();
            let id = rest
                .to_str()
                .and_then(|rest| id_of(&format!("{}{rest}", &text[..2])));
            found.extend(id.filter(|id| hex(id).starts_with(&text)));
        }
        let prefix = gix_hash::Prefix::from_hex(&text).map_err(|_| NoCommit::NoSuchCommit)?;
        for (index, _) in self.packs()? {
            match index.lookup_prefix(prefix, None) {
                Some(Ok(at)) => {
                    found.extend(<[u8; 20]>::try_from(index.oid_at_index(at).as_bytes()).ok());
                }
                Some(Err(())) => return Err(NoCommit::NoSuchCommit),
                None => {}
            }
        }
        let one = found.pop_first().filter(|_| found.is_empty());
        one.ok_or(NoCommit::NoSuchCommit)
    }

    /// The object the reference that holds `text` names.
    fn named_by(text: &str) -> Got<Id> {
        let is_long = text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit());
        id_of(text).ok_or(match is_long {
            true => NoCommit::Sha256Repository,
            false => NoCommit::NoSuchCommit,
        })
    }

    /// Why the reference `name` is not there: one kept in another way has a file that says so, which git leaves for programs that do not know it.
    fn not_there(&self) -> NoCommit {
        match self.folder("reftable") {
            Some(_) => NoCommit::ReftableRefs,
            None => NoCommit::NoSuchCommit,
        }
    }

    /// The commit `text`, the content of a reference, leads to.
    fn follow(&self, text: &str) -> Got<Id> {
        match text.strip_prefix("ref: ") {
            // What git writes for programs that do not know reftables, whatever is there.
            Some("refs/heads/.invalid") => Err(NoCommit::ReftableRefs),
            Some(name) => self.reference(name.trim()),
            None => Repo::named_by(text),
        }
    }

    /// The object the reference `name` holds; one that holds another reference's name is not followed further.
    fn reference(&self, name: &str) -> Got<Id> {
        let plain = |part: &str| !matches!(part, "" | "." | "..");
        if !name.starts_with("refs/") || !name.split('/').all(plain) {
            return Err(NoCommit::NoSuchCommit);
        }
        let (folder, leaf) = name.rsplit_once('/').ok_or(NoCommit::NoSuchCommit)?;
        let loose = self
            .folder(folder)
            .and_then(|dir| read_text(&dir.join(leaf)));
        if let Some(text) = loose {
            return Repo::named_by(text.trim_end());
        }
        let file = open(&self.at.common.join("packed-refs")).ok_or_else(|| self.not_there())?;
        let mut lines = BufReader::new(file.take(MAX_REFS));
        let mut line = Vec::new();
        while lines.read_until(b'\n', &mut line).unwrap_or(0) > 0 {
            let held = std::str::from_utf8(&line).ok().and_then(|line| {
                let (id, held) = line.trim_end().split_once(' ')?;
                (held == name).then(|| Repo::named_by(id))
            });
            if let Some(id) = held {
                return id;
            }
            line.clear();
        }
        Err(self.not_there())
    }

    /// The project's folder in the checkout; empty at its root.
    pub fn inside(&self) -> &str {
        &self.at.inside
    }

    /// The tree of `commit` at the project's folder in the checkout.
    pub fn tree_of(&self, commit: Id) -> Got<Id> {
        let content = self.object(commit, "commit")?;
        let mut tree = named(&content, "tree ").ok_or(NoCommit::Unreadable)?;
        for step in self.at.inside.split('/').filter(|step| !step.is_empty()) {
            let below = self
                .tree(tree)?
                .into_iter()
                .find(|entry| entry.mode == Mode::Dir && entry.name == step.as_bytes());
            tree = below.ok_or(NoCommit::NoSuchCommit)?.id;
        }
        Ok(tree)
    }

    /// The entries of the tree object `id`.
    pub fn tree(&self, id: Id) -> Got<Vec<TreeEntry>> {
        // Git knows the empty tree without storing it.
        if object("tree", b"") == Ok(id) {
            return Ok(Vec::new());
        }
        entries(&self.object(id, "tree")?).ok_or(NoCommit::Unreadable)
    }

    /// The first `most` bytes of the file `id`, which is read whole.
    pub fn start_of(&self, id: Id, most: usize) -> Got<Vec<u8>> {
        let mut content = self.object(id, "blob")?;
        content.truncate(most);
        Ok(content)
    }

    /// The content of the object `id` of type `kind`, which it is by its hash.
    fn object(&self, id: Id, kind: &str) -> Got<Vec<u8>> {
        self.in_time()?;
        let content = match self.loose(id, kind) {
            Some(content) => content,
            None => self.packed(id, kind)?,
        };
        if object(kind, &content) != Ok(id) {
            return Err(NoCommit::Unreadable);
        }
        Ok(content)
    }

    fn loose(&self, id: Id, kind: &str) -> Option<Vec<u8>> {
        let hex = hex(&id);
        let path = self.folder(&format!("objects/{}", &hex[..2]))?;
        let mut packed = Vec::new();
        open(&path.join(&hex[2..]))?
            .take(MAX_OBJECT as u64)
            .read_to_end(&mut packed)
            .ok()?;
        let mut inflate = gix_zlib::Inflate::default();
        let mut head = [0u8; 32];
        let (_, _, n) = inflate.prefix(&packed, &mut head).ok()?;
        let end = head[..n].iter().position(|b| *b == 0)?;
        let size = std::str::from_utf8(&head[..end])
            .ok()?
            .strip_prefix(kind)?
            .strip_prefix(' ')?;
        let size: usize = size.parse().ok().filter(|size| *size <= MAX_OBJECT)?;
        let mut out = vec![0; end + 1 + size];
        inflate.reset();
        let (_, _, n) = inflate.once(&packed, &mut out).ok()?;
        (n == out.len()).then(|| out.split_off(end + 1))
    }

    fn packed(&self, id: Id, kind: &str) -> Got<Vec<u8>> {
        for (index, path) in self.packs()? {
            self.in_time()?;
            let Some(at) = index.lookup(gix_hash::ObjectId::from(id)) else {
                continue;
            };
            if let Some(content) = self.unpack(index, path, at, kind)? {
                return Ok(content);
            }
        }
        Err(NoCommit::Unreadable)
    }

    /// The content of the entry `at` of the pack of `index`, if it is of type `kind` and within the bounds.
    fn unpack(
        &self,
        index: &gix_pack::index::File<gix_pack::MMap>,
        path: &Path,
        at: u32,
        kind: &str,
    ) -> Got<Option<Vec<u8>>> {
        let sha1 = gix_hash::Kind::Sha1;
        let Some(pack) = regular(path).and_then(|()| gix_pack::data::File::at(path, sha1).ok())
        else {
            return Ok(None);
        };
        // From the object down to the whole one its deltas start from.
        let mut chain = Vec::new();
        let mut offset = index.pack_offset_at_index(at);
        loop {
            self.in_time()?;
            let entry = pack.entry(offset).ok();
            let Some(entry) = entry
                .filter(|e| e.decompressed_size <= MAX_OBJECT as u64 && chain.len() < MAX_CHAIN)
            else {
                return Ok(None);
            };
            let header = entry.header;
            let base = match header {
                Header::OfsDelta { base_distance } => entry.checked_base_pack_offset(base_distance),
                Header::RefDelta { base_id } => {
                    index.lookup(base_id).map(|i| index.pack_offset_at_index(i))
                }
                _ => None,
            };
            chain.push(entry);
            match (header, base) {
                (Header::OfsDelta { .. } | Header::RefDelta { .. }, Some(base)) => offset = base,
                (Header::Commit, _) if kind == "commit" => break,
                (Header::Tree, _) if kind == "tree" => break,
                (Header::Tag, _) if kind == "tag" => break,
                (Header::Blob, _) if kind == "blob" => break,
                _ => return Ok(None),
            }
        }
        let mut inflate = gix_zlib::Inflate::default();
        let mut content: Option<Vec<u8>> = None;
        for entry in chain.iter().rev() {
            self.in_time()?;
            let mut own = vec![0; entry.decompressed_size as usize];
            if pack
                .decompress_entry(entry, &mut inflate, &mut own)
                .is_err()
            {
                return Ok(None);
            }
            content = match content {
                None => Some(own),
                Some(base) => match apply(&base, &own) {
                    Some(next) => Some(next),
                    None => return Ok(None),
                },
            };
        }
        Ok(content)
    }

    /// The packs' indexes, and the path of the pack of each.
    fn packs(&self) -> Got<&Vec<Pack>> {
        let packs = self.packs.get_or_init(|| self.list_packs());
        packs.as_ref().map_err(|why| *why)
    }

    fn list_packs(&self) -> Got<Vec<Pack>> {
        let mut packs = Vec::new();
        let dir = self.folder("objects/pack");
        for file in dir
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .flatten()
        {
            self.in_time()?;
            let path = file.path();
            let small = |path: &Path| path.symlink_metadata().is_ok_and(|m| m.len() <= MAX_INDEX);
            if path.extension().is_none_or(|e| e != "idx")
                || regular(&path).is_none()
                || !small(&path)
            {
                continue;
            }
            if packs.len() == MAX_PACKS {
                return Err(NoCommit::Unreadable);
            }
            if let Ok(index) = gix_pack::index::File::at(&path, gix_hash::Kind::Sha1) {
                packs.push((index, path.with_extension("pack")));
            }
        }
        Ok(packs)
    }

    /// An error once the time is out.
    pub fn in_time(&self) -> Got<()> {
        if Instant::now() >= self.deadline {
            return Err(NoCommit::OutOfTime);
        }
        Ok(())
    }
}

/// The bare repositories that are read for one run or one comparison. Each is opened once, however many ask for it, and the reading of all has one
/// deadline.
pub(crate) struct Repos {
    deadline: Instant,
    open: Mutex<HashMap<PathBuf, Arc<Got<Repo>>>>,
}

impl Repos {
    /// None is open yet, and none is read after `deadline`.
    pub fn until(deadline: Instant) -> Repos {
        Repos {
            deadline,
            open: Mutex::default(),
        }
    }

    /// What `of` reads in the bare repository whose folder is `path`. An error when there is none that is read here, by the error of `of`, and
    /// [`NoCommit::Unreadable`] when that panics: others' code reads the packs.
    pub fn read<T>(&self, path: &Path, of: impl FnOnce(&Repo) -> Got<T>) -> Got<T> {
        let repo = {
            let mut open = self.open.lock().map_err(|_| NoCommit::Unreadable)?;
            let repo = open.entry(path.to_owned());
            let repo = repo.or_insert_with(|| Arc::new(Repo::bare(path, self.deadline)));
            Arc::clone(repo)
        };
        let read = || of(Result::as_ref(&repo).map_err(|why| *why)?);
        catch_unwind(AssertUnwindSafe(read)).unwrap_or(Err(NoCommit::Unreadable))
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.open.lock().unwrap().len()
    }
}

/// Opens the regular file at `path`, following no link as its last component and never blocking.
fn open(path: &Path) -> Option<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// Whether a regular file is at `path`: opening a pipe by its path would block.
fn regular(path: &Path) -> Option<()> {
    path.symlink_metadata().ok()?.is_file().then_some(())
}

pub(crate) fn hex(id: &Id) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// The object the first line of a commit or a tag names after `key`.
fn named(content: &[u8], key: &str) -> Option<Id> {
    let line = content.split(|b| *b == b'\n').next()?;
    id_of(std::str::from_utf8(line).ok()?.strip_prefix(key)?)
}

/// The object name `text` is in full, in lowercase.
pub(crate) fn id_of(text: &str) -> Option<Id> {
    let mut id = [0; 20];
    let digit = |b: u8| {
        char::from(b)
            .to_digit(16)
            .filter(|_| !b.is_ascii_uppercase())
    };
    let bytes = text.as_bytes();
    if bytes.len() != 40 {
        return None;
    }
    for (out, pair) in id.iter_mut().zip(bytes.chunks_exact(2)) {
        *out = (digit(pair[0])? << 4 | digit(pair[1])?) as u8;
    }
    Some(id)
}

/// The entries of the content of a tree object; `None` when it is not one.
fn entries(mut content: &[u8]) -> Option<Vec<TreeEntry>> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut last = Vec::new();
    while !content.is_empty() {
        let space = content.iter().position(|b| *b == b' ')?;
        let mode = match &content[..space] {
            b"40000" => Mode::Dir,
            b"120000" => Mode::Link,
            b"160000" => Mode::Submodule,
            b"100755" => Mode::File { exec: true },
            // Git once wrote 100664, and reads it as 100644.
            b"100644" | b"100664" => Mode::File { exec: false },
            _ => return None,
        };
        content = &content[space + 1..];
        let end = content.iter().position(|b| *b == 0)?;
        let name = content[..end].to_vec();
        if matches!(&name[..], b"" | b"." | b"..") || name.contains(&b'/') {
            return None;
        }
        // Git writes each name once and in this order, a folder's as if it ended in a slash, and none for a
        // repository. With two of one name, what is at it depends on who reads.
        let mut key = name.clone();
        if mode == Mode::Dir {
            key.push(b'/');
        }
        if key <= last || !seen.insert(name.clone()) || name.eq_ignore_ascii_case(b".git") {
            return None;
        }
        last = key;
        let (id, rest) = content[end + 1..].split_first_chunk::<20>()?;
        out.push(TreeEntry {
            mode,
            name,
            id: *id,
        });
        content = rest;
    }
    Some(out)
}

/// What the git delta `delta` makes of `base`; `None` when it is broken or over [`MAX_OBJECT`].
fn apply(base: &[u8], delta: &[u8]) -> Option<Vec<u8>> {
    let mut at = delta.iter().copied();
    let mut size = || {
        let (mut value, mut shift) = (0usize, 0);
        loop {
            let byte = at.next()?;
            value |= usize::from(byte & 0x7f).checked_shl(shift)?;
            if byte & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
            if shift > 28 {
                return None;
            }
        }
    };
    if size()? != base.len() {
        return None;
    }
    let size = size().filter(|size| *size <= MAX_OBJECT)?;
    let mut out = Vec::with_capacity(size);
    while let Some(op) = at.next() {
        if op & 0x80 != 0 {
            let mut number = |bits: u8| {
                let mut value = 0usize;
                for i in 0..8 {
                    if bits >> i & 1 != 0 {
                        value |= usize::from(at.next()?) << (8 * i);
                    }
                }
                Some(value)
            };
            let from = number(op & 0x0f)?;
            let len = match number(op >> 4 & 0x07)? {
                0 => 0x10000,
                len => len,
            };
            out.extend_from_slice(base.get(from..from.checked_add(len)?)?);
        } else if op != 0 {
            for _ in 0..op {
                out.push(at.next()?);
            }
        } else {
            return None;
        }
        if out.len() > size {
            return None;
        }
    }
    (out.len() == size).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Class: content of the repository's making that takes more memory, or other memory, than it should.
    #[test]
    fn a_broken_delta_or_tree_is_no_content() {
        let base = b"0123456789";
        // Copy four bytes from 2, then insert "ab".
        let good = [10, 6, 0x91, 2, 4, 2, b'a', b'b'];
        assert_eq!(apply(base, &good).unwrap(), b"2345ab");
        let huge = [10, 0xff, 0xff, 0xff, 0x7f, 0x80];
        for bad in [
            &good[..7],                       // An insert past the end.
            &[9, 6, 0x91, 2, 4, 2, 1, 1][..], // Another base's size.
            &[10, 6, 0x91, 8, 4],             // A copy past the base's end.
            &[10, 3, 0x91, 2, 4],             // More than it says.
            &[10, 5, 0x91, 2, 4],             // Less than it says.
            &[10, 1, 0],                      // The reserved instruction.
            &huge,
            &[0x80; 12],
            &[],
        ] {
            assert_eq!(apply(base, bad), None, "{bad:?}");
        }
        let entry = |mode: &str, name: &str| [mode, " ", name, "\0", &"i".repeat(20)].concat();
        assert_eq!(entries(entry("40000", "d").as_bytes()).unwrap().len(), 1);
        let two = |a: String, b: String| entries(&[a, b].concat().into_bytes()).is_some();
        let (file, dir) = ("100644", "40000");
        assert!(
            two(entry(file, "a.b"), entry(dir, "a")),
            "a folder sorts as `a/`"
        );
        assert!(!two(entry(file, "a"), entry(file, "a")));
        assert!(!two(entry(file, "a"), entry(dir, "a")));
        assert!(!two(entry(file, "b"), entry(file, "a")));
        for bad in ["..", ".", "", "a/b", ".git", ".GIT"] {
            assert_eq!(entries(entry("100644", bad).as_bytes()), None, "{bad:?}");
        }
        assert_eq!(entries(entry("100600", "a").as_bytes()), None);
        assert_eq!(entries(&entry("100644", "a").as_bytes()[..20]), None);
    }
}
