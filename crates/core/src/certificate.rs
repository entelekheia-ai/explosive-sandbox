// SPDX-License-Identifier: Apache-2.0
//! The declaration that a run leaves in the tested repository: its public form, when a run gets one, and what may be
//! written in it. The files are written and read in the binary.
//!
//! A field is here by its name: nothing of a run gets into a declaration by being new in the journal.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::de::{Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::context::Timestamp;
use crate::policy::Refusal;
use crate::state::{StoredEntry, Verification, VerifyResult, Vouched};
use crate::verdict::{Enforced, VerdictKind};

/// The folder of a repository that has the declarations and the page about them.
pub const FOLDER: &str = ".explosive-sandbox";
/// The folder in [`FOLDER`] with one file for each declaration.
pub const JOURNAL: &str = "journal";
/// The page in [`FOLDER`].
pub const PAGE: &str = "README.md";

/// The most characters an `about` has, and a `reading`.
pub const MAX_ABOUT: usize = 200;
pub const MAX_READING: usize = 1000;
/// The most characters a [`Declaration::project_folder`] has.
const MAX_FOLDER: usize = 1000;
/// The most bytes of a file that is read as a declaration.
pub const MAX_BYTES: u64 = 64 << 10;

/// How [`Declaration::by`] starts, before the version.
const PROGRAM: &str = "ref:url:entelekheia.ai/p/explosive-sandbox@";
/// How it started in what a build of 0.3.0 before its release wrote.
const PROGRAM_BEFORE: &str = "explosive-sandbox ";

/// What who asks for a declaration writes in it. Both texts are public: the method of the test does not belong in them, nor a flaw
/// that is not mended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// What is tested, in a sentence.
    #[schemars(length(min = 1, max = MAX_ABOUT))]
    pub about: String,
    /// What was concluded from the run, and what was not. Never taken from what the run printed.
    #[schemars(length(min = 1, max = MAX_READING))]
    pub reading: String,
}

impl Request {
    /// Refuses a text that is empty or blank, too long, or has a character that is not seen as it is ([`is_plain`]).
    pub fn check(&self) -> Result<(), Refusal> {
        for (name, text, most) in [
            ("about", &self.about, MAX_ABOUT),
            ("reading", &self.reading, MAX_READING),
        ] {
            check_text(text, most)
                .map_err(|why| Refusal::unkeyed(format!("the certificate's `{name}` {why}")))?;
        }
        Ok(())
    }
}

pub(crate) fn check_text(text: &str, most: usize) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("is empty".to_owned());
    }
    if text.chars().count() > most {
        return Err(format!("has more than {most} characters"));
    }
    if !text.chars().all(is_plain) {
        return Err("has a line break or another character that is not seen as it is".to_owned());
    }
    Ok(())
}

/// Whether `c` is seen as it is. A control character is not, nor one that breaks a line, changes the direction of the text or
/// takes no room: a reader would see another text than the one that is there.
pub fn is_plain(c: char) -> bool {
    let hidden = matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    );
    !c.is_control() && !hidden
}

/// What a repository says of a run that passed: which commit was tested, when, and under what isolation. There is one only for a
/// command that ended with 0 on files that are the commit's, so it does not say either. Nothing signs it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Declaration {
    /// The full name of the commit that was tested.
    pub commit: String,
    /// The day the run started, in UTC.
    pub tested_at: String,
    /// What was tested, as who asked wrote it.
    pub about: String,
    /// What was concluded, as who asked wrote it.
    pub reading: String,
    /// The folder of the repository that was tested; absent when it was all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_folder: Option<String>,
    /// How many installed packages each step vouches for, by package manager; absent when there was none.
    #[serde(default, skip_serializing_if = "Vouched::is_empty")]
    pub packages: Vouched,
    /// How many of them no lockfile of the commit names, by package manager; absent when it names each.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outside_lockfile: BTreeMap<String, u64>,
    /// How many files were let through with nothing to vouch for them; absent when none was.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub excepted: u64,
    /// How many files were put beside the project to test it; absent when none was.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub test_files: u64,
    /// What the sandbox enforced.
    pub enforced: Enforced,
    /// The program that wrote it and its version, from which its form follows.
    pub by: String,
    /// The SHA-256 of the full record, which stays with who ran the test.
    pub record: String,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

/// How [`Declaration::record`] starts, before 64 hexadecimal digits.
const SHA256: &str = "sha256:";

impl Declaration {
    /// The declaration of the run of `entry` by its answer of `verify`, with `record` still empty: the full record covers the
    /// rest of it. `version` is of the program that writes it. Refuses, saying why there is none, for a run whose command did not end with 0,
    /// one that is not `verified` by its own commit, and a secure one.
    pub fn of(
        entry: &StoredEntry,
        answer: &Verification,
        request: &Request,
        project_folder: Option<&str>,
        version: &str,
    ) -> Result<Declaration, Refusal> {
        let no = |why: &str| Refusal::unkeyed(format!("there is no declaration: {why}"));
        request.check()?;
        passed(entry)?;
        if answer.run != entry.id || !answer.own_commit {
            return Err(no(
                "the answer of `verify` is not about this run and its own commit",
            ));
        }
        if answer.result != VerifyResult::Verified {
            let why = answer.refusal.as_deref().unwrap_or(&answer.summary);
            return Err(no(&format!("the files are not verified: {why}")));
        }
        let commit = answer.commit.clone().filter(|name| is_object(name));
        let commit = commit.ok_or_else(|| no("the commit is not known"))?;
        let enforced = entry.data.pointer("/verdict/enforced").cloned();
        let enforced = enforced.and_then(|e| serde_json::from_value(e).ok());
        let enforced = enforced.ok_or_else(|| no("what was enforced is not known"))?;
        let tested_at = day_of(&entry.id).ok_or_else(|| no("when the run started is not known"))?;
        if let Some(folder) = project_folder {
            check_text(folder, MAX_FOLDER)
                .map_err(|why| no(&format!("the project's folder in the repository {why}")))?;
        }
        Ok(Declaration {
            commit,
            tested_at,
            about: request.about.clone(),
            reading: request.reading.clone(),
            project_folder: project_folder.map(str::to_owned),
            packages: answer.vouched.clone(),
            outside_lockfile: answer.outside_lockfile.clone(),
            excepted: answer.excepted,
            test_files: answer.test_files,
            enforced,
            by: format!("{PROGRAM}{version}"),
            record: String::new(),
        })
    }

    /// Reads the declaration `text` in the form of the program's `version`. Everything in it can be another's. Refuses one that a later
    /// version wrote, whose form is not known here, and one that is not in this form to the last field. A name that is there twice at any
    /// depth is no form: a person can read the one and a program the other.
    pub fn parse(text: &str, version: &str) -> Result<Declaration, Refusal> {
        /// The one field that every form has.
        #[derive(Deserialize)]
        struct By {
            by: String,
        }
        let no = |why: &str| Refusal::unkeyed(format!("it is no declaration: {why}"));
        if !has_each_name_once(text) {
            return Err(no("it is no JSON, or has a name twice in one place"));
        }
        let By { by } =
            serde_json::from_str(text).map_err(|_| no("it does not say who wrote it"))?;
        let own = { by.strip_prefix(PROGRAM) }.or_else(|| by.strip_prefix(PROGRAM_BEFORE));
        let own = own.and_then(version_of);
        let own = own.ok_or_else(|| no("it does not name a version of explosive-sandbox"))?;
        if version_of(version).is_some_and(|here| own > here) {
            return Err(Refusal::unkeyed(
                "a later version of explosive-sandbox wrote it, in a form this one does not know",
            ));
        }
        // What does not fit is not repeated: it can be any text.
        let one: Declaration =
            serde_json::from_str(text).map_err(|_| no("it is not in the form of its version"))?;
        let request = Request {
            about: one.about.clone(),
            reading: one.reading.clone(),
        };
        let is_folder = |folder: &String| check_text(folder, MAX_FOLDER).is_ok();
        let mut managers = one.packages.keys().chain(one.outside_lockfile.keys());
        let mut steps = one.packages.values().flat_map(BTreeMap::keys);
        let is_word = |word: &String| crate::state::is_short_word(word);
        let fits = request.check().is_ok()
            && is_object(&one.commit)
            && is_day(&one.tested_at)
            && one.project_folder.as_ref().is_none_or(is_folder)
            && managers.all(is_word)
            && steps.all(is_word)
            && one.digest().is_some();
        fits.then_some(one)
            .ok_or_else(|| no("a field of it has another form"))
    }

    /// The 64 hexadecimal digits of [`Declaration::record`]; `None` when it is anything else, since they name a folder.
    pub fn digest(&self) -> Option<&str> {
        let digits = self.record.strip_prefix(SHA256)?;
        (digits.len() == 64 && is_hex(digits)).then_some(digits)
    }

    /// The declaration with the digest of its record, as 64 hexadecimal digits.
    pub fn with_record(mut self, digits: &str) -> Declaration {
        self.record = format!("{SHA256}{digits}");
        self
    }

    /// The bytes that the record covers: the declaration without the record's own digest, in one form.
    pub fn covered(&self) -> Vec<u8> {
        let bare = Declaration {
            record: String::new(),
            ..self.clone()
        };
        serde_json::to_vec(&bare).expect("a declaration is always JSON")
    }

    /// The name of its file in [`JOURNAL`]; `None` when it has no record yet.
    pub fn file_name(&self) -> Option<String> {
        let commit = self.commit.get(..12)?;
        let digest = self.digest()?.get(..8)?;
        Some(format!("{}-{commit}-{digest}.json", self.tested_at))
    }
}

/// Refuses when the run of `entry` is one that gets no declaration whatever its files are: a secure one, and one whose command did not
/// end by itself with 0.
pub fn passed(entry: &StoredEntry) -> Result<(), Refusal> {
    let no = |why: String| Err(Refusal::unkeyed(format!("there is no declaration: {why}")));
    if entry.data.get("omitted").is_some_and(|o| !o.is_null()) {
        return no("the run was secure, and no record of it was kept".to_owned());
    }
    let ok = serde_json::to_value(VerdictKind::Ok).ok();
    let verdict = entry.data.pointer("/verdict/verdict");
    let code = entry.data.pointer("/verdict/exitCode");
    if verdict != ok.as_ref() || code.and_then(|c| c.as_i64()) != Some(0) {
        let verdict = verdict.and_then(|v| v.as_str()).unwrap_or("unknown");
        return no(format!(
            "the command did not end with 0, and its verdict is `{verdict}`"
        ));
    }
    Ok(())
}

/// Whether `text` is JSON in which no object has a name twice, at any depth.
pub fn has_each_name_once(text: &str) -> bool {
    serde_json::from_str::<Once>(text).is_ok()
}

/// Any JSON in which no object has a name twice.
struct Once;

impl<'de> Deserialize<'de> for Once {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Once, D::Error> {
        from.deserialize_any(Once)
    }
}

impl<'de> Visitor<'de> for Once {
    type Value = Once;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_bool<E>(self, _: bool) -> Result<Once, E> {
        Ok(Once)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Once, E> {
        Ok(Once)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Once, E> {
        Ok(Once)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Once, E> {
        Ok(Once)
    }
    fn visit_str<E>(self, _: &str) -> Result<Once, E> {
        Ok(Once)
    }
    fn visit_unit<E>(self) -> Result<Once, E> {
        Ok(Once)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<Once, A::Error> {
        while all.next_element::<Once>()?.is_some() {}
        Ok(Once)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> Result<Once, A::Error> {
        let mut met = BTreeSet::new();
        while let Some((name, _)) = all.next_entry::<String, Once>()? {
            if !met.insert(name) {
                return Err(serde::de::Error::custom("a name twice"));
            }
        }
        Ok(Once)
    }
}

fn is_hex(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `name` is the full name of a git object, by SHA-1 or by SHA-256.
fn is_object(name: &str) -> bool {
    matches!(name.len(), 40 | 64) && is_hex(name)
}

/// The three numbers of a version as this program has them.
fn version_of(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.').map(|part| {
        let is_number = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        is_number.then(|| part.parse().ok()).flatten()
    });
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

/// The day in UTC of the `when` of the identifier `id`.
fn day_of(id: &str) -> Option<String> {
    let parsed = ref_id::parse(id).ok().filter(|p| p.status == "ok")?;
    let when = parsed.qualifiers.iter().find(|q| q.key == "when")?;
    let day = Timestamp::parse(&when.value)?.rfc3339();
    day.get(..10).map(str::to_owned)
}

fn is_day(text: &str) -> bool {
    let is_so = |(n, b): (usize, u8)| {
        if n == 4 || n == 7 {
            b == b'-'
        } else {
            b.is_ascii_digit()
        }
    };
    text.len() == 10 && text.bytes().enumerate().all(is_so)
}

#[cfg(test)]
mod tests;
