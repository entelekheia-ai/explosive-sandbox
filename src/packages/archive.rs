// SPDX-License-Identifier: Apache-2.0
//! Reading the archive of a package as a stream, within bounds. Nothing is written, and nothing of it is kept but hashes and the few texts an
//! adapter asks for.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufReader, Read};

use sha2::{Digest, Sha256, Sha512};

use super::{Hash, MAX_MAGIC};
use crate::stage::tree::{Blob, Id, object, split};

/// The largest archive read, the most it may unpack to, and the most files in it.
pub(crate) const MAX_ARCHIVE: u64 = 256 << 20;
pub(super) const MAX_UNPACKED: u64 = 1 << 30;
const MAX_FILES: usize = 100_000;
/// The most bytes of a header that extends another, of a path, and of a file whose text is kept.
const MAX_HEADER: u64 = 64 * 1024;
const MAX_PATH: usize = 4096;
const MAX_TEXT: u64 = 1 << 20;
/// The most folders on the way to a file of an archive, and the most bytes their names take together.
pub(super) const MAX_DEPTH: usize = 64;
const MAX_NAMES: usize = 32 << 20;

/// What an adapter needs of an archive beside git's hash of each file.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Wants {
    /// The folder at the top of a package that the tool passes over as it installs one.
    pub without: Option<&'static str>,
    /// The paths of the files whose bytes are kept. An archive with one of over 1 MiB, or with one twice, is no reference.
    pub texts: &'static [&'static str],
    /// The name of files that are given apart, each as often as it is there: the tool gives them another name.
    pub apart: Option<&'static str>,
    /// Whether each file's SHA-256 is wanted.
    pub sha256: bool,
    /// Whether the hash each file has as a command is ([`File::make_command`]).
    pub commands: bool,
}

/// A file of an archive. Its hash is of what was read: an adapter chooses among files and makes none up.
#[derive(Debug, Clone)]
pub(crate) struct File {
    id: Id,
    exec: bool,
    /// Whether anyone at all may execute it.
    any: bool,
    /// The hash it has without the `\r` at the end of a first line that names an interpreter.
    as_command: Option<Id>,
    /// Its first bytes, as many as [`super::is_tolerated`] looks at.
    first: Vec<u8>,
    sha256: Option<[u8; 32]>,
}

impl File {
    /// The file with these bytes, that the tool adds to a package.
    #[cfg_attr(not(test), expect(dead_code, reason = "cargo adds a file, npm none"))]
    pub(crate) fn made(content: &[u8]) -> Option<File> {
        Some(File {
            id: object("blob", content).ok()?,
            exec: false,
            any: false,
            as_command: None,
            first: content[..content.len().min(MAX_MAGIC)].to_vec(),
            sha256: Some(Sha256::digest(content).into()),
        })
    }

    pub(super) fn id(&self) -> Id {
        self.id
    }

    pub(super) fn is_exec(&self) -> bool {
        self.exec
    }

    pub(super) fn first(&self) -> &[u8] {
        &self.first
    }

    /// Whether anyone may execute it, by the archive.
    pub(crate) fn is_exec_for_any(&self) -> bool {
        self.any
    }

    /// Its SHA-256, when [`Wants::sha256`] asked for it.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "cargo's list has it, npm has none")
    )]
    pub(crate) fn sha256(&self) -> Option<&[u8; 32]> {
        self.sha256.as_ref()
    }

    /// Has it executable, or not, as the tool leaves it.
    pub(crate) fn set_exec(&mut self, exec: bool) {
        self.exec = exec;
    }

    /// Has it as npm leaves a command: executable, and without the `\r` at the end of a first line that names an interpreter.
    pub(crate) fn make_command(&mut self) {
        self.exec = true;
        self.id = self.as_command.unwrap_or(self.id);
    }
}

/// What an archive holds.
#[derive(Debug)]
pub(crate) struct Archive {
    hash: Hash,
    files: BTreeMap<String, File>,
    apart: Vec<(String, File)>,
    folders: HashSet<String>,
    texts: BTreeMap<String, Vec<u8>>,
}

impl Archive {
    /// The hash it was found by, and has.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "cargo's list has it, npm has none")
    )]
    pub(crate) fn hash(&self) -> &Hash {
        &self.hash
    }

    /// Its files by path, without the archive's own first folder and those of [`Wants::apart`].
    pub(crate) fn files(&self) -> &BTreeMap<String, File> {
        &self.files
    }

    /// The files of [`Wants::apart`], in their order.
    pub(crate) fn apart(&self) -> &[(String, File)] {
        &self.apart
    }

    /// The bytes of the file at `path`, when it is one of [`Wants::texts`].
    pub(crate) fn text(&self, path: &str) -> Option<&[u8]> {
        self.texts.get(path).map(Vec::as_slice)
    }

    /// The folders above its files, and those that are entries of their own.
    pub(super) fn into_folders(self) -> HashSet<String> {
        self.folders
    }
}

/// What is hashed as it is read.
struct Hashed<R>(R, Hasher);

enum Hasher {
    Sha512(Sha512),
    Sha256(Sha256),
}

impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        match &mut self.1 {
            Hasher::Sha512(hasher) => hasher.update(&buf[..n]),
            Hasher::Sha256(hasher) => hasher.update(&buf[..n]),
        }
        Ok(n)
    }
}

/// What `archive` holds, when what was read of it has the hash `wanted`. It is hashed as it is read, once: what is read again can be other
/// bytes.
pub(super) fn read(
    archive: impl Read,
    wanted: &Hash,
    wants: &Wants,
    late: &dyn Fn() -> bool,
) -> Option<Archive> {
    let hasher = match wanted {
        Hash::Sha512(_) => Hasher::Sha512(Sha512::new()),
        Hash::Sha256(_) => Hasher::Sha256(Sha256::new()),
    };
    let mut archive = Hashed(archive.take(MAX_ARCHIVE), hasher);
    let buffered = BufReader::with_capacity(128 * 1024, &mut archive);
    let found = unpack(buffered, wanted, wants, late)?;
    // To the end, in which nothing is by what the reader above accepts.
    std::io::copy(&mut archive, &mut std::io::sink()).ok()?;
    let got = match archive.1 {
        Hasher::Sha512(hasher) => Hash::Sha512(hasher.finalize().into()),
        Hasher::Sha256(hasher) => Hash::Sha256(hasher.finalize().into()),
    };
    (got == *wanted).then_some(found)
}

/// The files of `archive`, whose hash is not looked at. `None` for one that a tool could have installed otherwise than it is read here: a path
/// that leaves the folder, one path twice with two contents or in two cases, something after its end, or more than the bounds.
pub(super) fn unpack(
    archive: impl Read,
    hash: &Hash,
    wants: &Wants,
    late: &dyn Fn() -> bool,
) -> Option<Archive> {
    let gunzip = flate2::read::MultiGzDecoder::new(archive).take(MAX_UNPACKED);
    let mut tar = tar::Archive::new(gunzip);
    let mut files: BTreeMap<String, File> = BTreeMap::new();
    let mut apart = Vec::new();
    let mut texts = BTreeMap::new();
    let mut folders = HashSet::new();
    // Each path by its name in lowercase: two that differ only so are one on most Macs.
    let mut cases: HashMap<String, String> = HashMap::new();
    let mut names = MAX_NAMES;
    let mut long = None;
    // Raw, since a header that extends the next entry is otherwise held whole at any size.
    for entry in tar.entries().ok()?.raw(true) {
        let mut entry = entry.ok()?;
        if late() || files.len() + folders.len() + apart.len() >= MAX_FILES {
            return None;
        }
        let kind = entry.header().entry_type();
        if let Some(extends) = Extends::of(kind) {
            if entry.size() > MAX_HEADER {
                return None;
            }
            let mut content = Vec::new();
            entry.read_to_end(&mut content).ok()?;
            match extends {
                Extends::Path => {
                    let end = content
                        .iter()
                        .position(|b| *b == 0)
                        .unwrap_or(content.len());
                    content.truncate(end);
                    long = Some(content);
                }
                Extends::Records => long = pax_path(&content)?.or(long),
                Extends::All if pax_path(&content)?.is_some() => return None,
                Extends::All | Extends::Link => {}
            }
            continue;
        }
        let path = match long.take() {
            Some(path) => path,
            None => entry.header().path_bytes().into_owned(),
        };
        let path = String::from_utf8(path)
            .ok()
            .filter(|path| path.len() <= MAX_PATH)?;
        // Before there was a type for it, a folder was a name that ends in a slash.
        let is_folder = kind.is_dir() || kind.is_file() && path.ends_with('/');
        // Links and devices are left out.
        if !is_folder && !kind.is_file() && !kind.is_contiguous() {
            continue;
        }
        // The first folder is the archive's own, `package` as a rule. A step that is no name is one a tool could count, but for a
        // dot after that folder, which goes nowhere.
        let mut steps: Vec<&str> = path.strip_suffix('/').unwrap_or(&path).split('/').collect();
        if steps[0] != "." {
            steps.retain(|step| *step != ".");
        }
        if steps.len() > MAX_DEPTH || steps.iter().any(|step| matches!(*step, "" | "." | "..")) {
            return None;
        }
        // What a folder has for a body can be read as entries.
        if is_folder && entry.size() > 0 {
            return None;
        }
        let rest = steps[1..].join("/");
        if rest.is_empty() || rest.split('/').next() == wants.without {
            continue;
        }
        let above = rest.match_indices('/').map(|(end, _)| &rest[..end]);
        folders.extend(above.map(str::to_owned));
        for (end, _) in rest.match_indices('/').chain([(rest.len(), "")]) {
            let part = &rest[..end];
            let folded = part.to_lowercase();
            match cases.get(&folded) {
                Some(one) if one == part => {}
                Some(_) => return None,
                None => {
                    names = names.checked_sub(part.len() + folded.len())?;
                    cases.insert(folded, part.to_owned());
                }
            }
        }
        if is_folder {
            folders.insert(rest);
            continue;
        }
        let mode = entry.header().mode().ok()?;
        let (exec, any) = (mode & 0o100 != 0, mode & 0o111 != 0);
        let size = entry.size();
        if wants.texts.contains(&&rest[..]) {
            if size > MAX_TEXT {
                return None;
            }
            let mut content = Vec::new();
            entry.read_to_end(&mut content).ok()?;
            let file = File {
                id: object("blob", &content).ok()?,
                exec,
                any,
                as_command: None,
                first: Vec::new(),
                sha256: wants.sha256.then(|| Sha256::digest(&content).into()),
            };
            if content.len() as u64 != size || files.insert(rest.clone(), file).is_some() {
                return None;
            }
            texts.insert(rest, content);
            continue;
        }
        let file = File {
            exec,
            any,
            ..hash_entry(&mut entry, size, wants, late)?
        };
        // Twice the same is one file: some tools write it by two names of one path.
        let is = (file.id, exec, any);
        let is_same = |other: File| (other.id, other.exec, other.any) == is;
        if Some(split(&rest).1) == wants.apart {
            apart.push((rest, file));
        } else if !files.insert(rest, file).is_none_or(is_same) {
            return None;
        }
    }
    // Whatever follows the end, a reader that goes on would install.
    let mut after = tar.into_inner();
    let mut buf = vec![0; 128 * 1024];
    loop {
        match after.read(&mut buf).ok()? {
            0 => break,
            n if buf[..n].iter().all(|b| *b == 0) && !late() => {}
            _ => return None,
        }
    }
    if after.limit() == 0 {
        return None;
    }
    Some(Archive {
        hash: *hash,
        files,
        apart,
        folders,
        texts,
    })
}

/// An entry that says something of those after it.
enum Extends {
    /// GNU's long path of the next one.
    Path,
    /// GNU's long target of the next link, which is left out.
    Link,
    /// The records of the next one.
    Records,
    /// The records of all that follow.
    All,
}

impl Extends {
    fn of(kind: tar::EntryType) -> Option<Extends> {
        match () {
            () if kind.is_gnu_longname() => Some(Extends::Path),
            () if kind.is_gnu_longlink() => Some(Extends::Link),
            () if kind.is_pax_local_extensions() => Some(Extends::Records),
            () if kind.is_pax_global_extensions() => Some(Extends::All),
            () => None,
        }
    }
}

/// The path in the pax records `content`, if any. `None` for broken records, and for those that readers do not all heed
/// alike.
fn pax_path(mut content: &[u8]) -> Option<Option<Vec<u8>>> {
    let mut path = None;
    while !content.is_empty() {
        let space = content.iter().position(|b| *b == b' ')?;
        let len: usize = std::str::from_utf8(&content[..space]).ok()?.parse().ok()?;
        let record = content.get(space + 1..len)?.strip_suffix(b"\n")?;
        let equals = record.iter().position(|b| *b == b'=')?;
        match &record[..equals] {
            // Some heed these, and npm takes a line break in a value for the end of the record.
            b"size" | b"mode" | b"type" => return None,
            _ if record.contains(&b'\n') => return None,
            b"path" => path = Some(record[equals + 1..].to_vec()),
            _ => {}
        }
        content = &content[len..];
    }
    Some(path)
}

/// The entry of `size` bytes as a file, whose mode is not looked at.
fn hash_entry(
    entry: &mut impl Read,
    size: u64,
    wants: &Wants,
    late: &dyn Fn() -> bool,
) -> Option<File> {
    // As much of the first line as npm looks at.
    let mut head = Vec::new();
    entry.by_ref().take(2048).read_to_end(&mut head).ok()?;
    let line = head.iter().position(|b| *b == b'\n');
    let cr = line.filter(|n| head.starts_with(b"#!") && *n > 2 && head[n - 1] == b'\r');
    let mut whole = Blob::new(size);
    whole.add(&head);
    let mut sha256 = wants.sha256.then(|| Sha256::new_with_prefix(&head));
    let mut command = cr.filter(|_| wants.commands).map(|n| {
        let mut blob = Blob::new(size - 1);
        blob.add(&head[..n - 1]);
        blob.add(&head[n..]);
        blob
    });
    let mut buf = vec![0; 64 * 1024];
    loop {
        match entry.read(&mut buf).ok()? {
            0 => break,
            n => {
                whole.add(&buf[..n]);
                if let Some(command) = &mut command {
                    command.add(&buf[..n]);
                }
                if let Some(sha256) = &mut sha256 {
                    sha256.update(&buf[..n]);
                }
            }
        }
        if late() {
            return None;
        }
    }
    let as_command = match command {
        Some(command) => Some(command.done()?),
        None => None,
    };
    head.truncate(MAX_MAGIC);
    Some(File {
        id: whole.done()?,
        exec: false,
        any: false,
        as_command,
        first: head,
        sha256: sha256.map(|sha256| sha256.finalize().into()),
    })
}
