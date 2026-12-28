// SPDX-License-Identifier: Apache-2.0
//! The status document: who holds a queue slot, who waits and the last runs that ended, as a view over
//! the queue and the journal computed when asked and never stored.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::admission::{Claim, Machine, Pressure, Rule, Usage, WaitsFor};
use crate::context::{Timestamp, UNNAMED_PREFIX};
use crate::data;
use crate::journal;
use crate::policy::{Policy, Refusal};
use crate::queue::{self, QueueError};
use crate::spec::BackendId;
use crate::state::{
    MAX_ID_BYTES, MAX_MANAGERS, MAX_WORDS, Omitted, StoredEntry, Verification, VerificationBrief,
    is_short_word,
};

/// The version of the document. It rises when a field is removed or changes meaning; a new field keeps
/// it, and a reader ignores what it does not know.
pub const FORMAT_VERSION: u32 = 1;

/// How many ended runs the document has when the caller does not say.
pub const DEFAULT_RECENT: usize = 20;

/// The most ended runs a caller of the `status` command or of `sandbox_status` can ask for.
pub const MAX_RECENT: usize = 100;

/// The most ended runs [`read`] gives.
pub const MAX_READ: usize = 250;

/// The most bytes of JSON the view shows of an entry's `data`, and of its `sets`.
const MAX_DATA_BYTES: usize = 8 * 1024;

/// The longest string, in bytes, and the longest list an entry's `data` is cut to: the first pair always,
/// each next one only while the entry is over [`MAX_DATA_BYTES`].
const CUTS: [(usize, usize); 3] = [(1024, 32), (256, 16), (64, 8)];

/// The members of a verdict, of its refusal and of its `enforced` that are text and are shown. Text
/// anywhere else in a verdict, or in one of these when it is no plain string, could be the run's output in
/// the form of a later version.
const VERDICT_TEXT: [&str; 3] = ["verdict", "interruption", "backend"];
const REFUSAL_TEXT: [&str; 2] = ["key", "reason"];
const ENFORCED_TEXT: [&str; 6] = ["memory", "network", "filesystem", "pids", "disk", "tree"];

/// The members of `files` and of `changed` that are text and are shown.
const FILES_TEXT: [&str; 5] = ["tree", "git", "root", "noCommit", "incomplete"];

/// The queue and the last runs at one moment. The two are read one after the other: a run that is ending
/// can be in `holders` and `recent` at once, or for an instant in neither, as its slot is freed before its
/// journal line is written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The version of this format.
    pub format_version: u32,
    /// When the state was read, RFC 3339 in UTC.
    pub taken_at: String,
    /// The program that read it. Absent in a document of a version before 0.3.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<Program>,
    /// What the policy lets the queue admit, and how much of it is taken.
    pub budget: Budget,
    /// The machine's memory; absent when it cannot be read, and runs then go one at a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineStatus>,
    /// One per held slot, in slot order.
    pub holders: Vec<StatusEntry>,
    /// The runs that wait for a slot, in no meaningful order.
    pub waiters: Vec<StatusEntry>,
    /// The last runs that ended, newest first, without the text they produced, see [`StatusEntry::omitted`], and
    /// without the names of files: `sets` and the `files` of `data.changed` are left out, which `clipped` does not say.
    /// Nor does it say that `data.image`, `data.filled` and `data.specHash` are left out.
    pub recent: Vec<StatusEntry>,
}

/// How old a version is before it is said. The app looks for a new one only while it is open, and runs work without it.
pub const OLD_DAYS: u64 = 90;

/// A version of this program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Program {
    pub version: String,
    /// The day it was built, `2026-12-10`; absent for a build that is no release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built: Option<String>,
    /// Whole days since then, when that is [`OLD_DAYS`] or more: it is then time to look for a new version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_days: Option<u64>,
}

impl Program {
    /// This one, now.
    pub fn this() -> Program {
        Program::built_on(option_env!("EXPLOSIVE_SANDBOX_BUILT"), &Timestamp::now())
    }

    fn built_on(day: Option<&str>, now: &Timestamp) -> Program {
        let built = day.and_then(|day| Timestamp::parse(&format!("{day}T00:00:00Z")));
        let days = built.map(|built| now.millis_since(&built) / 86_400_000);
        Program {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            built: day.filter(|_| built.is_some()).map(str::to_owned),
            old_days: days.filter(|days| *days >= OLD_DAYS),
        }
    }

    /// What to tell a person of its age, if anything.
    pub fn old(&self) -> Option<String> {
        let days = self.old_days?;
        Some(format!(
            "this version, {}, is {days} days old: open the app to look for a new one",
            self.version
        ))
    }
}

/// The queue's admission budget and its use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    /// Total memory, in MiB, that concurrent runs may hold.
    #[serde(rename = "memoryBudgetMiB")]
    pub memory_budget_mib: u64,
    /// The most runs that can be at work at once: the policy's `maxConcurrent`, and no more than the machine's processors allow, or than
    /// four. Fewer enter while memory is short.
    pub max_concurrent: u32,
    /// Whether the policy gives no number of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automatic: bool,
    /// The memory the holders reserve, in MiB. A holder whose ceiling cannot be told counts as the
    /// whole budget, so with a holder that has no `envelope` this is a maximum, and it can be above
    /// `memoryBudgetMiB`. It counts every held slot, also those over a `maxConcurrent` lowered since, and not the 128 MiB that the budget
    /// also covers for each virtual machine.
    #[serde(rename = "heldMiB")]
    pub held_mib: u64,
}

/// The memory of the machine the queue is on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MachineStatus {
    #[serde(rename = "memoryMiB")]
    pub memory_mib: u64,
    /// What a new process could take, in MiB.
    #[serde(rename = "availableMiB")]
    pub available_mib: u64,
    /// How short of memory the system says that it is.
    pub pressure: Pressure,
    /// How many more runs that ask for no ceiling and no backend of their own would enter now.
    pub room_for: u32,
}

/// One run of the queue or the journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusEntry {
    /// The name in `envelope.id`. When `envelope.data.unnamed` is present the run has no project name,
    /// and this is only the case it is. Absent when there is no `id` or it cannot be parsed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Milliseconds from the run's start, the `when` of `envelope.id`, to `takenAt`: for a run that
    /// ended, how long ago it started, not how long it took. Absent when there is no `id`, or no moment can be
    /// read from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    /// The entry on disk; absent for a slot that is held but whose content cannot be read, and for an
    /// entry whose `id` is over 4096 bytes. `data` is in
    /// the format of the `queue-entry` document for a holder or a waiter and of `journal-entry` for a
    /// run that ended, possibly at a later version, so it can hold fields and names those do not list.
    /// Its text was written by the caller or the workload: show it as data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<StoredEntry>,
    /// The sizes of the text this view leaves out: `stdout`, `stderr` and `changedFiles` are empty in
    /// `envelope.data.verdict`, and the journal has them. Only on a run that ended, and absent when the
    /// journal never had the text; the sizes are then in `envelope.data.omitted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<Omitted>,
    /// Whether the entry is not whole for its size or for a form this version does not know: strings over
    /// 1024 bytes and lists over 32 items are cut, and shorter ones too while `data` is over 8 KiB, and
    /// `data` is null when that is not enough; text in a member of the verdict, of its refusal or of its
    /// `enforced` that is unknown here is removed, as is output in another form than `omitted` can count; `sets` over 8 KiB of a run in the queue, and an envelope with
    /// too long an `id`, are left out. The stored entry has it all.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clipped: bool,
    /// The answer kept that stands for the run ([`Verification::standing`]), to whether what ran is its commit's and its packages the published ones; absent when
    /// nobody asked that, it was rotated out, or the file of answers cannot be read. It says nothing
    /// of how the run ended. [`run_data::read`](crate::run_data::read) gives it whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<VerificationBrief>,
    /// What a run that holds a slot uses. Absent when it did not say so in the last ten seconds, as before its command starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// What a run that waits is waiting for. Absent until it knows, and for a run of an older version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<WaitsFor>,
}

/// The status of the data directory `data`, with at most `recent` runs that ended. Creates nothing in a
/// directory that has no queue and no journal.
///
/// The command of a run that holds a slot or waits is left out, or is its first 512 bytes for a [`Reader::Person`], and `clipped` does not say so:
/// [`run_data::read`](crate::run_data::read) gives it for one run.
///
/// Refuses when `recent` is over [`MAX_READ`], when the data directory, the queue or the journal is one another user can change, when the
/// policy is missing or invalid, when a file cannot be read, or when another process holds the journal
/// for over [`journal::LOCK_WAIT`].
pub fn read(data: &Path, recent: usize) -> Result<Status, Refusal> {
    read_on(data, recent, || None)
}

/// [`read`] with what `machine` says of the machine, and without it when that is `None`: runs are then said to go one at a time. It is asked
/// after the queue and what the runs use are read, as an admission does, so that no memory is shown as free twice.
pub fn read_on(
    data: &Path,
    recent: usize,
    machine: impl FnOnce() -> Option<Machine>,
) -> Result<Status, Refusal> {
    read_for(Reader::Any, data, recent, machine)
}

/// Who reads a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// A model, a script, or what is not known: it is told neither the command nor the description of a run that lives.
    Any,
    /// The person at a screen of ours: it has the start of that command, with the description beside it.
    Person,
}

/// [`read_on`] for `reader`.
pub fn read_for(
    reader: Reader,
    data: &Path,
    recent: usize,
    machine: impl FnOnce() -> Option<Machine>,
) -> Result<Status, Refusal> {
    check_recent(recent, MAX_READ)?;
    data::check_private(&data::canonical(data))?;
    let policy = Policy::load(&data::policy_path(data))?;
    // The queue first: a run recorded between the two reads is then shown twice, never missed.
    let queue_dir = data::queue_dir(data);
    let queue = queue::snapshot(&queue_dir).map_err(no_queue)?;
    let usage =
        |held: &Option<StoredEntry>| queue::usage(&queue_dir, held.as_ref()?, &Timestamp::now());
    let usage: Vec<Option<Usage>> = queue.holders.iter().map(usage).collect();
    let machine = machine();
    let last = journal::recent(data, recent).map_err(no_journal)?;
    let ids: Vec<&str> = last.iter().map(|e| e.id.as_str()).collect();
    // Beside what is asked: a file of answers that cannot be read hides no run.
    let verified = journal::verifications(data, &ids).unwrap_or_default();
    let taken_at = Timestamp::now();
    let with_answer = |entry: StoredEntry| {
        let all = verified.get(&entry.id);
        let brief = all.and_then(|all| Verification::standing(all));
        let brief = brief.map(VerificationBrief::from);
        StatusEntry {
            verification: brief,
            ..ended(entry, &taken_at)
        }
    };
    let budget_mib = policy.queue.memory_budget_mib;
    let held = queue.holders.iter().zip(&usage);
    let held: Vec<Claim> = held
        .map(|(entry, usage)| queue::claim(entry.as_ref(), usage.as_ref(), budget_mib))
        .collect();
    let ceilings = held.iter().map(|h| h.ceiling_mib);
    let held_mib = ceilings.fold(0, u64::saturating_add);
    let rule = Rule {
        budget_mib,
        max_concurrent: policy.queue.max_concurrent,
        machine,
    };
    let usual = Claim {
        ceiling_mib: policy.memory_mib.default,
        is_vm: policy.backends.default != BackendId::MacosNative,
        goes_alone: policy.backends.default == BackendId::MacosNative,
        host_mib: None,
    };
    let machine = machine.map(|m| MachineStatus {
        memory_mib: m.memory_mib,
        available_mib: m.available_mib,
        pressure: m.pressure,
        room_for: rule.room_for(&held, &usual),
    });
    Ok(Status {
        format_version: FORMAT_VERSION,
        taken_at: taken_at.rfc3339(),
        program: Some(Program::this()),
        budget: Budget {
            memory_budget_mib: budget_mib,
            max_concurrent: rule.most_at_once(),
            automatic: policy.queue.max_concurrent.is_none(),
            held_mib,
        },
        machine,
        holders: queue
            .holders
            .into_iter()
            .zip(usage)
            .map(|(entry, usage)| StatusEntry {
                usage,
                ..queued(entry, &taken_at, reader)
            })
            .collect(),
        waiters: queue
            .waiters
            .into_iter()
            .map(|e| queued(Some(e), &taken_at, reader))
            .collect(),
        recent: last.into_iter().map(with_answer).collect(),
    })
}

/// Refuses to give `recent` ended runs when that is more than `most`.
fn check_recent(recent: usize, most: usize) -> Result<(), Refusal> {
    if recent > most {
        return Err(Refusal::unkeyed(format!(
            "recent is {recent}; at most {most} ended runs can be asked for"
        )));
    }
    Ok(())
}

/// The refusal for a queue that cannot be read.
pub(crate) fn no_queue(e: QueueError) -> Refusal {
    Refusal::unkeyed(format!("cannot read the queue: {e}"))
}

/// The refusal for a journal that cannot be read.
pub(crate) fn no_journal(e: std::io::Error) -> Refusal {
    Refusal::unkeyed(format!("cannot read the journal: {e}"))
}

/// The most bytes of the command of a live run that is shown beside its description.
const MAX_LIVE_COMMAND: usize = 512;
const MAX_LIVE_ITEMS: usize = 32;

/// The view of a run that holds a slot or waits, for a person with the start of its command, for another without it and its description, which is never shown alone, and with what it waits for beside its entry; `None` is a slot that cannot be read.
pub(crate) fn queued(
    mut entry: Option<StoredEntry>,
    taken_at: &Timestamp,
    reader: Reader,
) -> StatusEntry {
    if let Some(data) = entry.as_mut().and_then(|e| e.data.as_object_mut()) {
        let argv = data.remove("argv");
        let was_cut = data.remove("argvCut").is_some_and(|cut| cut != false);
        if reader == Reader::Any {
            data.remove("description");
        } else if let Some(argv) = argv.as_ref().and_then(Value::as_array) {
            let mut left = MAX_LIVE_COMMAND;
            let mut shown = Vec::new();
            for item in argv.iter().filter_map(Value::as_str) {
                let kept = truncate(item, left);
                left -= kept.len();
                shown.push(kept);
                // More items would be cut as a list, and the entry said not to be whole.
                if kept.len() < item.len() || left == 0 || shown.len() == MAX_LIVE_ITEMS {
                    break;
                }
            }
            let whole = shown.iter().map(|item| item.len()).sum::<usize>()
                == argv
                    .iter()
                    .map(|item| item.as_str().map_or(1, str::len))
                    .sum::<usize>();
            let is_cut = was_cut || !whole || shown.len() < argv.len();
            data.insert("argv".into(), shown.into());
            if is_cut {
                data.insert("argvCut".into(), true.into());
            }
        }
    }
    let data = entry.as_mut().and_then(|e| e.data.as_object_mut());
    let waits_for = data.and_then(|d| d.remove("waitsFor"));
    StatusEntry {
        waits_for: waits_for.and_then(|w| serde_json::from_value(w).ok()),
        ..view(entry, taken_at)
    }
}

/// The view of a run that ended, with the sizes of what it printed in place of the text.
pub(crate) fn ended(mut entry: StoredEntry, taken_at: &Timestamp) -> StatusEntry {
    let (omitted, removed) = take_text(&mut entry.data);
    // The names of files are text of the project and of the workload, and the view is read by a model too.
    entry.sets = None;
    // These are for the journal alone, and their absence is not a cut.
    if let Some(data) = entry.data.as_object_mut() {
        for member in ["image", "filled", "specHash", "folder", "allowedOnce"] {
            data.remove(member);
        }
    }
    if let Some(changed) = entry.data.get_mut("changed").and_then(Value::as_object_mut) {
        changed.remove("files");
    }
    // What a later version adds to these may be a name too.
    let mut unknown = false;
    for (name, shown) in [("files", &FILES_TEXT[..]), ("changed", &FILES_TEXT[..])] {
        if let Some(map) = entry.data.get_mut(name).and_then(Value::as_object_mut) {
            unknown |= drop_unknown_text(map, shown);
        }
    }
    unknown |= entry.data.get_mut("packages").is_some_and(bare_packages);
    let shown = view(Some(entry), taken_at);
    StatusEntry {
        omitted,
        clipped: shown.clipped || removed || unknown,
        ..shown
    }
}

/// Leaves in `packages`, by the name of a manager, numbers, booleans and the first [`MAX_WORDS`] words of its `settings`, each under a
/// [short](is_short_word) name, for the first [`MAX_MANAGERS`], and says whether anything else than the lists was there. A name of any other form can be the project's.
fn bare_packages(packages: &mut Value) -> bool {
    let Some(managers) = packages.as_object_mut() else {
        return !std::mem::take(packages).is_null();
    };
    let mut unknown = false;
    let mut left = MAX_MANAGERS;
    managers.retain(|name, one| {
        let one = one
            .as_object_mut()
            .filter(|_| is_short_word(name) && left > 0);
        let Some(one) = one else {
            unknown = true;
            return false;
        };
        left -= 1;
        for list in ["alteredList", "doubtedList", "looseList", "linkedList"] {
            one.remove(list);
        }
        one.retain(|name, value| {
            let is_shown = match value {
                Value::Array(words) if name == "settings" => {
                    let all = words.len();
                    words.retain(|word| word.as_str().is_some_and(is_short_word));
                    words.truncate(MAX_WORDS);
                    unknown |= words.len() < all;
                    true
                }
                value => is_short_word(name) && (value.is_number() || value.is_boolean()),
            };
            unknown |= !is_shown;
            is_shown
        });
        true
    });
    unknown
}

/// The output of `status` and `sandbox_status` over this process's data directory, and whether it is a
/// document: a [`Status`] on `machine`, or [`refused`], which also answers a `recent` over [`MAX_RECENT`].
pub fn output(
    reader: Reader,
    recent: Option<usize>,
    machine: fn() -> Option<Machine>,
) -> (Value, bool) {
    let recent = recent.unwrap_or(DEFAULT_RECENT);
    let read_checked = |dir: PathBuf| {
        check_recent(recent, MAX_RECENT)?;
        read_for(reader, &dir, recent, machine)
    };
    match data::data_dir().and_then(read_checked) {
        Ok(status) => (
            serde_json::to_value(status).expect("a status is always JSON"),
            true,
        ),
        Err(refusal) => (refused(&refusal), false),
    }
}

/// What stands in place of the document when it cannot be read.
pub fn refused(refusal: &Refusal) -> Value {
    serde_json::json!({ "ok": false, "refusal": refusal })
}

/// `entry` with what its identifier says beside it, cut to a bounded size.
fn view(entry: Option<StoredEntry>, taken_at: &Timestamp) -> StatusEntry {
    let had_one = entry.is_some();
    let mut entry = entry.filter(|e| e.id.len() <= MAX_ID_BYTES);
    let mut clipped = had_one && entry.is_none();
    let (mut project, mut elapsed_ms) = (None, None);
    if let Some(e) = &mut entry {
        (project, elapsed_ms) = derived(&e.id, taken_at);
        clipped |= clip(&mut e.data);
        if json_len(&e.sets) > MAX_DATA_BYTES {
            e.sets = None;
            clipped = true;
        }
    }
    StatusEntry {
        project,
        elapsed_ms,
        envelope: entry,
        omitted: None,
        clipped,
        verification: None,
        usage: None,
        waits_for: None,
    }
}

/// The name in `id`, and the milliseconds from its `when` to `taken_at`, zero when the clock went back.
fn derived(id: &str, taken_at: &Timestamp) -> (Option<String>, Option<u64>) {
    let Some(parsed) = ref_id::parse(id).ok().filter(|p| p.status == "ok") else {
        return (None, None);
    };
    let elapsed = parsed
        .qualifiers
        .iter()
        .find(|q| q.key == "when")
        .and_then(|q| Timestamp::parse(&q.value))
        .map(|when| taken_at.millis_since(&when));
    let name = match parsed.locator.strip_prefix(UNNAMED_PREFIX) {
        Some(case) if parsed.r#type == "unknown" => case.to_owned(),
        _ => parsed.locator,
    };
    (Some(name), elapsed)
}

/// Empties the text a run produced in a journal entry's `data`, as `--secure` does, and returns its
/// sizes; `None` when there is no verdict, or the entry was stored without the text. The second value
/// says whether text under a name this version does not know was removed as well.
fn take_text(data: &mut Value) -> (Option<Omitted>, bool) {
    let stored_without = data.get("omitted").is_some_and(|o| !o.is_null());
    let Some(verdict) = data.get_mut("verdict") else {
        return (None, false);
    };
    let Some(members) = verdict.as_object_mut() else {
        let removed = holds_text(verdict);
        if removed {
            *verdict = Value::Null;
        }
        return (None, removed);
    };
    let size = |v: &Value| v.as_str().map_or(0, |s| s.len() as u64);
    let mut take = |name: &str, empty: Value| {
        members
            .get_mut(name)
            .map_or(Value::Null, |v| std::mem::replace(v, empty))
    };
    let known = |v: &Value, right: bool| v.is_null() || right;
    let stdout = take("stdout", Value::String(String::new()));
    let stderr = take("stderr", Value::String(String::new()));
    let files = take("changedFiles", Value::Array(Vec::new()));
    let counted = known(&stdout, stdout.is_string())
        && known(&stderr, stderr.is_string())
        && known(&files, files.is_array());
    let files = files.as_array().map_or(&[][..], Vec::as_slice);
    let counted = counted
        && files.iter().all(|f| {
            f.is_object()
                && f.get("content")
                    .is_none_or(|c| c.is_null() || c.is_string())
        });
    let omitted = Omitted {
        stdout_bytes: size(&stdout),
        stderr_bytes: size(&stderr),
        changed_files: files.len() as u64,
        changed_files_bytes: files
            .iter()
            .filter_map(|f| f.get("content"))
            .map(size)
            .sum(),
    };
    let mut nested = Vec::new();
    let mut unknown = false;
    for (name, shown) in [
        ("refusal", &REFUSAL_TEXT[..]),
        ("enforced", &ENFORCED_TEXT[..]),
    ] {
        if members.get(name).is_some_and(Value::is_object) {
            let mut value = members.remove(name).expect("it is there");
            unknown |= drop_unknown_text(value.as_object_mut().expect("it is one"), shown);
            nested.push((name.to_owned(), value));
        }
    }
    unknown |= drop_unknown_text(members, &VERDICT_TEXT);
    members.extend(nested);
    // An entry stored without its text has none to take: `data.omitted` does not count what is found.
    let odd =
        stored_without && omitted.stdout_bytes + omitted.stderr_bytes + omitted.changed_files > 0;
    (
        (!stored_without).then_some(omitted),
        unknown || odd || !counted,
    )
}

/// Removes the members of `map` that hold text, except the strings in `shown`, and says whether there was one.
fn drop_unknown_text(map: &mut serde_json::Map<String, Value>, shown: &[&str]) -> bool {
    let before = map.len();
    map.retain(|name, v| (v.is_string() && shown.contains(&name.as_str())) || !holds_text(v));
    map.len() < before
}

/// Whether a string that is not empty, or an object's key, is anywhere in `value`.
fn holds_text(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => items.iter().any(holds_text),
        Value::Object(map) => !map.is_empty(),
        _ => false,
    }
}

/// The length of `value` as JSON.
fn json_len(value: &impl Serialize) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX, |v| v.len())
}

/// Cuts `data` until it fits [`MAX_DATA_BYTES`], and says whether it cut anything. It names no field, so
/// what a later version adds is bounded too; what no cut makes fit, such as countless keys, becomes null.
fn clip(data: &mut Value) -> bool {
    let mut clipped = false;
    for (bytes, items) in CUTS {
        clipped |= cut(data, bytes, items);
        if json_len(data) <= MAX_DATA_BYTES {
            return clipped;
        }
    }
    *data = Value::Null;
    true
}

/// Cuts every string in `value` to `bytes` and every list to `items`, and says whether it cut one.
fn cut(value: &mut Value, bytes: usize, items: usize) -> bool {
    match value {
        Value::String(text) if text.len() > bytes => {
            text.truncate(truncate(text, bytes).len());
            true
        }
        Value::Array(list) => {
            let long = list.len() > items;
            list.truncate(items);
            list.iter_mut().fold(long, |c, v| cut(v, bytes, items) | c)
        }
        Value::Object(map) => map
            .values_mut()
            .fold(false, |c, v| cut(v, bytes, items) | c),
        _ => false,
    }
}

/// The start of `text` that is at most `bytes` long and ends at a character.
pub fn truncate(text: &str, bytes: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use serde_json::json;

    use super::*;
    use crate::context::RunContext;
    use crate::document::{Document, schema_errors, schema_of};
    use crate::queue::{Queue, Slot};
    use crate::spec::BackendId;
    use crate::state::{Entry, QueueEntry};

    const FIXTURES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/run-state"
    );

    fn data() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("data")).unwrap();
        let policy = serde_json::to_string(&Policy::default()).unwrap();
        std::fs::write(data::policy_path(&data), policy).unwrap();
        (t, data)
    }

    fn fixture(name: &str) -> Value {
        let text = std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// Writes the journal as another version of the binary could have: `lines`, oldest first.
    fn write_journal(data: &Path, lines: &[Value]) {
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(data.join("journal/runs.jsonl"), text).unwrap();
        std::fs::write(data.join("journal/journal.lock"), "").unwrap();
    }

    fn hold(data: &Path, ceiling_mib: u64) -> (Slot, QueueEntry) {
        let run = RunContext::mint(Entry::Cli, None, false);
        let entry = QueueEntry::waiting(&run, BackendId::AppleContainer, ceiling_mib);
        let queue = Queue::new(data::queue_dir(data), &Policy::default().queue, || None);
        (queue.acquire(&entry, None).unwrap().0, entry)
    }

    /// [`read`], checked against the printed schema.
    fn read_valid(data: &Path) -> Status {
        let status = read(data, 20).unwrap();
        let errors = schema_errors(
            &schema_of(Document::Status),
            &serde_json::to_value(&status).unwrap(),
        );
        assert!(errors.is_empty(), "{errors:?}");
        status
    }

    #[test]
    fn the_status_fixture_holds() {
        let committed = fixture("status.json");
        let errors = schema_errors(&schema_of(Document::Status), &committed);
        assert!(errors.is_empty(), "{errors:?}");
        let status: Status = serde_json::from_value(committed.clone()).unwrap();
        assert_eq!(serde_json::to_value(&status).unwrap(), committed);
        let taken_at = Timestamp::parse(&status.taken_at).unwrap();
        for e in status
            .holders
            .iter()
            .chain(&status.waiters)
            .chain(&status.recent)
        {
            let Some(envelope) = &e.envelope else {
                continue;
            };
            assert_eq!(
                derived(&envelope.id, &taken_at),
                (e.project.clone(), e.elapsed_ms)
            );
            assert!(e.project.is_some() && e.elapsed_ms.is_some());
        }
        let ended: Vec<_> = status
            .recent
            .iter()
            .map(|e| {
                e.envelope.as_ref().unwrap().data["endedAt"]
                    .as_str()
                    .unwrap()
            })
            .collect();
        assert!(ended.is_sorted_by(|a, b| a > b), "{ended:?}");
        // Every shape a reader has to draw is shown.
        assert!(status.holders.iter().any(|e| e.envelope.is_some()));
        assert!(status.holders.iter().any(|e| e.envelope.is_none()));
        assert!(!status.waiters.is_empty());
        assert!(status.recent.iter().any(|e| e.clipped));
        // Both ways text can be missing are shown.
        assert!(status.recent.iter().any(|e| e.omitted.is_some()));
        assert!(status.recent.iter().any(|e| e.omitted.is_none()));
    }

    #[test]
    fn a_holder_and_two_ended_runs_are_shown() {
        let (_t, data) = data();
        let (older, newer) = (fixture("journal-ok.json"), fixture("journal-oom.json"));
        write_journal(&data, &[older.clone(), newer.clone()]);
        let (_slot, held) = hold(&data, 512);
        let status = read_valid(&data);

        let [holder] = &status.holders[..] else {
            panic!("{:?}", status.holders)
        };
        let envelope = holder.envelope.as_ref().unwrap();
        assert_eq!(envelope.id, held.id);
        assert_eq!(holder.project.as_deref(), Some("unreadable-spec"));
        let taken_at = Timestamp::parse(&status.taken_at).unwrap();
        assert_eq!(holder.elapsed_ms, derived(&held.id, &taken_at).1);
        assert!(holder.elapsed_ms.unwrap() < 60_000);
        assert_eq!(holder.omitted, None);
        assert_eq!(
            status.budget,
            Budget {
                memory_budget_mib: 4096,
                max_concurrent: 1,
                automatic: true,
                held_mib: 512
            }
        );
        assert!(status.waiters.is_empty());

        let ids: Vec<_> = status
            .recent
            .iter()
            .map(|e| json!(e.envelope.as_ref().unwrap().id))
            .collect();
        assert_eq!(ids, [newer["id"].clone(), older["id"].clone()]);
        assert_eq!(status.recent[0].project.as_deref(), Some("handbook"));
        let verdict = &status.recent[0].envelope.as_ref().unwrap().data["verdict"];
        assert_eq!(verdict["enforced"], newer["data"]["verdict"]["enforced"]);
    }

    #[test]
    fn an_empty_data_directory_has_an_empty_status_and_one_never_set_up_is_refused() {
        let (t, data) = data();
        let status = read_valid(&data);
        assert!(status.holders.is_empty() && status.waiters.is_empty() && status.recent.is_empty());
        assert_eq!(status.budget.held_mib, 0);
        let e = read(&t.path().join("absent"), 20).unwrap_err();
        assert_eq!(e.key.as_deref(), Some("setup"));
    }

    #[test]
    fn a_slot_that_cannot_be_read_is_still_a_holder_and_counts_as_the_whole_budget() {
        let (_t, data) = data();
        let _slot = hold(&data, 10);
        std::fs::write(data.join("queue/slot-0"), "not an entry").unwrap();
        let status = read_valid(&data);
        assert_eq!(status.budget.held_mib, 4096);
        let most = json!({"id": "x", "data": {"ceilingMiB": u64::MAX}});
        for (slot, text) in [("slot-0", most.to_string()), ("slot-1", String::new())] {
            let path = data.join("queue").join(slot);
            std::fs::write(&path, text).unwrap();
        }
        let file = std::fs::File::open(data.join("queue/slot-1")).unwrap();
        file.lock().unwrap();
        assert_eq!(read_valid(&data).budget.held_mib, u64::MAX);
        drop(file);
        std::fs::write(data.join("queue/slot-0"), "not an entry").unwrap();
        let status = read_valid(&data);
        assert_eq!(status.holders.len(), 1);
        assert_eq!(serde_json::to_value(&status.holders[0]).unwrap(), json!({}));
    }

    #[test]
    fn a_runs_output_is_replaced_by_its_sizes() {
        let (_t, data) = data();
        let mut line = fixture("journal-ok.json");
        line["data"]["verdict"]["stdout"] = json!("sécret");
        line["data"]["verdict"]["stderr"] = json!("secret");
        line["data"]["verdict"]["changedFiles"] = json!([
            {"path": "secret-a", "content": "secret", "truncated": false},
            {"path": "b", "content": null, "truncated": true},
        ]);
        write_journal(&data, std::slice::from_ref(&line));
        let status = read_valid(&data);
        let omitted = Omitted {
            stdout_bytes: 7,
            stderr_bytes: 6,
            changed_files: 2,
            changed_files_bytes: 6,
        };
        assert_eq!(status.recent[0].omitted, Some(omitted));
        let shown = serde_json::to_string(&status).unwrap();
        assert!(!shown.contains("cret"), "{shown}");
        // Everything else of the entry is as stored.
        line["data"]["verdict"]["stdout"] = json!("");
        line["data"]["verdict"]["stderr"] = json!("");
        line["data"]["verdict"]["changedFiles"] = json!([]);
        assert_eq!(
            serde_json::to_value(&status.recent[0].envelope).unwrap(),
            line
        );
    }

    #[test]
    fn a_secure_entry_keeps_the_sizes_the_journal_has() {
        let (_t, data) = data();
        let line = fixture("journal-secure.json");
        write_journal(&data, std::slice::from_ref(&line));
        let status = read_valid(&data);
        assert_eq!(status.recent[0].omitted, None);
        assert_eq!(
            serde_json::to_value(&status.recent[0].envelope).unwrap(),
            line
        );
    }

    /// Class: a line this binary does not fully know. None is dropped and none makes the status fail.
    #[test]
    fn an_entry_of_a_later_version_or_an_odd_shape_is_still_shown() {
        let (_t, data) = data();
        let mut later = fixture("journal-oom.json");
        later["data"]["verdict"]["verdict"] = json!("a-later-kind");
        later["data"]["verdict"]["interruption"] = json!("the VM went away");
        for null in ["exitCode", "signal", "peakMiB", "diskPeakMiB"] {
            later["data"]["verdict"][null] = Value::Null;
        }
        let odd = [
            json!({"id": "not an identifier", "data": {}}),
            json!({"id": "ref:folder:x;state=none;when=yesterday", "data": 7}),
            json!({"id": "ref:folder:x;state=none", "data": {"verdict": "ok"}}),
            json!({"id": "", "data": {"verdict": {"stdout": 5, "changedFiles": "x"}, "omitted": null}}),
        ];
        write_journal(&data, &[&[later.clone()][..], &odd].concat());
        let status = read_valid(&data);
        assert_eq!(status.recent.len(), 5);
        // A null `omitted` is not a record of text that was never stored.
        assert!(status.recent[0].omitted.is_some());
        let shown = status.recent[4].envelope.as_ref().unwrap();
        assert_eq!(shown.data, later["data"]);
        assert!(status.recent[..4].iter().all(|e| e.elapsed_ms.is_none()));
        assert_eq!(status.recent[3].project, None);
    }

    #[test]
    fn a_waiting_run_is_shown() {
        let (_t, data) = data();
        let _slot = hold(&data, 512);
        let run = RunContext::mint(Entry::Mcp, None, false);
        let entry = QueueEntry::waiting(&run, BackendId::AppleContainer, 256);
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                let queue = Queue::new(data::queue_dir(&data), &Policy::default().queue, || None);
                let stopped = || stop.load(std::sync::atomic::Ordering::Relaxed);
                assert!(queue.acquire_unless(&entry, None, None, &stopped).is_err());
            });
            let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut status = read(&data, 20);
            while status.as_ref().is_ok_and(|s| s.waiters.is_empty())
                && std::time::Instant::now() < end
            {
                std::thread::sleep(std::time::Duration::from_millis(5));
                status = read(&data, 20);
            }
            // Before any assertion, so a failure does not leave the thread waiting.
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let status = status.unwrap();
            assert_eq!(status.holders.len(), 1);
            assert_eq!(status.waiters.len(), 1);
            let waiter = &status.waiters[0];
            assert_eq!(waiter.envelope.as_ref().unwrap().id, run.id);
            assert_eq!(waiter.project.as_deref(), Some("unreadable-spec"));
            assert!(waiter.elapsed_ms.is_some());
            assert_eq!(status.budget.held_mib, 512);
        });
    }

    /// The document serves readers that did not ask for the command of a live run; one of a later version,
    /// longer than any here, does not make the rest of the entry shorter either.
    #[test]
    fn the_command_of_a_live_run_is_left_out_and_clips_nothing() {
        let (_t, data) = data();
        let _slot = hold(&data, 512);
        let mut entry = fixture("queue-holder-started.json");
        entry["data"]["argv"] = json!(vec!["SECRET"; 3000]);
        entry["data"]["argvCut"] = json!(true);
        std::fs::write(data.join("queue/slot-0"), entry.to_string()).unwrap();
        let live = format!("r{}-0-20261210T140311123456789Z", std::process::id());
        entry["data"]["localName"] = json!(live);
        let waiting = data.join("queue/waiting").join(format!("{live}.json"));
        std::fs::write(&waiting, entry.to_string()).unwrap();
        // As the run that waits does.
        let lock = std::fs::File::open(&waiting).unwrap();
        lock.lock().unwrap();

        let status = read_valid(&data);
        assert_eq!((status.holders.len(), status.waiters.len()), (1, 1));
        assert_eq!(status.budget.held_mib, 512);
        for shown in status.holders.iter().chain(&status.waiters) {
            assert!(!shown.clipped);
            let data = &shown.envelope.as_ref().unwrap().data;
            assert!(data.get("argv").is_none() && data.get("argvCut").is_none());
            assert_eq!(data["timeoutMs"], 60000);
            assert_eq!(data["startedAt"], "2026-12-10T14:03:13.123456789Z");
        }
        assert!(!serde_json::to_string(&status).unwrap().contains("SECRET"));
    }

    /// Class: what a caller says of its run, shown with nothing of what it runs.
    #[test]
    fn a_description_of_a_live_run_never_stands_without_its_command() {
        let of = |argv: Value| {
            let data = json!({"description": "Runs the tests", "argv": argv});
            let entry = StoredEntry {
                id: "ref:unknown:x".into(),
                sets: None,
                data,
            };
            queued(Some(entry), &Timestamp::now(), Reader::Person)
                .envelope
                .unwrap()
                .data
        };
        let short = of(json!(["rm", "-rf", "x"]));
        assert_eq!(short["argv"], json!(["rm", "-rf", "x"]));
        assert_eq!(short.get("argvCut"), None);
        for long in [json!(["sh", "é".repeat(4000)]), json!(vec!["ab"; 3000])] {
            let long = of(long);
            assert_eq!(long["argvCut"], true);
            assert!(
                (40..2000).contains(&long["argv"].to_string().len()),
                "{long}"
            );
        }
        assert_eq!(of(json!(null)).get("argv"), None);
    }

    #[test]
    fn an_entry_0_2_0_wrote_is_shown_whole() {
        let (_t, data) = data();
        let _slot = hold(&data, 1);
        let entry = fixture("queue-holder.json");
        std::fs::write(data.join("queue/slot-0"), entry.to_string()).unwrap();
        let status = read_valid(&data);
        assert_eq!(status.budget.held_mib, 512);
        let shown = serde_json::to_value(&status.holders[0].envelope).unwrap();
        assert_eq!(shown, entry);
    }

    #[test]
    fn a_read_gives_250_ended_runs_at_most() {
        let (_t, data) = data();
        write_journal(&data, &vec![fixture("journal-ok.json"); 260]);
        assert_eq!(read(&data, 250).unwrap().recent.len(), 250);
        let refused = read(&data, 251).unwrap_err();
        assert_eq!(
            refused.reason,
            "recent is 251; at most 250 ended runs can be asked for"
        );
    }

    /// Class: output under a name this version does not know.
    /// Every member this version writes is shown: a new one that is text goes in the lists too.
    #[test]
    fn a_verdict_of_this_version_loses_nothing_but_its_output() {
        for name in ["journal-ok.json", "journal-refused-before-a-backend.json"] {
            let mut data = fixture(name)["data"].clone();
            let before = data.clone();
            let (_, removed) = take_text(&mut data);
            assert!(!removed, "{name}");
            for member in ["verdict", "refusal", "interruption", "backend", "enforced"] {
                assert_eq!(data["verdict"][member], before["verdict"][member], "{name}");
            }
        }
    }

    #[test]
    fn unknown_text_in_a_verdict_is_removed_and_the_entry_stays() {
        let (_t, data) = data();
        let mut named = fixture("journal-ok.json");
        named["data"]["verdict"]["outputTail"] = json!("SECRET");
        named["data"]["verdict"]["nested"] = json!([{"SECRET": 1}]);
        named["data"]["verdict"]["cores"] = json!(4);
        let mut refused = fixture("journal-refused-before-a-backend.json");
        refused["data"]["verdict"]["refusal"]["output"] = json!("SECRET");
        let mut odd = fixture("journal-ok.json");
        odd["data"]["verdict"]["stdout"] = json!(["SECRET"]);
        let mut secure = fixture("journal-secure.json");
        secure["data"]["verdict"]["stdout"] = json!("SECRET");
        let mut listed = fixture("journal-ok.json");
        listed["data"]["verdict"] = json!([{"stdout": "SECRET"}]);
        let mut entries = vec![refused, odd, secure, named, listed];
        let ok = || fixture("journal-ok.json");
        for (at, value) in [
            ("/data/verdict/backend", json!({"x": "SECRET"})),
            ("/data/verdict/enforced", json!(["SECRET"])),
            ("/data/verdict/enforced/memory", json!(["SECRET"])),
            ("/data/verdict/changedFiles", json!(["SECRET"])),
            (
                "/data/verdict/changedFiles",
                json!([{"path": "a", "content": {"x": "SECRET"}}]),
            ),
        ] {
            let mut entry = ok();
            *entry.pointer_mut(at).expect(at) = value;
            entries.insert(0, entry);
        }
        for (name, value) in [
            ("interruption", json!({"x": "SECRET"})),
            ("refusal", json!(["SECRET"])),
            ("refusal", json!({"key": null, "reason": {"x": "SECRET"}})),
        ] {
            let mut entry = ok();
            entry["data"]["verdict"][name] = value;
            entries.insert(0, entry);
        }
        let mut entry = ok();
        entry["data"]["verdict"]["enforced"]["output"] = json!("SECRET");
        entries.insert(0, entry);
        write_journal(&data, &entries);
        let status = read_valid(&data);
        assert!(!serde_json::to_string(&status).unwrap().contains("SECRET"));
        assert!(status.recent.iter().all(|e| e.clipped));
        assert_eq!(status.recent[0].omitted, None);
        let verdict = &status.recent[1].envelope.as_ref().unwrap().data["verdict"];
        assert_eq!(
            (&verdict["verdict"], &verdict["cores"]),
            (&json!("ok"), &json!(4))
        );
    }

    #[test]
    fn a_long_string_is_cut_at_a_character() {
        let (_t, data) = data();
        let mut line = fixture("journal-ok.json");
        line["data"]["argv"] = json!([format!("a{}", "é".repeat(2000))]);
        write_journal(&data, &[line, fixture("journal-ok.json")]);
        let status = read_valid(&data);
        assert!(!status.recent[0].clipped);
        assert!(status.recent[1].clipped);
        let shown = &status.recent[1].envelope.as_ref().unwrap().data;
        assert_eq!(shown["argv"][0], format!("a{}", "é".repeat(511)));
    }

    /// Class: a file's name, which the workload chooses, in a view a model reads.
    #[test]
    fn no_name_of_a_file_is_shown_and_the_counts_are() {
        let (_t, data) = data();
        let mut line = fixture("journal-ok.json");
        line["id"] = json!(format!("{};over=unknown", line["id"].as_str().unwrap()));
        line["sets"] = json!({"over": ["ref:folder:x;state=none#MARK"]});
        line["data"]["files"] = json!({"count": 7, "bytes": 1, "hashMs": 1});
        line["data"]["changed"] = json!({"created": 1, "modified": 0, "deleted": 0, "files": [
            {"path": "MARK", "kind": "created", "size": 1},
        ]});
        line["data"]["packages"] = json!({"npm": {"intact": 3, "altered": 1, "unconfirmed": 2, "doubted": 1, "loose": 1, "settings": ["proxy"],
            "looseList": ["MARK"],
            "alteredList": [{"path": "MARK", "published": "MARK", "integrity": "", "count": 0, "differences": []}],
            "doubtedList": [{"path": "MARK", "why": ["no-name"]}],
        }});
        let mut later = line.clone();
        later["data"]["files"]["largest"] = json!("MARK");
        later["data"]["packages"]["npm"]["settings"] = json!(["MARK"]);
        later["data"]["changed"]["renamed"] = json!([{"from": "MARK"}]);
        let mut unnamed = fixture("journal-refused-unnamed-project.json");
        let id = unnamed["id"].as_str().unwrap();
        unnamed["id"] = json!(id.replace("ref:folder:", "ref:unknown:explosive-sandbox:"));
        write_journal(&data, &[unnamed, later, line]);
        let status = read_valid(&data);
        assert!(!serde_json::to_string(&status).unwrap().contains("MARK"));
        let shown = &status.recent[0];
        assert!(!shown.clipped);
        let data = &shown.envelope.as_ref().unwrap().data;
        assert_eq!(
            data["packages"],
            json!({"npm": {"intact": 3, "altered": 1, "unconfirmed": 2, "doubted": 1, "loose": 1, "settings": ["proxy"]}})
        );
        assert_eq!(
            (&data["files"]["count"], &data["changed"]["created"]),
            (&json!(7), &json!(1))
        );
        assert!(status.recent[1].clipped);
        assert_eq!(status.recent[2].project.as_deref(), Some("unnamed-project"));
    }

    /// What a declaration needs is for the journal: the view has none of it, and does not say that it was cut.
    #[test]
    fn the_image_the_filled_and_the_spec_hash_are_not_shown() {
        let (_t, data) = data();
        let mut line = fixture("journal-ok.json");
        line["data"]["image"] = json!({"name": "MARK", "digest": "MARK"});
        line["data"]["filled"] =
            json!({"network": "offline", "limits": {}, "masks": ["MARK".repeat(1000)]});
        line["data"]["specHash"] = json!("MARK");
        write_journal(&data, &[line]);
        let status = read_valid(&data);
        assert!(!status.recent[0].clipped);
        let shown = &status.recent[0].envelope.as_ref().unwrap().data;
        for member in ["image", "filled", "specHash", "folder", "allowedOnce"] {
            assert_eq!(shown.get(member), None, "{member}");
        }
        assert!(!serde_json::to_string(&status).unwrap().contains("MARK"));
    }

    /// Class: text of the project below, or in the place of, the name of a package manager.
    #[test]
    fn what_is_shown_of_packages_is_counts_by_manager_and_plain_words() {
        let (_t, data) = data();
        let full = json!({
            "intact": 3, "altered": 1, "unconfirmed": 2, "doubted": 1, "loose": 1, "linked": 1, "cut": true,
            "settings": ["proxy", "strict-ssl"],
            "alteredList": [{"path": "MARK"}], "doubtedList": [{"path": "MARK"}], "looseList": ["MARK"],
            "linkedList": [{"path": "MARK", "target": "MARK"}],
        });
        let counts = json!({
            "intact": 3, "altered": 1, "unconfirmed": 2, "doubted": 1, "loose": 1, "linked": 1, "cut": true,
            "settings": ["proxy", "strict-ssl"],
        });
        let one = json!({"intact": 1});
        let many: serde_json::Map<_, _> =
            (0..100).map(|n| (format!("m{n}"), one.clone())).collect();
        let longest = "n".repeat(32);
        let words = |count| (0..count).map(|n| format!("w{n}")).collect::<Vec<_>>();
        let managers = |count| -> Value {
            let all = words(count).into_iter().map(|name| (name, one.clone()));
            all.collect::<serde_json::Map<_, _>>().into()
        };
        // What the entry has, what is shown of it, and whether that is told.
        let mut cases = vec![
            (
                json!({"npm": full, "later": full}),
                json!({"npm": counts, "later": counts}),
                false,
            ),
            (json!({longest.clone(): one}), json!({longest: one}), false),
            (
                json!({"npm": {"intact": 1, "x": "MARK"}}),
                json!({"npm": one}),
                true,
            ),
            (
                json!({"npm": {"intact": 1, "x": {"y": 1}}}),
                json!({"npm": one}),
                true,
            ),
            (
                json!({"npm": {"intact": 1, "x": [1]}}),
                json!({"npm": one}),
                true,
            ),
            (
                json!({"npm": {"intact": 1, "src/MARK": 1}}),
                json!({"npm": one}),
                true,
            ),
            (
                json!({"npm": {"intact": 1, "settings": "MARK"}}),
                json!({"npm": one}),
                true,
            ),
            (
                json!({"npm": {"settings": ["ca", "MARK", 1, "a b"]}}),
                json!({"npm": {"settings": ["ca"]}}),
                true,
            ),
            // Eight at most, by those that are words.
            (
                json!({"npm": {"settings": words(8)}}),
                json!({"npm": {"settings": words(8)}}),
                false,
            ),
            (
                json!({"npm": {"settings": words(9)}, "later": {"settings": words(20)}}),
                json!({"npm": {"settings": words(8)}, "later": {"settings": words(8)}}),
                true,
            ),
            (
                json!({"npm": {"settings": ([vec!["MARK".to_owned()], words(8)].concat())}}),
                json!({"npm": {"settings": words(8)}}),
                true,
            ),
            (managers(8), managers(8), false),
            (managers(9), managers(8), true),
            // The form without managers.
            (
                json!({"intact": 3, "altered": 1, "npmrc": ["proxy"]}),
                json!({}),
                true,
            ),
        ];
        for name in [
            "MARK",
            "",
            &"m".repeat(33),
            "npm;kind=intact",
            "a/MARK",
            "../x",
            "1a",
            "a b",
            "é",
        ] {
            cases.push((json!({name: one, "npm": one}), json!({"npm": one}), true));
        }
        for (has, shows, told) in cases {
            let mut line = fixture("journal-ok.json");
            line["data"]["packages"] = has.clone();
            write_journal(&data, &[line]);
            let shown = read_valid(&data).recent.remove(0);
            assert_eq!(shown.envelope.unwrap().data["packages"], shows, "{has}");
            assert_eq!(shown.clipped, told, "{has}");
        }
        for has in [json!("MARK"), json!(["MARK"]), json!(many)] {
            let mut line = fixture("journal-ok.json");
            line["data"]["packages"] = has.clone();
            write_journal(&data, &[line]);
            let shown = read_valid(&data).recent.remove(0);
            assert!(shown.clipped, "{has}");
            let shown = shown.envelope.unwrap().data["packages"].clone();
            assert!(!shown.to_string().contains("MARK"));
            assert!(shown.as_object().is_none_or(|all| all.len() <= 8));
        }
    }

    /// Class: an entry of any size, in any member, known or not.
    #[test]
    fn no_entry_makes_the_document_large() {
        let (_t, data) = data();
        let base = fixture("journal-refused-before-a-backend.json");
        let with = |change: &dyn Fn(&mut Value)| {
            let mut line = base.clone();
            change(&mut line);
            line
        };
        let lines = [
            with(&|l| l["data"]["argv"] = json!(vec!["\u{1}".repeat(2000); 100])),
            with(&|l| l["data"]["verdict"]["refusal"]["reason"] = json!("r".repeat(20_000))),
            with(&|l| l["data"]["verdict"]["interruption"] = json!("i".repeat(20_000))),
            with(&|l| l["data"]["later"] = json!({"deep": vec![vec!["x".repeat(2000); 40]; 40]})),
            with(&|l| {
                for i in 0..2000 {
                    l["data"][format!("key-{i}")] = json!(i);
                }
            }),
            with(&|l| {
                l["id"] = json!(format!("{};over=unknown", l["id"].as_str().unwrap()));
                l["sets"] = json!({"over": vec!["m".repeat(5000); 10]});
            }),
            with(&|l| l["id"] = json!(format!("ref:folder:{}", "n".repeat(20_000)))),
        ];
        write_journal(&data, &lines);
        let status = read_valid(&data);
        assert_eq!(status.recent.len(), lines.len());
        for entry in &status.recent {
            // The members of a run that ended are left out at any size.
            let members = entry
                .envelope
                .as_ref()
                .is_some_and(|e| e.id.contains(";over="));
            assert_eq!(entry.clipped, !members);
            let size = serde_json::to_vec(entry).unwrap().len();
            assert!(size < 2 * MAX_DATA_BYTES, "{size}");
        }
        let shown = |i: usize| status.recent[lines.len() - 1 - i].envelope.as_ref();
        // What is cut leaves the rest of the entry.
        assert_eq!(shown(0).unwrap().data["verdict"]["verdict"], "refused");
        assert!(
            !shown(0).unwrap().data["argv"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            shown(2).unwrap().data["verdict"]["interruption"],
            "i".repeat(1024)
        );
        assert_eq!(shown(4).unwrap().data, Value::Null);
        assert_eq!(shown(5).unwrap().sets, None);
        assert_eq!(shown(6), None);
    }

    #[test]
    fn a_directory_others_can_change_is_refused() {
        for (part, says) in [
            ("", "writable by group"),
            ("queue", "cannot read the queue"),
            ("journal", "cannot read the journal"),
        ] {
            let (_t, data) = data();
            let path = data.join(part);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o770)).unwrap();
            let e = read(&data, 20).unwrap_err();
            assert!(e.reason.contains(says), "{part}: {}", e.reason);
        }
    }

    /// The last answer kept for a run is beside it, with nothing the project wrote.
    #[test]
    fn the_last_answer_kept_for_a_run_is_shown_without_its_text() {
        use crate::context::RunContext;
        use crate::state::{Entry, JournalEntry, VERIFICATION_VERSION, VerifyResult};
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let root = tempfile::tempdir().unwrap();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let data = std::fs::canonicalize(root.path()).unwrap();
        let policy = serde_json::to_string(&Policy::default()).unwrap();
        std::fs::write(data.join("policy.json"), policy).unwrap();
        std::fs::set_permissions(
            data.join("policy.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let journal = data.join("journal");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&journal)
            .unwrap();
        let write = |name: &str, text: &str| {
            std::fs::write(journal.join(name), text).unwrap();
            let mode = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(journal.join(name), mode).unwrap();
        };
        let run = RunContext::mint(Entry::Cli, None, false);
        let ended = crate::verdict::Verdict::refused(Refusal::unkeyed("x"), None, None);
        let entry = JournalEntry::ended(&run, None, ended).to_line().unwrap();
        write("journal.lock", "");
        write("runs.jsonl", &format!("{entry}\n"));
        let shown = || read(&data, 5).unwrap().recent.remove(0);
        assert_eq!(shown().verification, None);
        let mut one = Verification {
            format_version: VERIFICATION_VERSION,
            run: shown().envelope.unwrap().id,
            local_name: run.local_name.clone(),
            at: "2026-12-23T00:00:00Z".into(),
            by: "0.0.0".into(),
            offline: true,
            offline_because: None,
            own_commit: true,
            commit: Some("c".into()),
            result: VerifyResult::Verified,
            refusal: None,
            summary: "MARK".into(),
            reasons: Vec::new(),
            vouched: serde_json::from_value(json!({
                "npm": {"signed": 1, "MARK": 2}, "MARK": {"signed": 1}, "a;MARK": {"none": 1}, "later": {"locked": 3},
            }))
            .unwrap(),
            outside_lockfile: [("npm", 1), ("MARK", 2), ("a;MARK", 3)]
                .map(|(name, count)| (name.to_owned(), count))
                .into(),
            excepted: 0,
            test_files: 3,
        };
        journal::record_verification(&data, &one).unwrap();
        one.result = VerifyResult::Differs;
        journal::record_verification(&data, &one).unwrap();
        one.run = "ref:folder:other".into();
        journal::record_verification(&data, &one).unwrap();
        let entry = shown();
        assert_eq!(
            entry.verification.as_ref().unwrap().result,
            VerifyResult::Differs
        );
        assert!(!serde_json::to_string(&entry).unwrap().contains("MARK"));
        assert_eq!(
            serde_json::to_value(&entry.verification.as_ref().unwrap().vouched).unwrap(),
            json!({"npm": {"signed": 1}, "later": {"locked": 3}})
        );
        let brief = serde_json::to_value(entry.verification.as_ref().unwrap()).unwrap();
        assert_eq!(brief["outsideLockfile"], json!({"npm": 1}));
        assert_eq!(brief["testFiles"], json!(3));
        let whole = crate::run_data::read(&data, &run.local_name)
            .unwrap()
            .unwrap();
        assert_eq!(whole.verification.unwrap().summary, "MARK");
        assert_eq!(whole.entry.verification, entry.verification);
        // A word of a later version is no answer, and never a good one.
        let path = journal.join("verifications.jsonl");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            text.replace(r#""differs""#, r#""attested""#)
                .replace(r#""verified""#, r#""attested""#),
        )
        .unwrap();
        assert_eq!(shown().verification.unwrap().result, VerifyResult::None);
        // Nor is a word of a later form taken in the sense it has here.
        let later = text.replace(r#""formatVersion":1"#, r#""formatVersion":2"#);
        assert_ne!(later, text);
        std::fs::write(&path, later).unwrap();
        let none = shown().verification.unwrap();
        assert_eq!((none.result, none.vouched.len()), (VerifyResult::None, 0));
        assert_eq!(none.outside_lockfile.len(), 0);
        assert_eq!(none.test_files, 0);
        // Answers that cannot be read hide no run.
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("/nowhere", &path).unwrap();
        assert_eq!(shown().verification, None);
    }

    /// The machine, the use of a holder and what a waiter waits for are beside their entries, and the reader makes no folder.
    #[test]
    fn the_machine_and_what_the_runs_use_are_shown() {
        let (_t, data) = data();
        let (slot, _) = hold(&data, 512);
        let machine = |available_mib| {
            move || {
                Some(Machine {
                    memory_mib: 24576,
                    available_mib,
                    pressure: Pressure::Normal,
                    processors: 12,
                })
            }
        };
        let read = |available_mib| {
            let status = read_on(&data, 0, machine(available_mib)).unwrap();
            let value = serde_json::to_value(&status).unwrap();
            let errors = schema_errors(&schema_of(Document::Status), &value);
            assert!(errors.is_empty(), "{errors:?}");
            value
        };
        let shown = read(20000);
        assert!(!data.join("usage").exists());
        assert_eq!(
            shown["budget"],
            json!({"memoryBudgetMiB": 4096, "maxConcurrent": 4, "automatic": true, "heldMiB": 512})
        );
        assert_eq!(
            shown["machine"],
            json!({"memoryMiB": 24576, "availableMiB": 20000, "pressure": "normal", "roomFor": 3})
        );
        assert!(shown["holders"][0].get("usage").is_none());
        // A tenth, one more, and the whole of the one at work, which has said nothing yet.
        assert_eq!(read(2458 + 640 + 639)["machine"]["roomFor"], 0);
        slot.uses(crate::backend::Used {
            memory: Some(3 << 20),
            host: 240 << 20,
        });
        // Said after the queue was read, and so not part of what is shown.
        let later = read_on(&data, 0, || {
            slot.uses(crate::backend::Used {
                memory: None,
                host: 600 << 20,
            });
            machine(2458 + 640 + 639)()
        });
        let shown = serde_json::to_value(later.unwrap()).unwrap();
        assert_eq!(shown["machine"]["roomFor"], 1);
        let usage = &shown["holders"][0]["usage"];
        assert_eq!(
            (&usage["memoryMiB"], &usage["hostMiB"]),
            (&json!(3), &json!(240))
        );

        // Native runs are the usual ones: one beside the container run, and none beside another of theirs.
        let mut policy = Policy::default();
        policy.backends.allowed.push(BackendId::MacosNative);
        policy.backends.default = BackendId::MacosNative;
        let text = serde_json::to_string(&policy).unwrap();
        std::fs::write(data::policy_path(&data), text).unwrap();
        assert_eq!(read(20000)["machine"]["roomFor"], 1);
        let mut native = fixture("queue-holder.json");
        native["data"]["backend"] = json!("macos-native");
        std::fs::write(data.join("queue/slot-0"), native.to_string()).unwrap();
        assert_eq!(read(20000)["machine"]["roomFor"], 0);

        let mut waiter = fixture("queue-waiter.json");
        for (word, want) in [("memory", json!("memory")), ("a later word", Value::Null)] {
            waiter["data"]["waitsFor"] = json!(word);
            let entry = serde_json::from_value(waiter.clone()).unwrap();
            let shown = queued(Some(entry), &Timestamp::now(), Reader::Any);
            assert!(
                shown
                    .envelope
                    .as_ref()
                    .unwrap()
                    .data
                    .get("waitsFor")
                    .is_none()
            );
            assert_eq!(serde_json::to_value(&shown).unwrap()["waitsFor"], want);
        }
    }

    #[test]
    fn a_number_in_the_policy_is_a_limit_and_never_more_than_four() {
        let (_t, data) = data();
        let mut policy = Policy::default();
        for (number, want) in [(1, 1), (9, 4)] {
            policy.queue.max_concurrent = Some(number);
            std::fs::write(
                data::policy_path(&data),
                serde_json::to_string(&policy).unwrap(),
            )
            .unwrap();
            let machine = Machine {
                memory_mib: 24576,
                available_mib: 20000,
                pressure: Pressure::Normal,
                processors: 12,
            };
            let budget = read_on(&data, 0, || Some(machine)).unwrap().budget;
            assert_eq!((budget.max_concurrent, budget.automatic), (want, false));
        }
    }

    #[test]
    fn a_version_says_its_age_from_ninety_days_on() {
        let now = Timestamp::parse("2026-12-10T12:00:00Z").unwrap();
        for (day, old_days) in [
            (Some("2026-12-10"), None),
            (Some("2026-09-12"), None),
            (Some("2026-09-11"), Some(90)),
            // A clock that was set back, and what is no day.
            (Some("2027-01-01"), None),
            (Some("yesterday"), None),
            (None, None),
        ] {
            let program = Program::built_on(day, &now);
            assert_eq!(program.old_days, old_days, "{day:?}");
            assert_eq!(
                program.built.is_some(),
                day.is_some_and(|d| d != "yesterday")
            );
            assert_eq!(program.old().is_some(), old_days.is_some());
        }
    }
}
