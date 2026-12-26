// SPDX-License-Identifier: Apache-2.0
//! The commit a package is a folder of. Its object is hashed again, so where it was kept does not matter.

use std::io::Read;

use crate::repo::id_of;
use crate::stage::tree::{Id, object};

/// The most bytes of a commit's object: its message can be long.
const MAX_COMMIT: u64 = 1 << 20;

/// The tree of the commit `name`, whose object is `file` as git keeps one by itself. `None` when what is read is no commit, is over the
/// bound, or has another name than `name`.
pub(super) fn tree_of(file: impl Read, name: &Id) -> Option<Id> {
    let mut bytes = Vec::new();
    let mut whole = flate2::read::ZlibDecoder::new(file).take(MAX_COMMIT + 1);
    whole.read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_COMMIT {
        return None;
    }
    let end = bytes.iter().position(|b| *b == 0)?;
    let content = &bytes[end + 1..];
    if bytes[..end] != *format!("commit {}", content.len()).as_bytes()
        || object("commit", content).ok()? != *name
    {
        return None;
    }
    let line = content.split(|b| *b == b'\n').next()?;
    id_of(std::str::from_utf8(line).ok()?.strip_prefix("tree ")?)
}
