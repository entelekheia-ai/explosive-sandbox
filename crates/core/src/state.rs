// SPDX-License-Identifier: Apache-2.0
//! The published format of the run state: the queue entry and the journal entry.
//!
//! Both are envelopes of the `ref:` scheme: the run's identifier, and our data beside it. Two versions
//! of the binary can share one data directory, so what is stored is read as a [`StoredEntry`], never
//! into the types it was written from: those refuse a field or an enum value of a later version.

use std::collections::BTreeMap;
use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::admission::WaitsFor;
use crate::context::{RunContext, Timestamp};
use crate::policy::{Refusal, ResolvedLimits, ResolvedRun};
use crate::spec::{BackendId, Limits, NetworkProfile, RunSpec};
use crate::verdict::Verdict;

/// The version both entries are written at. It rises when a field is removed or changes meaning; a new
/// field or a new enum value keeps it, and a reader passes over what it does not know.
pub const FORMAT_VERSION: u32 = 1;

/// The longest identifier a run gets: [`context`](crate::context) bounds each part the project supplies.
pub const MAX_ID_BYTES: usize = 4096;

/// The version a [`Verification`] is written at; it rises as [`FORMAT_VERSION`] does.
pub const VERIFICATION_VERSION: u32 = 1;

/// The most package managers one record speaks of.
pub const MAX_MANAGERS: usize = 8;

/// The most words one record has of one kind for one manager: its [`settings`](PackagesFound::settings), and what [`Vouched`] counts by, of which
/// there are four steps and two words beside them.
pub const MAX_WORDS: usize = 8;

/// Whether `text` can be the name of a package manager, or another short word of a record that is ours and not the project's: a small
/// letter, then small letters, digits, `.`, `+` or `-`, 32 at most.
pub fn is_short_word(text: &str) -> bool {
    let rest = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b".+-".contains(&b);
    text.len() <= 32 && text.starts_with(|c: char| c.is_ascii_lowercase()) && text.bytes().all(rest)
}

/// How many packages of each manager have each word: the highest step that was proved of them, `signed`, `published`, `git-commit` or `locked`;
/// `contradicted`, for those altered or not the ones their host signed, whatever else vouches for them; or `none`, for those that nothing
/// vouches for. A count of zero is left out.
pub type Vouched = BTreeMap<String, BTreeMap<String, u64>>;

/// What is known of the installed packages of each manager, by its name as a type of Package URL. One that found nothing is not there.
pub type Packages = BTreeMap<String, PackagesFound>;

/// What a comparison of a run with a commit and with the signatures of its packages answered. Kept beside the journal, whose line for the run is
/// never written again: a later comparison is another one of these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Verification {
    pub format_version: u32,
    /// The run's whole identifier, with the `over=` that fixes the files it started from: an answer is of these files.
    pub run: String,
    pub local_name: String,
    /// When it was answered, in RFC 3339.
    pub at: String,
    /// The version of the binary that answered.
    pub by: String,
    /// Whether no registry was asked: a package can be without proof for that alone.
    pub offline: bool,
    /// Why none was: `requested`, `policy` for the policy's `verifyNetwork`, or `not-approved` when that one is `ask`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_because: Option<String>,
    /// The commit it was compared with; absent when there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Whether that is the commit the run started from. An answer about another says nothing of what the run was.
    #[serde(default)]
    pub own_commit: bool,
    pub result: VerifyResult,
    /// Why there is no answer; only with [`VerifyResult::None`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    /// The answer in a sentence. It can hold names the project chose: show it as data. Empty with no answer.
    #[serde(default)]
    pub summary: String,
    /// Why the run is not verified.
    #[serde(default)]
    pub reasons: Vec<VerifyReason>,
    /// What vouches for the packages as they ran, and for how many.
    #[serde(default)]
    pub vouched: Vouched,
    /// How many packages of each manager have a step and are not named by a lockfile that the run had as the commit has it. It says nothing
    /// against them. A manager with none is left out.
    #[serde(default)]
    pub outside_lockfile: BTreeMap<String, u64>,
    /// How many files nothing vouches for, that leave a run verified and that the summary names.
    #[serde(default)]
    pub excepted: u64,
    /// How many test files of the spec ran beside the project, below [`TESTS`](crate::spec::TESTS). They are part of no
    /// result; left out when there are none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub test_files: u64,
}

/// Whether a count is left out of a document.
fn is_zero(count: &u64) -> bool {
    *count == 0
}

impl Verification {
    /// The one of `all`, the answers about one run with the newest first, that stands for the run. Only one about the run's own commit does, and
    /// what a run started from does not change. So the newest that `differs` stands before all others: one with the network off can be
    /// `verified` by a lockfile where a registry that was asked signed something else. Then the newest that is `verified` and asked, then
    /// the newest `verified`, then the newest that could not tell, and last the newest with no answer. A run nobody compared with its own
    /// commit has none.
    pub fn standing(all: &[Verification]) -> Option<&Verification> {
        let own = || {
            let is_own = |one: &&Verification| one.own_commit || one.result == VerifyResult::None;
            all.iter().filter(is_own)
        };
        let differs = |one: &&Verification| one.result == VerifyResult::Differs;
        let verified = |one: &&Verification| one.result == VerifyResult::Verified;
        let compared = |one: &&Verification| one.result != VerifyResult::None;
        own()
            .find(differs)
            .or_else(|| own().find(|one| verified(one) && !one.offline))
            .or_else(|| own().find(verified))
            .or_else(|| own().find(compared))
            .or_else(|| own().next())
    }
}

/// The answer in a word. A reader takes one it does not know for no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum VerifyResult {
    Verified,
    Differs,
    Unconfirmed,
    /// The run cannot be compared.
    #[serde(other)]
    None,
}

/// One reason a run is not verified.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyReason {
    /// Its name, as `verify` prints it. A later version can have others.
    pub why: String,
    /// The package manager whose packages were counted; absent for a reason that is of none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager: Option<String>,
    pub count: u64,
    /// The folders and files at the project's root that hold what was counted, ten at most.
    #[serde(rename = "in", default, skip_serializing_if = "Vec::is_empty")]
    pub at: Vec<VerifyPlace>,
}

/// A path at the project's root, and how much of what was counted is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyPlace {
    pub path: String,
    pub count: u64,
}

/// What the status shows of a [`Verification`]: nothing the project wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct VerificationBrief {
    pub result: VerifyResult,
    /// When it was answered, in RFC 3339.
    pub at: String,
    /// Whether no registry was asked.
    pub offline: bool,
    /// The commit it was compared with; absent when there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// As [`Verification::vouched`], but for a name or a word that is not [short](is_short_word), and for managers past [`MAX_MANAGERS`]
    /// and words past the eighth.
    /// Empty when there is no answer.
    #[serde(default)]
    pub vouched: Vouched,
    /// As [`Verification::outside_lockfile`], within the same bounds.
    #[serde(default)]
    pub outside_lockfile: BTreeMap<String, u64>,
    /// As [`Verification::test_files`]. Left out when there are none, and when there is no answer.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub test_files: u64,
}

impl From<&Verification> for VerificationBrief {
    fn from(one: &Verification) -> VerificationBrief {
        let counts = |counts: &BTreeMap<String, u64>| {
            let ours = counts.iter().filter(|(word, _)| is_short_word(word));
            let ours = ours.map(|(word, count)| (word.clone(), *count));
            ours.take(MAX_WORDS).collect()
        };
        // The words of a later version can have another meaning, and its answer is none here.
        let is_answer = one.result != VerifyResult::None;
        let known = one.vouched.iter();
        let known = known.filter(|(name, _)| is_answer && is_short_word(name));
        let known = known.map(|(name, words)| (name.clone(), counts(words)));
        let outside = one.outside_lockfile.iter();
        let outside = outside.filter(|(name, _)| is_answer && is_short_word(name));
        let outside = outside.map(|(name, count)| (name.clone(), *count));
        VerificationBrief {
            outside_lockfile: outside.take(MAX_MANAGERS).collect(),
            vouched: known.take(MAX_MANAGERS).collect(),
            result: one.result,
            at: one.at.clone(),
            offline: one.offline,
            commit: one.commit.clone(),
            test_files: if is_answer { one.test_files } else { 0 },
        }
    }
}

/// The entrance a run came through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Entry {
    /// The `run` command.
    Cli,
    /// The `sandbox_run` tool.
    Mcp,
}

/// Why a run's identifier names no project. The identifier is then `ref:unknown:explosive-sandbox:<case>`; versions
/// up to 0.2.0 wrote `ref:folder:<case>`, which can equal a real folder's name: read this field, never the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Unnamed {
    /// The spec has no project, only inline files.
    InlineFiles,
    /// The project has no `origin` remote and no manifest name the scheme accepts.
    UnnamedProject,
    /// The spec could not be read.
    UnreadableSpec,
}

impl Unnamed {
    /// The wire name, which is also the name in the identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Unnamed::InlineFiles => "inline-files",
            Unnamed::UnnamedProject => "unnamed-project",
            Unnamed::UnreadableSpec => "unreadable-spec",
        }
    }
}

/// A record in the `ref:` scheme's envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "EnvelopeOf{T}")]
pub struct Envelope<T> {
    /// The run's `ref:` identifier; its `when=` is the run's start.
    #[schemars(length(max = MAX_ID_BYTES))]
    pub id: String,
    /// The members of each qualifier of `id` whose value is a digest; absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sets: Option<BTreeMap<String, Vec<String>>>,
    /// What this binary records about the run.
    pub data: T,
}

impl<T: Serialize> Envelope<T> {
    /// The envelope as one line of JSON, without its newline. Errors with the scheme's reason when it
    /// would refuse the envelope, so such a record is never stored.
    pub fn to_line(&self) -> Result<String, String> {
        let value = serde_json::to_value(self).map_err(|e| e.to_string())?;
        let checked = ref_id::validate_envelope(&self.id, &value).map_err(|e| format!("{e:?}"))?;
        if !checked.admissible {
            return Err(checked.reason.unwrap_or_default());
        }
        serde_json::to_string(self).map_err(|e| e.to_string())
    }
}

/// An entry as it is on disk, whichever version wrote it: a reader takes from `data` only the fields it
/// needs. An entry read and passed on keeps every field.
pub type StoredEntry = Envelope<serde_json::Value>;

/// Drops `additionalProperties: false` everywhere in a schema: the entries embed the verdict and the
/// limits, whose own documents are closed, and a stored entry can hold a later version's fields.
pub fn open_schema(schema: &mut serde_json::Value) {
    match schema {
        serde_json::Value::Object(map) => {
            if map.get("additionalProperties") == Some(&serde_json::Value::Bool(false)) {
                map.remove("additionalProperties");
            }
            map.values_mut().for_each(open_schema);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(open_schema),
        _ => {}
    }
}

/// A run that holds a queue slot, in `queue/slot-<n>`, or waits for one, in
/// `queue/waiting/<localName>.json`. The file describes the run; only the slot's lock says it is held.
pub type QueueEntry = Envelope<QueueData>;

/// The data of a [`QueueEntry`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueueData {
    /// The version of this format. A new field or enum value keeps it: a reader ignores what it does
    /// not know.
    pub format_version: u32,
    /// The run's name inside the data directory.
    pub local_name: String,
    /// The process that runs or waits.
    pub pid: u32,
    /// When that process started, as the system gives it: compared for equality alone, it tells a process from a later one with its pid.
    /// Present when the process takes a signal as a request to end its run, and owns no other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_start: Option<String>,
    /// The entrance the run came through.
    pub entry: Entry,
    /// Why `id` names no project; absent when it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unnamed: Option<Unnamed>,
    /// The backend the run goes to.
    pub backend: BackendId,
    /// The memory the run reserves from the queue's budget, in MiB.
    #[serde(rename = "ceilingMiB")]
    pub ceiling_mib: u64,
    /// When the run got its slot, RFC 3339 in UTC; absent while it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_since: Option<String>,
    /// What the run waits for, as it last found out; absent once it holds a slot, and before it knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<WaitsFor>,
    /// How long the command may run, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// When the command started and its timeout began to count, RFC 3339 in UTC; absent while the run waits
    /// or is prepared, and when it could not be written in time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// What the caller says the run is for ([`RunSpec::description`]); absent when it says nothing, or the run asked that no text of it be kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The command, at most 8 KiB as JSON; absent when the run asked that no text of it be kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<String>>,
    /// True when `argv` is not the whole command; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv_cut: Option<bool>,
}

/// The most bytes a bounded command has as JSON, its brackets and escapes included.
pub const MAX_ARGV_BYTES: usize = 8 * 1024;

/// `argv` cut to [`MAX_ARGV_BYTES`] as JSON, and whether anything is missing: the items from the first while
/// they fit, then the start of the one that does not, up to a character and unless nothing of it fits. The
/// items after that one are left out.
pub fn bounded_argv<T: AsRef<str>>(argv: &[T]) -> (Vec<String>, bool) {
    let mut kept = Vec::new();
    let mut left = MAX_ARGV_BYTES - "[]".len();
    for item in argv {
        let item = item.as_ref();
        let around = if kept.is_empty() { 2 } else { 3 }; // Its quotes, and a comma before it.
        let Some(mut room) = left.checked_sub(around) else {
            return (kept, true);
        };
        let fits = |c: char| {
            let cost = json_bytes(c);
            let fits = cost <= room;
            room -= if fits { cost } else { 0 };
            fits
        };
        let end = item.len() - item.trim_start_matches(fits).len();
        if end < item.len() {
            if end > 0 {
                kept.push(item[..end].to_owned());
            }
            return (kept, true);
        }
        kept.push(item.to_owned());
        left = room;
    }
    (kept, false)
}

/// The bytes `c` takes inside a JSON string as `serde_json` writes it.
fn json_bytes(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\0'..='\u{1f}' => 6,
        _ => c.len_utf8(),
    }
}

impl QueueEntry {
    /// The entry of `run` while it waits to be carried out as `resolved`. It holds the command, bounded by
    /// [`bounded_argv`], unless the run is [`secure`](RunContext::secure).
    pub fn of_run(run: &RunContext, resolved: &ResolvedRun) -> QueueEntry {
        let mut entry = QueueEntry::waiting(run, resolved.backend, resolved.limits.memory_mib);
        entry.data.timeout_ms = Some(resolved.limits.timeout_ms);
        if !run.secure {
            let (argv, cut) = bounded_argv(&resolved.argv);
            entry.data.argv = Some(argv);
            entry.data.argv_cut = cut.then_some(true);
        }
        entry
    }

    /// The entry of a run that waits, with no command and no timeout.
    pub fn waiting(run: &RunContext, backend: BackendId, ceiling_mib: u64) -> QueueEntry {
        Envelope {
            id: run.id.clone(),
            sets: None,
            data: QueueData {
                format_version: FORMAT_VERSION,
                local_name: run.local_name.clone(),
                pid: std::process::id(),
                owner_start: run.owner_start.clone(),
                entry: run.entry,
                unnamed: run.unnamed,
                backend,
                ceiling_mib,
                held_since: None,
                waits_for: None,
                timeout_ms: None,
                started_at: None,
                description: run.description.clone(),
                argv: None,
                argv_cut: None,
            },
        }
    }
}

/// One run that ended, a line of `journal/runs.jsonl`.
pub type JournalEntry = Envelope<JournalData>;

/// The data of a [`JournalEntry`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct JournalData {
    /// The version of this format. A new field or enum value keeps it: a reader ignores what it does
    /// not know.
    pub format_version: u32,
    /// The run's name inside the data directory; it opens with the pid of the process that ran it.
    pub local_name: String,
    /// The entrance the run came through.
    pub entry: Entry,
    /// Why `id` names no project; absent when it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unnamed: Option<Unnamed>,
    /// When the verdict existed, RFC 3339 in UTC.
    pub ended_at: String,
    /// The backend; absent when the refusal came before one was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<BackendId>,
    /// What the caller says the run is for ([`RunSpec::description`]); absent when it says nothing, and with `omitted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The spec's command; absent when the spec could not be read or the entry has `omitted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<String>>,
    /// The spec's project path; absent when it has none or could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PathBuf>,
    /// The project's folder as it was copied for the run, a canonical path; absent with no project, for a run that had no working copy, and when an older version wrote this. `project` can be a
    /// link to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    /// The project's folder, a canonical path, when a person let this one run use it though the policy did not admit it. Who may ask about
    /// this run by that folder still may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_once: Option<PathBuf>,
    /// The limits the spec asked for, before the policy filled the rest; absent when it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
    /// How long the run's working copy took to make, in milliseconds, its hashing not counted; absent when the run
    /// ended before it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_ms: Option<u64>,
    /// The project's files as the run started from them; absent when the run ended before it had a working copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<FilesRead>,
    /// How the installed packages of each manager compare with the published ones, by its name; absent when there is none, or the files
    /// were not read whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packages: Option<Packages>,
    /// What the run did to the files; absent when no command ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<FilesChanged>,
    /// Whether Apple signed the `container` program that ran it; `false` for one with a valid signature that is not
    /// Apple's, as Homebrew's is. Absent when no `container` was started for it, and in entries written before this
    /// field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_signed_by_apple: Option<bool>,
    /// The image of a container run; absent for another backend, for a run that ended before it had a working copy, when the
    /// entry has `omitted`, and in entries written before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ImageUsed>,
    /// What the policy filled in where the spec left a choice; absent as [`image`](JournalData::image) is, but for the backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filled: Option<Filled>,
    /// `sha256:` and 64 hexadecimal digits of the spec as it was parsed, with the value of each environment variable
    /// empty; absent as [`filled`](JournalData::filled) is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_hash: Option<String>,
    /// The verdict the caller received. When the entry has `omitted`, its `stdout`, `stderr` and
    /// `changedFiles` are empty, and a refusal's reason and an `interruption` are a fixed sentence.
    pub verdict: Verdict,
    /// The sizes of what `--secure` left out of the entry; absent when the entry holds the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<Omitted>,
}

/// The image a container run was started from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImageUsed {
    /// The name as it was resolved, by the spec or else the policy's default.
    pub name: String,
    /// The digest `container` gave for that name both before and after the run; absent when it could not be asked, or the
    /// two answers differ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// What a run was given that its spec may have left to the policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Filled {
    pub network: NetworkProfile,
    pub limits: ResolvedLimits,
    /// The policy's masks, which were removed from the working copy.
    pub masks: Vec<String>,
}

/// The files a run started from. Their content is fixed by the `over` of the entry's `id`, the digest of the members
/// in `sets.over`. It covers the project's files, inline ones included, and not the project's own `.git`, which the
/// run could read too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FilesRead {
    /// The files and symlinks, those of the project's own `.git` not counted.
    pub count: u64,
    /// Their size in bytes.
    pub bytes: u64,
    /// How long it took to hash them, in milliseconds.
    pub hash_ms: u64,
    /// The SWHID of the project's folder, its own `.git` aside, the files of the spec included, its test files too. The same
    /// files give the same one, whatever is known of them; `over` changes too when the project gets a commit, or the cache of
    /// a package manager a package. Absent when they were not read whole, and when the entry has `omitted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    /// The hash of the project's own `.git`, a folder's or a file's SWHID; absent when there is none or it was not
    /// read whole, and, when the entry has `omitted`, when it is a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<String>,
    /// The value `over` would have, when the entry has `omitted`: the members are names of files, and are not kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// Why the members do not start from a commit; absent when they do, and when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_commit: Option<NoCommit>,
    /// Whether a member stands for a folder because the members in it did not fit; absent when none does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub coarse: bool,
    /// Why the files were not read whole; `over` is then `unknown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incomplete: Option<Incomplete>,
    /// How many of [`count`](FilesRead::count) are test files of the spec, below [`TESTS`](crate::spec::TESTS); left out
    /// when there are none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub test_files: u64,
}

/// Why a project's repository gives no commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NoCommit {
    /// The project is in no repository, or the run has no project.
    NoRepository,
    /// The name asked for, `HEAD` for a run, leads to no commit, or the commit has no such folder.
    NoSuchCommit,
    /// An object is missing, broken, over a bound, or in a format this does not read.
    Unreadable,
    /// The time ran out.
    OutOfTime,
    /// The repository names its objects by SHA-256, which this version does not read.
    Sha256Repository,
    /// The repository keeps its references in reftables, which this version does not read.
    ReftableRefs,
}

/// Why files were not read whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Incomplete {
    /// The time ran out, or the run was cancelled.
    OutOfTime,
    /// A folder is nested deeper than the walk goes.
    TooDeep,
    /// There are more entries, or longer paths, than are listed.
    TooMany,
    /// An entry cannot be read, or is no file, symlink or folder of the project's volume.
    Unreadable,
    /// The bytes of a file are made to collide with others under SHA-1.
    Collision,
}

/// The installed packages of a project that are of one manager, what is installed in a package apart. The reference is what that manager
/// keeps in the user's own cache, as its records there say it was published: the project's word is not taken for it, but the manager's is,
/// and a project can have led it astray before. Names, versions and paths are text of the project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackagesFound {
    /// Every file is that of the published package, with none missing and none more.
    pub intact: u64,
    /// Something differs: it is not the published package, whatever its name.
    pub altered: u64,
    /// There was no published package at hand to compare with. Nothing is known against it, nor for it.
    pub unconfirmed: u64,
    /// Those of any kind of which something does not agree about who they are.
    pub doubted: u64,
    /// What can be loaded as a package, or in the place of one, and is no package's folder, as a file beside the packages. There is nothing
    /// to compare one with.
    pub loose: u64,
    /// Links beside the packages that the lockfile has as links to a folder of the project that is a package of its own, as npm's
    /// workspaces are.
    pub linked: u64,
    /// The settings of the project by which the manager can have been given another archive than the published one, in short words of ours
    /// for each manager, as `proxy`, and never a value; absent when there is none. That there is none proves nothing: it can have been
    /// there when the manager ran.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<String>,
    /// How many folders that the manager leaves with its packages, and that a build does not need, were left out of what the run had, as the
    /// repository in a clone. The project still has them. Those that the policy's masks removed at the same places are counted too; absent when there is none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unneeded: u64,
    /// The altered ones, at most some 64 KiB with the next lists and those of the other managers; absent when the entry has `omitted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altered_list: Option<Vec<PackageAltered>>,
    /// The doubted ones; absent when the entry has `omitted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doubted_list: Option<Vec<PackageDoubted>>,
    /// The paths of the loose ones; absent when the entry has `omitted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loose_list: Option<Vec<String>>,
    /// The linked ones; absent when the entry has `omitted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_list: Option<Vec<PackageLinked>>,
    /// Whether packages are counted and not in the lists; absent when none is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// A link beside the packages to a folder of the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackageLinked {
    /// The link's path.
    pub path: String,
    /// Its target as it is written, from the folder the link is in.
    pub target: String,
}

/// An installed package that is not as it was published.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackageAltered {
    /// Its folder. The hash of what is there is in the member of that path.
    pub path: String,
    /// The name and version its manifest declares, which prove nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claims: Option<String>,
    /// The name and version it was compared with.
    pub published: String,
    /// The hash of the published archive.
    pub integrity: String,
    /// How many paths differ.
    pub count: u64,
    /// The first fifty of them, by path.
    pub differences: Vec<PackageDifference>,
}

/// A path at which a package differs from the published one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackageDifference {
    /// The path in the package.
    pub path: String,
    pub kind: PathDifference,
    /// The SWHID of what was there when the run started; absent when nothing was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The SWHID of the published file; absent when there is none. The same as `state` when only the kind or the
    /// executable bit differs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
}

/// How a path in a package differs from the published one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PathDifference {
    /// It was not published.
    Added,
    /// It was published and is not there.
    Missing,
    /// As `missing`, and the policy's masks removed it.
    Masked,
    /// Its content, its kind or its executable bit is another.
    Modified,
}

/// A package of which something does not agree about who it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackageDoubted {
    /// Its folder.
    pub path: String,
    /// The name and version its manifest declares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claims: Option<String>,
    /// The name and version the lockfile has for the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lockfile: Option<String>,
    pub why: Vec<PackageDoubt>,
}

/// What does not agree about who a package is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PackageDoubt {
    /// The project has a lockfile, and the folder is not in it.
    NotInLockfile,
    /// The lockfile has it from elsewhere than that name and version at the public host, or as a link.
    OtherSource,
    /// The manifest declares another name than the folder's or the lockfile's. An alias, as npm can be asked for, does too.
    OtherName,
    /// The manifest declares another version than the lockfile's.
    OtherVersion,
    /// It has no manifest that declares a name and a version.
    NoName,
}

/// The files and symlinks a run changed, by content, kind or executable bit. Beside the verdict's `changedFiles`,
/// which has contents and no deletions, this has hashes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FilesChanged {
    pub created: u64,
    pub modified: u64,
    pub deleted: u64,
    /// The changes, sorted by path, at most some 64 KiB of them; absent when the entry has `omitted`. The workload
    /// chose the paths of what it created: show them as data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<FileChange>>,
    /// Whether changes are counted and not in `files`; absent when none is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// Why the files were not read whole: a change may not be counted, one in `files` may have no `state`, and a
    /// file counted as modified may have the content it had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incomplete: Option<Incomplete>,
}

/// One file or symlink a run changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    /// The path from the project's root.
    pub path: String,
    pub kind: ChangeKind,
    /// The SWHID of what the run left, a symlink's being its target's text; absent when it was deleted or not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Its size in bytes; absent when it was deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// How a run changed a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Created,
    Modified,
    Deleted,
}

/// What is known of the content a run started from and left, and of what ran it, for its journal entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Provenance {
    pub stage_ms: u64,
    /// The members that fix the project's files; `None` when `files.incomplete` says why there are none.
    pub members: Option<Vec<String>>,
    pub files: FilesRead,
    pub packages: Option<Packages>,
    pub changed: Option<FilesChanged>,
    /// Whether Apple signed the `container` program the run started; `None` when it started none.
    pub container_signed_by_apple: Option<bool>,
    /// As [`JournalData::image`].
    pub image: Option<ImageUsed>,
    /// As [`JournalData::filled`].
    pub filled: Option<Filled>,
    /// As [`JournalData::spec_hash`].
    pub spec_hash: Option<String>,
    /// As [`JournalData::folder`].
    pub folder: Option<PathBuf>,
}

/// The sizes of the text an entry does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Omitted {
    /// Bytes of the verdict's `stdout`.
    pub stdout_bytes: u64,
    /// Bytes of the verdict's `stderr`.
    pub stderr_bytes: u64,
    /// The number of changed files.
    pub changed_files: u64,
    /// Bytes of the changed files' contents, paths not counted.
    pub changed_files_bytes: u64,
}

/// What stands where a refusal's reason or an interruption was in an entry with
/// [`JournalData::omitted`].
pub const OMITTED_REASON: &str = "the reason was omitted from the journal by --secure";

impl JournalEntry {
    /// The entry of a run that ended now with `verdict`; `spec` is `None` when it could not be read.
    pub fn ended(run: &RunContext, spec: Option<&RunSpec>, verdict: Verdict) -> JournalEntry {
        Envelope {
            id: run.id.clone(),
            sets: None,
            data: JournalData {
                format_version: FORMAT_VERSION,
                local_name: run.local_name.clone(),
                entry: run.entry,
                unnamed: run.unnamed,
                ended_at: Timestamp::now().rfc3339(),
                backend: verdict.backend,
                description: run.description.clone(),
                argv: spec.map(|s| s.argv.clone()),
                project: spec.and_then(|s| s.project.clone()),
                folder: None,
                allowed_once: run.allowed_once.clone(),
                limits: spec.map(|s| s.limits.clone()),
                stage_ms: None,
                files: None,
                packages: None,
                changed: None,
                container_signed_by_apple: None,
                image: None,
                filled: None,
                spec_hash: None,
                verdict,
                omitted: None,
            },
        }
    }

    /// [`JournalEntry::ended`] keeping no text the caller or the workload wrote: no `argv`, the
    /// verdict's `stdout`, `stderr` and `changedFiles` empty, a refusal keeping its `key` with
    /// [`OMITTED_REASON`] for its reason, that same sentence for an `interruption`, and their sizes in
    /// `omitted`. The project's path and the identifier stay. `verdict` is not changed.
    pub fn ended_without_text(
        run: &RunContext,
        spec: Option<&RunSpec>,
        verdict: &Verdict,
    ) -> JournalEntry {
        let size = |n: usize| n as u64;
        let omitted = Omitted {
            stdout_bytes: size(verdict.stdout.len()),
            stderr_bytes: size(verdict.stderr.len()),
            changed_files: size(verdict.changed_files.len()),
            changed_files_bytes: verdict
                .changed_files
                .iter()
                .filter_map(|f| f.content.as_ref())
                .map(|c| size(c.len()))
                .sum(),
        };
        // Every field is named, so a field added to the verdict has to be judged here.
        let bare = Verdict {
            verdict: verdict.verdict,
            exit_code: verdict.exit_code,
            signal: verdict.signal,
            peak_mib: verdict.peak_mib,
            disk_peak_mib: verdict.disk_peak_mib,
            duration_ms: verdict.duration_ms,
            queued_ms: verdict.queued_ms,
            stdout: String::new(),
            stderr: String::new(),
            truncated: verdict.truncated,
            cut: verdict.cut.clone(),
            changed_files: Vec::new(),
            refusal: verdict.refusal.as_ref().map(|r| Refusal {
                key: r.key.clone(),
                reason: OMITTED_REASON.to_owned(),
            }),
            interruption: verdict
                .interruption
                .as_ref()
                .map(|_| OMITTED_REASON.to_owned()),
            backend: verdict.backend,
            enforced: verdict.enforced,
        };
        let mut entry = JournalEntry::ended(run, spec, bare);
        entry.data.argv = None;
        entry.data.description = None;
        entry.data.omitted = Some(omitted);
        entry
    }

    /// The entry with `provenance`: the digest of the members as `over` in the identifier, and the members in `sets`. An
    /// entry with `omitted` gets the digest in its data and no name of a file, and none of `image`, `filled` and `specHash`. The identifier still opens as the queue
    /// entry's, and covers it in the scheme's sense.
    pub fn with_provenance(mut self, provenance: Provenance) -> JournalEntry {
        let Provenance {
            stage_ms,
            members,
            mut files,
            mut packages,
            mut changed,
            container_signed_by_apple,
            image,
            filled,
            spec_hash,
            folder,
        } = provenance;
        let root = members.as_deref().and_then(|m| ref_id::digest(m).ok());
        if self.data.omitted.is_some() {
            files.root = root;
            // Of a clean checkout it is a name anyone can look up.
            files.tree = None;
            // The `.git` of a linked worktree is a file, and no hash of one file is kept.
            files.git = files.git.filter(|git| git.starts_with("swh:1:dir:"));
            if let Some(changed) = &mut changed {
                changed.files = None;
            }
            for packages in packages.iter_mut().flat_map(BTreeMap::values_mut) {
                packages.altered_list = None;
                packages.doubted_list = None;
                packages.loose_list = None;
                packages.linked_list = None;
                packages.cut = false;
            }
        } else if let (Some(root), Some(members)) = (root, members) {
            self.id.push_str(&format!(";over={root}"));
            self.sets = Some(BTreeMap::from([("over".to_owned(), members)]));
        } else {
            self.id.push_str(";over=unknown");
        }
        self.data.stage_ms = Some(stage_ms);
        self.data.folder = folder;
        self.data.container_signed_by_apple = container_signed_by_apple;
        // They are names the project or the user chose, and no declaration is made of such a run.
        if self.data.omitted.is_none() {
            self.data.image = image;
            self.data.filled = filled;
            self.data.spec_hash = spec_hash;
        }
        self.data.files = Some(files);
        self.data.packages = packages;
        self.data.changed = changed;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verdict::{
        Enforced, FilesystemEnforcement, NetworkEnforcement, Observations, RunOutcome, Strength,
        TreeEnforcement, VerdictKind,
    };

    #[test]
    fn a_character_is_counted_as_it_is_written() {
        for c in '\0'..=char::MAX {
            let written = serde_json::to_string(&c.to_string()).unwrap().len() - 2;
            assert_eq!(json_bytes(c), written, "{c:?}");
        }
    }

    /// Class: commands past the bound, in every way they get there. What is kept is as much as fits.
    #[test]
    fn a_bounded_command_is_the_start_of_the_command_as_far_as_it_fits() {
        let size = |argv: &[String]| serde_json::to_vec(argv).unwrap().len();
        let huge = |unit: &str| vec!["sh".to_owned(), "-c".to_owned(), unit.repeat(1 << 20)];
        for (what, argv, spare) in [
            ("one huge item", huge("a"), 0),
            ("control characters", huge("\u{1}"), 5),
            ("quotes and newlines", huge("\"\n"), 1),
            ("two-byte characters", huge("é"), 1),
            ("four-byte characters", huge("𝄞"), 3),
            ("countless items", vec!["ab".to_owned(); 100_000], 4),
            ("countless empty items", vec![String::new(); 100_000], 2),
        ] {
            let (kept, cut) = bounded_argv(&argv);
            assert!(cut, "{what}");
            let size = size(&kept);
            assert!(size <= MAX_ARGV_BYTES, "{what}: {size}");
            assert!(size + spare >= MAX_ARGV_BYTES, "{what}: {size}");
            let last = kept.len() - 1;
            assert_eq!(kept[..last], argv[..last], "{what}");
            assert!(!kept[last].is_empty() || argv[last].is_empty(), "{what}");
            assert!(argv[last].starts_with(&kept[last]), "{what}");
            let (again, cut) = bounded_argv(&kept);
            assert_eq!((again, cut), (kept, false), "{what}");
        }
    }

    #[test]
    fn a_command_that_just_fits_is_whole_and_one_byte_more_is_not() {
        let fits = vec!["a".repeat(MAX_ARGV_BYTES - 9), "bc".to_owned()];
        assert_eq!(bounded_argv(&fits), (fits.clone(), false));
        let mut over = fits.clone();
        over[1].push('d');
        assert_eq!(bounded_argv(&over), (fits, true));
        // An item nothing of which fits is not shown as an empty one.
        let full = vec!["a".repeat(MAX_ARGV_BYTES - 7), "bc".to_owned()];
        assert_eq!(bounded_argv(&full), (full[..1].to_vec(), true));
        assert_eq!(bounded_argv::<&str>(&[]), (Vec::new(), false));
    }

    fn resolved(argv: Vec<String>) -> ResolvedRun {
        let policy = crate::policy::Policy::default();
        let spec = serde_json::json!({"argv": argv, "files": {"a": "b"}});
        crate::policy::resolve(&serde_json::from_value(spec).unwrap(), &policy).unwrap()
    }

    /// A reader counts a slot over 64 KiB as the whole budget.
    #[test]
    fn an_entry_with_the_longest_command_and_identifier_stays_far_below_what_a_reader_takes() {
        let mut run = RunContext::mint(Entry::Cli, None, false);
        let resolved = resolved(vec!["\u{1}\"é".repeat(100_000); 3]);
        let plain = QueueEntry::of_run(&run, &resolved);
        assert_eq!(plain.data.argv_cut, Some(true));
        assert!(plain.to_line().unwrap().len() < 10 * 1024);
        run.id = "i".repeat(MAX_ID_BYTES);
        let line = serde_json::to_string(&QueueEntry::of_run(&run, &resolved)).unwrap();
        assert!(line.len() < 16 * 1024, "{}", line.len());
    }

    #[test]
    fn a_secure_run_has_no_command_in_its_entry_whoever_asked() {
        let spec = |secure: bool| -> RunSpec {
            serde_json::from_value(serde_json::json!({
                "argv": ["MARK"], "files": {"a": "b"}, "secure": secure
            }))
            .unwrap()
        };
        let resolved = resolved(vec!["MARK".into()]);
        for (asked, in_spec) in [(false, false), (true, false), (false, true), (true, true)] {
            let run = RunContext::mint(Entry::Cli, Some(&spec(in_spec)), asked);
            assert_eq!(run.secure, asked || in_spec);
            let entry = QueueEntry::of_run(&run, &resolved);
            assert_eq!(entry.data.argv.is_none(), run.secure);
            assert_eq!(entry.data.argv_cut, None);
            assert_eq!(entry.data.timeout_ms, Some(resolved.limits.timeout_ms));
            assert_eq!(entry.to_line().unwrap().contains("MARK"), !run.secure);
        }
        assert!(RunContext::mint(Entry::Cli, None, true).secure);
    }

    fn provenance(members: Option<Vec<String>>) -> Provenance {
        Provenance {
            stage_ms: 5,
            folder: None,
            files: FilesRead {
                count: 2,
                incomplete: members.is_none().then_some(Incomplete::OutOfTime),
                ..Default::default()
            },
            members,
            packages: None,
            changed: Some(FilesChanged {
                created: 1,
                files: Some(vec![FileChange {
                    path: "MARK-made".into(),
                    kind: ChangeKind::Created,
                    state: None,
                    size: Some(3),
                }]),
                ..Default::default()
            }),
            container_signed_by_apple: Some(false),
            image: Some(ImageUsed {
                name: "MARK-image".into(),
                digest: Some("MARK-digest".into()),
            }),
            filled: Some(Filled {
                network: NetworkProfile::Offline,
                limits: resolved(vec!["x".into()]).limits,
                masks: vec!["MARK-mask".into()],
            }),
            spec_hash: Some("MARK-hash".into()),
        }
    }

    /// The journal's identifier is the queue's with the content added, and the queue's covers it, whether or not the
    /// run has a project.
    #[test]
    fn an_entrys_identifier_gains_the_digest_of_its_members() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("package.json"), r#"{"name":"named"}"#).unwrap();
        let named = serde_json::json!({"argv": ["x"], "project": t.path()});
        let inline = serde_json::json!({"argv": ["x"], "files": {"a": "b"}});
        for (spec, subject) in [
            (named, ("folder", "named")),
            (inline, ("unknown", "explosive-sandbox:inline-files")),
        ] {
            let run = RunContext::mint(
                Entry::Cli,
                Some(&serde_json::from_value(spec).unwrap()),
                false,
            );
            assert_eq!(run.subject(), subject);
            let members = ["#MARK-a", "#MARK-b"]
                .map(|f| format!("ref:{}:{};state=none{f}", subject.0, subject.1))
                .to_vec();
            let refused = Verdict::refused(Refusal::unkeyed("x"), None, None);
            let ended = |provenance: Provenance| {
                JournalEntry::ended(&run, None, refused.clone()).with_provenance(provenance)
            };
            let entry = ended(provenance(Some(members.clone())));
            let root = ref_id::digest(&members).unwrap();
            assert_eq!(entry.id, format!("{};over={root}", run.id));
            assert_eq!(entry.sets.as_ref().unwrap()["over"], members);
            assert!(ref_id::covers(&run.id, &entry.id));
            entry.to_line().unwrap();

            let unread = ended(provenance(None));
            assert_eq!(unread.id, format!("{};over=unknown", run.id));
            assert_eq!(unread.sets, None);
            assert!(ref_id::covers(&run.id, &unread.id));
            unread.to_line().unwrap();

            let secure = JournalEntry::ended_without_text(&run, None, &refused)
                .with_provenance(provenance(Some(members)));
            assert_eq!((&secure.id, &secure.sets), (&run.id, &None));
            let line = secure.to_line().unwrap();
            assert!(!line.contains("MARK"), "{line}");
            assert_eq!(secure.data.files.unwrap().root, Some(root));
            assert_eq!(secure.data.changed.unwrap().created, 1);
            // Kept with `--secure` too: it is nothing the caller or the workload wrote.
            for line in [line, entry.to_line().unwrap()] {
                assert!(line.contains(r#""containerSignedByApple":false"#), "{line}");
            }
            let none = JournalEntry::ended(&run, None, refused.clone());
            let none = none.to_line().unwrap();
            assert!(!none.contains("containerSignedByApple"), "{none}");
        }
    }

    /// The image, what the policy filled in and the spec's hash are kept, but of a secure run.
    #[test]
    fn an_entry_gains_the_image_the_filled_and_the_spec_hash_unless_secure() {
        let run = RunContext::mint(Entry::Cli, None, false);
        let refused = Verdict::refused(Refusal::unkeyed("x"), None, None);
        let plain =
            JournalEntry::ended(&run, None, refused.clone()).with_provenance(provenance(None));
        let line = serde_json::to_value(&plain).unwrap();
        assert_eq!(
            line["data"]["image"],
            serde_json::json!({"name": "MARK-image", "digest": "MARK-digest"})
        );
        assert_eq!(line["data"]["filled"]["network"], "offline");
        assert_eq!(
            line["data"]["filled"]["masks"],
            serde_json::json!(["MARK-mask"])
        );
        assert!(line["data"]["filled"]["limits"]["memoryMiB"].is_u64());
        assert_eq!(line["data"]["specHash"], "MARK-hash");
        let secure = JournalEntry::ended_without_text(&run, None, &refused)
            .with_provenance(provenance(None));
        assert_eq!(secure.data.image, None);
        assert_eq!(secure.data.filled, None);
        assert_eq!(secure.data.spec_hash, None);
    }

    /// Class: the lists of a package manager, whichever it is and however many there are.
    #[test]
    fn a_secure_entry_has_no_list_of_any_package_manager() {
        let one = serde_json::json!({
            "intact": 1, "altered": 1, "unconfirmed": 0, "doubted": 1, "loose": 1, "linked": 1, "cut": true,
            "settings": ["proxy"], "unneeded": 2,
            "alteredList": [{"path": "MARK", "published": "MARK", "integrity": "", "count": 0, "differences": []}],
            "doubtedList": [{"path": "MARK", "why": ["no-name"]}],
            "looseList": ["MARK"],
            "linkedList": [{"path": "MARK", "target": "MARK"}],
        });
        let run = RunContext::mint(Entry::Cli, None, false);
        let refused = Verdict::refused(Refusal::unkeyed("x"), None, None);
        let with = || Provenance {
            packages: serde_json::from_value(serde_json::json!({"npm": one, "later": one}))
                .expect("a map by manager"),
            ..provenance(None)
        };
        let plain = JournalEntry::ended(&run, None, refused.clone()).with_provenance(with());
        let plain = serde_json::to_value(&plain.data).unwrap();
        assert_eq!(plain["packages"]["later"], one);
        let secure = JournalEntry::ended_without_text(&run, None, &refused).with_provenance(with());
        let line = secure.to_line().unwrap();
        assert!(!line.contains("MARK"), "{line}");
        let bare = serde_json::json!({
            "intact": 1, "altered": 1, "unconfirmed": 0, "doubted": 1, "loose": 1, "linked": 1, "settings": ["proxy"],
            "unneeded": 2,
        });
        let data = serde_json::to_value(&secure.data).unwrap();
        assert_eq!(
            data["packages"],
            serde_json::json!({"npm": bare, "later": bare})
        );
    }

    /// An interruption quotes what a tool of the host printed, so `--secure` replaces it as it does a
    /// refusal's reason; the kind and what was enforced stay.
    #[test]
    fn a_secure_entry_keeps_the_interrupted_kind_and_not_its_text() {
        let enforced = Enforced {
            memory: Strength::Hard,
            network: NetworkEnforcement::Blocked,
            filesystem: FilesystemEnforcement::Clone,
            pids: Strength::Hard,
            disk: Strength::Soft,
            tree: TreeEnforcement::Contained,
        };
        let verdict = Verdict::finished(
            &Observations {
                interruption: Some("reading the counters failed: MARK".into()),
                ..Default::default()
            },
            BackendId::AppleContainer,
            enforced,
            RunOutcome::default(),
        );
        let run = RunContext::mint(Entry::Cli, None, false);
        let kept = JournalEntry::ended_without_text(&run, None, &verdict);
        assert!(!kept.to_line().unwrap().contains("MARK"));
        assert_eq!(kept.data.verdict.verdict, VerdictKind::Interrupted);
        assert_eq!(
            kept.data.verdict.interruption.as_deref(),
            Some(OMITTED_REASON)
        );
        assert_eq!(kept.data.verdict.enforced, Some(enforced));
        let whole = JournalEntry::ended(&run, None, verdict.clone());
        assert_eq!(whole.data.verdict, verdict);
    }

    /// Class: an answer that hides a better one, or that is about something else.
    #[test]
    fn the_answer_that_stands_for_a_run_is_about_its_commit_and_proved() {
        use super::VerifyResult::{Differs, None as No, Unconfirmed, Verified};
        let one = |result, own_commit, at: usize| Verification {
            format_version: VERIFICATION_VERSION,
            run: String::new(),
            local_name: String::new(),
            at: at.to_string(),
            by: String::new(),
            offline: false,
            offline_because: None,
            commit: None,
            own_commit,
            result,
            refusal: None,
            summary: String::new(),
            reasons: Vec::new(),
            vouched: Vouched::new(),
            outside_lockfile: BTreeMap::new(),
            excepted: 0,
            test_files: 0,
        };
        // Newest first, with the place of the one that stands.
        for (all, stands) in [
            (vec![], None),
            (vec![(Verified, true)], Some(0)),
            // Another commit, whatever it says.
            (vec![(Differs, false), (Verified, true)], Some(1)),
            (vec![(Verified, false)], None),
            // Offline after one with the network.
            (
                vec![(Unconfirmed, true), (No, false), (Verified, true)],
                Some(2),
            ),
            (vec![(Unconfirmed, true), (Differs, true)], Some(1)),
            // Two that proved something.
            (vec![(Differs, true), (Verified, true)], Some(0)),
            (vec![(Verified, true), (Differs, true)], Some(1)),
            // None that did.
            (vec![(Unconfirmed, true), (No, false)], Some(0)),
            (vec![(No, false), (Unconfirmed, true)], Some(1)),
            (vec![(No, false)], Some(0)),
        ] {
            let all: Vec<_> = all
                .into_iter()
                .enumerate()
                .map(|(n, (r, own))| one(r, own, n))
                .collect();
            let got = Verification::standing(&all).map(|one| one.at.clone());
            assert_eq!(got, stands.map(|n: usize| n.to_string()), "{all:?}");
        }
        // Every order of four answers, by how much each says: what differs first, then what was verified with a registry asked.
        let kinds = [
            (Differs, true, false, 0),
            (Differs, true, true, 0),
            (Verified, true, false, 1),
            (Verified, true, true, 2),
            (Unconfirmed, true, true, 3),
            (No, false, true, 4),
            (Differs, false, false, 9),
            (Verified, false, false, 9),
        ];
        for order in 0..8usize.pow(4) {
            let picked = [0, 1, 2, 3].map(|n| kinds[order / 8usize.pow(n) % 8]);
            let all: Vec<_> = picked
                .iter()
                .enumerate()
                .map(|(n, (result, own, offline, _))| Verification {
                    offline: *offline,
                    ..one(*result, *own, n)
                })
                .collect();
            let ranked = picked.iter().enumerate().filter(|(_, kind)| kind.3 < 9);
            let want = ranked.min_by_key(|(n, kind)| (kind.3, *n));
            let want = want.map(|(n, _)| n.to_string());
            let got = Verification::standing(&all).map(|one| one.at.clone());
            assert_eq!(got, want, "{picked:?}");
        }
    }

    /// Class: a record of another version that is not read, or one that says nothing where something is not there.
    #[test]
    fn what_was_left_out_is_counted_and_absent_when_there_is_none() {
        let none = serde_json::to_value(PackagesFound::default()).unwrap();
        assert_eq!(none.get("unneeded"), None);
        // As an earlier version wrote it.
        let read: PackagesFound = serde_json::from_value(none).unwrap();
        assert_eq!(read.unneeded, 0);
        let two = PackagesFound {
            unneeded: 2,
            ..PackagesFound::default()
        };
        let json = serde_json::to_value(&two).unwrap();
        assert_eq!(json["unneeded"], 2);
        assert_eq!(serde_json::from_value::<PackagesFound>(json).unwrap(), two);
        let schema = serde_json::to_value(schemars::schema_for!(PackagesFound)).unwrap();
        assert_eq!(schema["properties"]["unneeded"]["type"], "integer");
        let required = schema["required"].as_array().unwrap();
        assert!(!required.contains(&"unneeded".into()), "{required:?}");
    }

    /// The count of test files is in the documents only when there are some, and the status has it only with an answer.
    #[test]
    fn the_count_of_test_files_is_left_out_when_there_are_none() {
        let none = FilesRead::default();
        assert!(!serde_json::to_string(&none).unwrap().contains("testFiles"));
        let one = FilesRead {
            test_files: 1,
            ..Default::default()
        };
        let json = serde_json::to_value(&one).unwrap();
        assert_eq!(json["testFiles"], 1);
        assert_eq!(serde_json::from_value::<FilesRead>(json).unwrap(), one);

        let answer = serde_json::json!({
            "formatVersion": VERIFICATION_VERSION, "run": "r", "localName": "l", "at": "t", "by": "v",
            "offline": false, "result": "verified",
        });
        let mut kept: Verification = serde_json::from_value(answer).unwrap();
        assert_eq!(kept.test_files, 0);
        for document in [
            serde_json::to_string(&kept).unwrap(),
            serde_json::to_string(&VerificationBrief::from(&kept)).unwrap(),
        ] {
            assert!(!document.contains("testFiles"), "{document}");
        }
        kept.test_files = 2;
        let brief = serde_json::to_value(VerificationBrief::from(&kept)).unwrap();
        assert_eq!(brief["testFiles"], 2);
        assert_eq!(serde_json::to_value(&kept).unwrap()["testFiles"], 2);
        kept.result = VerifyResult::None;
        assert_eq!(VerificationBrief::from(&kept).test_files, 0);
    }
}
