// SPDX-License-Identifier: Apache-2.0
//! The status document: who holds a queue slot, who waits and the last runs that ended, as a view over
//! the queue and the journal computed when asked and never stored.

use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::context::Timestamp;
use crate::data;
use crate::journal;
use crate::policy::{Policy, Refusal};
use crate::queue;
use crate::state::{Omitted, StoredEntry};

/// The version of the document. It rises when a field is removed or changes meaning; a new field keeps
/// it, and a reader ignores what it does not know.
pub const FORMAT_VERSION: u32 = 1;

/// The longest string the view shows of an entry's `data`, in bytes.
const MAX_TEXT_BYTES: usize = 1024;

/// The most items the view shows of a list in an entry's `data`.
const MAX_ITEMS: usize = 32;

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
    /// What the policy lets the queue admit, and how much of it is taken.
    pub budget: Budget,
    /// One per held slot, in slot order.
    pub holders: Vec<StatusEntry>,
    /// The runs that wait for a slot, in no meaningful order.
    pub waiters: Vec<StatusEntry>,
    /// The last runs that ended, newest first, without the text they produced: see
    /// [`StatusEntry::omitted`].
    pub recent: Vec<StatusEntry>,
}

/// The queue's admission budget and its use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    /// Total memory, in MiB, that concurrent runs may hold.
    #[serde(rename = "memoryBudgetMiB")]
    pub memory_budget_mib: u64,
    /// How many runs may execute at once.
    pub max_concurrent: u32,
    /// The memory the holders reserve, in MiB. A holder whose ceiling cannot be told counts as the
    /// whole budget, so this can be above `memoryBudgetMiB`.
    #[serde(rename = "heldMiB")]
    pub held_mib: u64,
}

/// One run of the queue or the journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusEntry {
    /// The name in `envelope.id`. When `envelope.data.unnamed` is present the run has no project name,
    /// and this is only the case it is. Absent when there is no `id` to read it from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Milliseconds from the run's start, the `when` of `envelope.id`, to `takenAt`: for a run that
    /// ended, how long ago it started, not how long it took. Absent when there is no `id` to read it from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    /// The entry on disk; absent for a slot that is held but whose content cannot be read. `data` is in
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
    /// Whether a string over 1024 bytes or a list over 32 items was cut short in `envelope.data`; the
    /// stored entry has it whole.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clipped: bool,
}

/// The status of the data directory `data`, with at most `recent` runs that ended. Creates nothing in a
/// directory that has no queue and no journal.
///
/// Refuses when the data directory, the queue or the journal is one another user can change, when the
/// policy is missing or invalid, when a file cannot be read, or when another process holds the journal
/// for over [`journal::LOCK_WAIT`].
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the `status` command and `sandbox_status` call it"
    )
)]
pub fn read(data: &Path, recent: usize) -> Result<Status, Refusal> {
    data::check_private(&data::canonical(data))?;
    let policy = Policy::load(&data::policy_path(data))?.queue;
    // The queue first: a run recorded between the two reads is then shown twice, never missed.
    let queue = queue::snapshot(&data::queue_dir(data))
        .map_err(|e| Refusal::unkeyed(format!("cannot read the queue: {e}")))?;
    let ended = journal::recent(data, recent)
        .map_err(|e| Refusal::unkeyed(format!("cannot read the journal: {e}")))?;
    let taken_at = Timestamp::now();
    let ceiling = |entry: &Option<StoredEntry>| entry.as_ref()?.data.get("ceilingMiB")?.as_u64();
    let held_mib = queue
        .holders
        .iter()
        .map(|h| ceiling(h).unwrap_or(policy.memory_budget_mib))
        .fold(0, u64::saturating_add);
    let view = |entry| view(entry, &taken_at);
    Ok(Status {
        format_version: FORMAT_VERSION,
        taken_at: taken_at.rfc3339(),
        budget: Budget {
            memory_budget_mib: policy.memory_budget_mib,
            max_concurrent: policy.max_concurrent,
            held_mib,
        },
        holders: queue.holders.into_iter().map(view).collect(),
        waiters: queue.waiters.into_iter().map(|e| view(Some(e))).collect(),
        recent: ended
            .into_iter()
            .map(|mut entry| {
                let omitted = take_text(&mut entry.data);
                StatusEntry {
                    omitted,
                    ..view(Some(entry))
                }
            })
            .collect(),
    })
}

/// `entry` with what its identifier says beside it, and its `data` clipped.
fn view(mut entry: Option<StoredEntry>, taken_at: &Timestamp) -> StatusEntry {
    let (project, elapsed_ms) = entry
        .as_ref()
        .map_or((None, None), |e| derived(&e.id, taken_at));
    let clipped = entry.as_mut().is_some_and(|e| clip(&mut e.data));
    StatusEntry {
        project,
        elapsed_ms,
        envelope: entry,
        omitted: None,
        clipped,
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
    (Some(parsed.locator), elapsed)
}

/// Empties the text a run produced in a journal entry's `data`, as `--secure` does, and returns its
/// sizes; `None` when the entry was stored without it. A verdict that is not in the known form has
/// whatever stands in those three fields removed.
fn take_text(data: &mut Value) -> Option<Omitted> {
    let stored_without = data.get("omitted").is_some_and(|o| !o.is_null());
    let mut omitted = Omitted {
        stdout_bytes: 0,
        stderr_bytes: 0,
        changed_files: 0,
        changed_files_bytes: 0,
    };
    let size = |v: &Value| v.as_str().map_or(0, |s| s.len() as u64);
    if let Some(verdict) = data.get_mut("verdict").and_then(Value::as_object_mut) {
        if let Some(text) = verdict.get_mut("stdout") {
            omitted.stdout_bytes = size(text);
            *text = Value::String(String::new());
        }
        if let Some(text) = verdict.get_mut("stderr") {
            omitted.stderr_bytes = size(text);
            *text = Value::String(String::new());
        }
        if let Some(files) = verdict.get_mut("changedFiles") {
            let list = files.as_array().map_or(&[][..], Vec::as_slice);
            omitted.changed_files = list.len() as u64;
            omitted.changed_files_bytes =
                list.iter().filter_map(|f| f.get("content")).map(size).sum();
            *files = Value::Array(Vec::new());
        }
    }
    (!stored_without).then_some(omitted)
}

/// Cuts every string and list in `value` to [`MAX_TEXT_BYTES`] and [`MAX_ITEMS`], and says whether it
/// cut one. It names no field, so text a later version adds is bounded too.
fn clip(value: &mut Value) -> bool {
    match value {
        Value::String(text) if text.len() > MAX_TEXT_BYTES => {
            let mut end = MAX_TEXT_BYTES;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            true
        }
        Value::Array(items) => {
            let cut = items.len() > MAX_ITEMS;
            items.truncate(MAX_ITEMS);
            items.iter_mut().fold(cut, |cut, item| clip(item) | cut)
        }
        Value::Object(map) => map.values_mut().fold(false, |cut, v| clip(v) | cut),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use crate::context::RunContext;
    use crate::queue::{Queue, Slot};
    use crate::spec::BackendId;
    use crate::state::{Entry, QueueEntry};
    use crate::{Document, schema_errors, schema_of};

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/run-state");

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
        let run = RunContext::mint(Entry::Cli, None);
        let entry = QueueEntry::waiting(&run, BackendId::AppleContainer, ceiling_mib);
        let queue = Queue::new(data::queue_dir(data), 4096, 1);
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
            let envelope = e.envelope.as_ref().unwrap();
            assert_eq!(
                derived(&envelope.id, &taken_at),
                (e.project.clone(), e.elapsed_ms)
            );
            assert!(e.project.is_some() && e.elapsed_ms.is_some());
        }
        assert!(!status.holders.is_empty() && !status.waiters.is_empty());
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
        later["data"]["verdict"]["verdict"] = json!("interrupted");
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
        let shown = status.recent[4].envelope.as_ref().unwrap();
        assert_eq!(shown.data, later["data"]);
        assert!(status.recent[..4].iter().all(|e| e.elapsed_ms.is_none()));
        assert_eq!(status.recent[3].project, None);
    }

    /// Class: caller text of any size, in a field known or not.
    #[test]
    fn long_text_is_clipped_wherever_it_is() {
        let (_t, data) = data();
        let mut line = fixture("journal-refused-before-a-backend.json");
        line["data"]["argv"] = json!(vec!["é".repeat(2000); 100]);
        line["data"]["verdict"]["refusal"]["reason"] = json!("r".repeat(2000));
        line["data"]["later"] = json!({"deep": [["x".repeat(2000)]]});
        write_journal(&data, &[line, fixture("journal-ok.json")]);
        let status = read_valid(&data);
        assert!(!status.recent[0].clipped);
        let entry = &status.recent[1];
        assert!(entry.clipped);
        let shown = &entry.envelope.as_ref().unwrap().data;
        assert_eq!(shown["argv"].as_array().unwrap().len(), MAX_ITEMS);
        assert_eq!(shown["argv"][0], "é".repeat(512));
        assert_eq!(shown["verdict"]["refusal"]["reason"], "r".repeat(1024));
        assert_eq!(shown["later"]["deep"][0][0], "x".repeat(1024));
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
}
