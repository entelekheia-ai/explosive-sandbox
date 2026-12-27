// SPDX-License-Identifier: Apache-2.0
//! The addresses that are asked: an adapter says the host and the path, and only one that is plain becomes an address.

/// The longest path of an address.
const MAX_PATH: usize = 4096;

/// An address over HTTPS, as an adapter gives it. The host can be another for each package, as for git's hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Address {
    pub host: String,
    /// With its first slash.
    pub path: String,
    /// What is after the path. An adapter names one that is known here, and gives no text of its own.
    pub query: Option<Query>,
}

/// The one query that is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Query {
    /// `service=git-upload-pack`: at `info/refs` of a repository, for its references.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "no adapter has packages at git's hosts yet")
    )]
    UploadPack,
}

impl Query {
    fn text(self) -> &'static str {
        match self {
            Query::UploadPack => "?service=git-upload-pack",
        }
    }
}

/// An address that was looked at. Only [`Address::url`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Url(String);

impl Url {
    /// Its text, which has nothing that ends a quoted word.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl Address {
    /// The address as it is asked; `None` for a host that is no plain name in lowercase, as one with a port, a user or numbers alone, and for
    /// a path with an empty step, one that goes up or stays, or a character that is not plain.
    pub(crate) fn url(&self) -> Option<Url> {
        let label = |label: &str| {
            let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(plain)
        };
        let last = self.host.rsplit_once('.')?.1;
        let is_host = self.host.len() <= 253
            && self.host.split('.').all(label)
            && last.starts_with(|c: char| c.is_ascii_lowercase());
        let is_path =
            self.path.len() <= MAX_PATH && self.path.strip_prefix('/')?.split('/').all(is_step);
        let query = self.query.map_or("", Query::text);
        (is_host && is_path).then(|| Url(format!("https://{}{}{query}", self.host, self.path)))
    }
}

/// Whether `step` is a plain step of a path, with what is not as `%XX`.
fn is_step(step: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~@+%".contains(&b);
    let is_written = |rest: &str| {
        let two = rest.as_bytes().get(..2);
        two.is_some_and(|two| two.iter().all(u8::is_ascii_hexdigit))
    };
    // A dot can be written so too.
    let read = step.to_ascii_lowercase().replace("%2e", ".");
    step.bytes().all(plain)
        && step.split('%').skip(1).all(is_written)
        && !matches!(&read[..], "" | "." | "..")
}
