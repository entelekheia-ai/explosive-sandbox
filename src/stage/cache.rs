// SPDX-License-Identifier: Apache-2.0
//! The hashes of a project's files, kept between runs in `<data>/provenance/`, one file per project. A cache that is
//! missing or cannot be read is empty, and one that cannot be written is not: hashing again is all it costs.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::tree::{Id, Stat, object};

const MAGIC: &[u8] = b"explosive-sandbox provenance 1\n";
/// The numbers of a record: inode, size, mtime, ctime and hash.
const FIXED: usize = 8 + 8 + 16 + 16 + 20;
/// The largest cache read or written: some two million files.
const MAX_BYTES: u64 = 256 << 20;
/// The projects kept; past it the one written longest ago goes.
const MAX_FILES: usize = 64;

/// What was known of an original file when it was hashed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Record {
    ino: u64,
    size: u64,
    mtime_ns: i128,
    ctime_ns: i128,
    pub id: Id,
}

impl Record {
    pub(super) fn new(stat: &Stat, id: Id) -> Record {
        Record {
            ino: stat.ino,
            size: stat.size,
            mtime_ns: stat.mtime_ns,
            ctime_ns: stat.ctime_ns,
            id,
        }
    }

    /// Whether the file `stat` describes is as it was.
    pub(super) fn is_of(&self, stat: &Stat) -> bool {
        *self == Record::new(stat, self.id)
    }
}

/// The cache of the project whose canonical path is `project`. Not named by what the project says of itself,
/// which another could say too.
fn file_of(dir: &Path, project: &Path) -> Option<PathBuf> {
    let id = object("path", project.as_os_str().as_encoded_bytes()).ok()?;
    let name: String = id.iter().map(|b| format!("{b:02x}")).collect();
    Some(dir.join(format!("{name}.cache")))
}

/// The records of `project` in the cache directory `dir`.
pub(super) fn load(dir: &Path, project: &Path) -> HashMap<String, Record> {
    let read = || {
        let file = std::fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(file_of(dir, project)?)
            .ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES).read_to_end(&mut bytes).ok()?;
        decode(&bytes)
    };
    read().unwrap_or_default()
}

/// Replaces the cache of `project` with `records`, whole: of two runs that end together, the last one's stands.
pub(super) fn save(dir: &Path, project: &Path, records: &HashMap<String, Record>) {
    let bytes = encode(records);
    let Some(path) = file_of(dir, project).filter(|_| bytes.len() as u64 <= MAX_BYTES) else {
        return;
    };
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir);
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = path.with_extension(format!("{}-{n}.part", std::process::id()));
    let written = std::fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)
        .and_then(|mut file| file.write_all(&bytes))
        .and_then(|()| std::fs::rename(&part, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    evict(dir);
}

/// Removes the files written longest ago over [`MAX_FILES`], those a killed run left half written included.
fn evict(dir: &Path) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = read
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort();
    let over = files.len().saturating_sub(MAX_FILES);
    for (_, path) in &files[..over] {
        let _ = std::fs::remove_file(path);
    }
}

fn encode(records: &HashMap<String, Record>) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    for (path, r) in records {
        let Ok(len) = u32::try_from(path.len()) else {
            continue;
        };
        out.extend(len.to_le_bytes());
        out.extend(path.as_bytes());
        out.extend(r.ino.to_le_bytes());
        out.extend(r.size.to_le_bytes());
        out.extend(r.mtime_ns.to_le_bytes());
        out.extend(r.ctime_ns.to_le_bytes());
        out.extend(r.id);
    }
    out
}

/// `None` when anything is not as [`encode`] writes it.
fn decode(bytes: &[u8]) -> Option<HashMap<String, Record>> {
    fn take<const N: usize>(rest: &mut &[u8]) -> Option<[u8; N]> {
        let (head, tail) = rest.split_first_chunk::<N>()?;
        *rest = tail;
        Some(*head)
    }
    let mut rest = bytes.strip_prefix(MAGIC)?;
    let mut out = HashMap::new();
    while !rest.is_empty() {
        let len = u32::from_le_bytes(take(&mut rest)?) as usize;
        if rest.len() < len.checked_add(FIXED)? {
            return None;
        }
        let (path, tail) = rest.split_at(len);
        rest = tail;
        let record = Record {
            ino: u64::from_le_bytes(take(&mut rest)?),
            size: u64::from_le_bytes(take(&mut rest)?),
            mtime_ns: i128::from_le_bytes(take(&mut rest)?),
            ctime_ns: i128::from_le_bytes(take(&mut rest)?),
            id: take(&mut rest)?,
        };
        out.insert(std::str::from_utf8(path).ok()?.to_owned(), record);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cache_reads_back_whole_or_as_empty() {
        let record = Record {
            ino: 7,
            size: u64::MAX,
            mtime_ns: -1,
            ctime_ns: i128::from(u64::MAX) * 3,
            id: [9; 20],
        };
        let records = HashMap::from([("a".to_owned(), record), ("d/é".to_owned(), record)]);
        let bytes = encode(&records);
        assert_eq!(decode(&bytes), Some(records.clone()));
        let one = MAGIC.len() + 4 + 1 + FIXED;
        for end in 0..bytes.len() {
            // Cut between two records it reads as a smaller cache, which is a true one.
            let read = decode(&bytes[..end]);
            assert!(read.is_none_or(|r| r.len() < 2), "{end} of {one}");
        }
        let mut long = MAGIC.to_vec();
        long.extend(u32::MAX.to_le_bytes());
        assert_eq!(decode(&long), None);
    }

    #[test]
    fn each_project_has_a_private_file_and_the_oldest_go() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("provenance");
        let records = HashMap::from([(
            "a".to_owned(),
            Record {
                ino: 1,
                size: 2,
                mtime_ns: 3,
                ctime_ns: 4,
                id: [5; 20],
            },
        )]);
        for n in 0..MAX_FILES + 3 {
            save(&dir, Path::new(&format!("/p{n}")), &records);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), MAX_FILES);
        let last = Path::new("/p66");
        assert_eq!(mode(&file_of(&dir, last).unwrap()), 0o600);
        assert_eq!(load(&dir, last), records);
        assert_eq!(load(&dir, Path::new("/p0")), HashMap::new());
        // A link in the file's place is not read.
        let (there, link) = (
            file_of(&dir, last).unwrap(),
            file_of(&dir, Path::new("/l")).unwrap(),
        );
        std::os::unix::fs::symlink(there, link).unwrap();
        assert_eq!(load(&dir, Path::new("/l")), HashMap::new());
    }
}
