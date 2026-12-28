// SPDX-License-Identifier: Apache-2.0
//! One run of the queue or the journal, with what the app shows of it taken out of its raw data.
//!
//! Another version of the binary than the app's may have written the data, so each field is read on its own:
//! one that is missing or of another type than expected is absent, and the rest of the entry stands.

use explosive_sandbox_core::admission;
use explosive_sandbox_core::context::container_name;
use explosive_sandbox_core::spec::BackendId;
use explosive_sandbox_core::state;
use explosive_sandbox_core::status::StatusEntry;
use serde::Deserialize;
use serde_json::Value;

use crate::what_ran::word;

/// One run of the queue or the journal. Its text was written by the caller or the workload: show it as
/// plain text. A name (a verdict, a backend, an enforcement) can be one this version does not know.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Entry {
    /// The name in `id`, which is only the case in `unnamed` when that is present.
    pub project: Option<String>,
    /// Milliseconds from the run's start to `taken_at` of the status, or to the read of the one run; not how long a run that ended took.
    pub elapsed_ms: Option<u64>,
    /// Whether the core cut the entry for its size or removed text it does not know. Any text of the entry
    /// may then be short, and `argv` may lack items or parts of them: show the command as incomplete.
    pub clipped: bool,
    /// The sizes of the output the status leaves out; only on a run that ended.
    pub omitted: Option<Omitted>,
    /// The sizes of the output that was never stored, for a run recorded with `--secure`; its command and
    /// reasons were not stored either, and its project was.
    pub never_stored: Option<Omitted>,
    /// The run's `ref:` identifier; absent with everything below for a slot whose content cannot be read.
    pub id: Option<String>,
    /// The entry's data as JSON text, with the fields of later versions.
    pub data_json: Option<String>,

    /// The run's name inside the data directory.
    pub local_name: Option<String>,
    /// The backend's name.
    pub backend: Option<String>,
    /// The name of the run's container; only for the backend `apple-container`. It does not say that the
    /// container is running.
    pub container_name: Option<String>,
    /// The entrance the run came through, `cli` or `mcp`.
    pub entry: Option<String>,
    /// Why the run has no project name.
    pub unnamed: Option<String>,
    /// The memory a run in the queue reserves, in MiB.
    pub ceiling_mib: Option<u64>,
    /// When the run got its slot, RFC 3339 in UTC.
    pub held_since: Option<String>,
    /// How long the command of a run in the queue may run, in milliseconds. Absent when an older version
    /// wrote the entry.
    pub timeout_ms: Option<u64>,
    /// When the command of a run in the queue started and `timeout_ms` began to count, RFC 3339 in UTC.
    /// Absent while the run waits or is prepared, and when the moment could not be written.
    pub started_at: Option<String>,
    /// When the run ended, RFC 3339 in UTC.
    pub ended_at: Option<String>,
    /// What the caller says the run is for: its word, to be shown only beside `argv`.
    #[uniffi(default = None)]
    pub description: Option<String>,
    /// The command of a run that ended. Of a run in the queue it has the start, and only beside a `description`: `run` gives it whole.
    pub argv: Option<Vec<String>>,
    /// How the run ended.
    pub verdict: Option<String>,
    /// What interrupted the run, a sentence for a person.
    pub interruption: Option<String>,
    /// The policy key a refusal is about.
    pub refusal_key: Option<String>,
    /// Why the run was refused.
    pub refusal_reason: Option<String>,
    /// The exit code, if the process exited.
    pub exit_code: Option<i32>,
    /// The signal that ended the run, if one did.
    pub signal: Option<i32>,
    /// Peak memory in MiB. Absent means not measured, never zero.
    pub peak_mib: Option<u64>,
    /// Peak size of the run's writable directory in MiB. Absent means not measured, never zero.
    pub disk_peak_mib: Option<u64>,
    /// How long the run took, in milliseconds.
    pub duration_ms: Option<u64>,
    /// How long the run waited for its slot, in milliseconds.
    pub queued_ms: Option<u64>,
    /// What the backend enforced, ordered by name.
    pub enforced: Option<Vec<Enforcement>>,
    /// What a run that holds a slot uses; absent when it did not say so in the last ten seconds.
    #[uniffi(default = None)]
    pub usage: Option<Usage>,
    /// What a run that waits is waiting for; absent until it knows, and for a run of an older version.
    #[uniffi(default = None)]
    pub waits_for: Option<WaitsFor>,
    /// The result of the answer of `verify` that stands for a run that ended: `verified`, `differs`, `unconfirmed`, or `none` when it has no
    /// answer. Absent when none stands.
    #[uniffi(default = None)]
    pub answer: Option<String>,
}

/// The memory a run at work uses.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Usage {
    /// What the workload uses, in MiB; absent when it is not known.
    pub memory_mib: Option<u64>,
    /// What the run takes of the Mac's memory, in MiB.
    pub host_mib: u64,
    /// When it was measured, RFC 3339 in UTC.
    pub at: String,
}

/// What a run that waits is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WaitsFor {
    /// As many runs are at work as may be.
    Slot,
    /// The policy's memory budget.
    Budget,
    /// Memory that is available.
    Memory,
    /// macOS to be less short of memory.
    Pressure,
    /// The native run at work.
    Native,
}

/// One thing the backend enforces, and how strongly.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Enforcement {
    /// What is enforced, such as `memory`.
    pub name: String,
    /// How, such as `hard`.
    pub value: String,
}

/// The sizes of the text an entry does not hold.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Omitted {
    /// Bytes of standard output.
    pub stdout_bytes: u64,
    /// Bytes of standard error.
    pub stderr_bytes: u64,
    /// The number of changed files.
    pub changed_files: u64,
    /// Bytes of the changed files' contents.
    pub changed_files_bytes: u64,
}

impl From<state::Omitted> for Omitted {
    fn from(omitted: state::Omitted) -> Self {
        Omitted {
            stdout_bytes: omitted.stdout_bytes,
            stderr_bytes: omitted.stderr_bytes,
            changed_files: omitted.changed_files,
            changed_files_bytes: omitted.changed_files_bytes,
        }
    }
}

impl From<StatusEntry> for Entry {
    fn from(from: StatusEntry) -> Self {
        let (id, data) = from.envelope.map(|e| (e.id, e.data)).unzip();
        let at = |place: &str| data.as_ref().and_then(|d| d.pointer(place));
        let text = |place: &str| at(place).and_then(Value::as_str).map(str::to_owned);
        let count = |place: &str| at(place).and_then(Value::as_u64);
        let code = |place: &str| at(place)?.as_i64()?.try_into().ok();
        let local_name = text("/localName");
        let backend = text("/backend");
        Entry {
            project: from.project,
            elapsed_ms: from.elapsed_ms,
            clipped: from.clipped,
            omitted: from.omitted.map(Omitted::from),
            never_stored: at("/omitted")
                .and_then(|v| state::Omitted::deserialize(v).ok())
                .map(Omitted::from),
            container_name: local_name
                .as_deref()
                .filter(|_| backend.as_deref() == Some(BackendId::AppleContainer.as_str()))
                .map(container_name),
            local_name,
            backend,
            entry: text("/entry"),
            unnamed: text("/unnamed"),
            ceiling_mib: count("/ceilingMiB"),
            held_since: text("/heldSince"),
            timeout_ms: count("/timeoutMs"),
            started_at: text("/startedAt"),
            ended_at: text("/endedAt"),
            description: text("/description"),
            argv: at("/argv").and_then(argv),
            verdict: text("/verdict/verdict"),
            interruption: text("/verdict/interruption"),
            refusal_key: text("/verdict/refusal/key"),
            refusal_reason: text("/verdict/refusal/reason"),
            exit_code: code("/verdict/exitCode"),
            signal: code("/verdict/signal"),
            peak_mib: count("/verdict/peakMiB"),
            disk_peak_mib: count("/verdict/diskPeakMiB"),
            duration_ms: count("/verdict/durationMs"),
            queued_ms: count("/verdict/queuedMs"),
            enforced: at("/verdict/enforced").and_then(enforced),
            usage: from.usage.map(|u| Usage {
                memory_mib: u.memory_mib,
                host_mib: u.host_mib,
                at: u.at,
            }),
            waits_for: from.waits_for.map(|w| match w {
                admission::WaitsFor::Slot => WaitsFor::Slot,
                admission::WaitsFor::Budget => WaitsFor::Budget,
                admission::WaitsFor::Memory => WaitsFor::Memory,
                admission::WaitsFor::Pressure => WaitsFor::Pressure,
                admission::WaitsFor::Native => WaitsFor::Native,
            }),
            answer: from.verification.map(|v| word(v.result).to_owned()),
            data_json: data.as_ref().map(Value::to_string),
            id,
        }
    }
}

/// The command; absent when any item is not text, since without that item it would be another command.
fn argv(value: &Value) -> Option<Vec<String>> {
    let items = value.as_array()?.iter();
    items.map(|i| i.as_str().map(str::to_owned)).collect()
}

/// The members of `enforced` whose value is text.
fn enforced(value: &Value) -> Option<Vec<Enforcement>> {
    let members = value.as_object()?.iter();
    Some(
        members
            .filter_map(|(name, value)| {
                Some(Enforcement {
                    name: name.clone(),
                    value: value.as_str()?.to_owned(),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ID: &str = "ref:folder:handbook";

    fn entry(data: Value) -> Entry {
        Entry::from(StatusEntry {
            project: Some("handbook".into()),
            elapsed_ms: Some(7),
            envelope: Some(state::StoredEntry {
                id: ID.into(),
                sets: None,
                data,
            }),
            omitted: Some(state::Omitted {
                stdout_bytes: 1,
                stderr_bytes: 2,
                changed_files: 3,
                changed_files_bytes: 4,
            }),
            clipped: true,
            verification: Some(state::VerificationBrief {
                result: state::VerifyResult::Differs,
                at: "2026-12-10T14:04:00Z".into(),
                offline: false,
                commit: None,
                vouched: Default::default(),
                outside_lockfile: Default::default(),
                test_files: 0,
            }),
            usage: Some(admission::Usage {
                memory_mib: Some(48),
                host_mib: 300,
                at: "2026-12-10T14:03:20Z".into(),
            }),
            waits_for: Some(admission::WaitsFor::Memory),
        })
    }

    /// Data with every field the app shows; no real entry has them all.
    fn full() -> Value {
        json!({
            "localName": "r1-0-x",
            "backend": "apple-container",
            "entry": "cli",
            "unnamed": "inline-files",
            "ceilingMiB": 512,
            "heldSince": "2026-12-10T14:03:12Z",
            "timeoutMs": 60000,
            "startedAt": "2026-12-10T14:03:13Z",
            "endedAt": "2026-12-10T14:03:31Z",
            "description": "Runs the tests",
            "argv": ["cargo", "test"],
            "omitted": {
                "stdoutBytes": 5,
                "stderrBytes": 6,
                "changedFiles": 7,
                "changedFilesBytes": 8
            },
            "verdict": {
                "verdict": "ok",
                "interruption": "why",
                "refusal": { "key": "memoryMiB.max", "reason": "too much" },
                "exitCode": -1,
                "signal": 9,
                "peakMiB": 48,
                "diskPeakMiB": 3,
                "durationMs": 4100,
                "queuedMs": 20,
                "enforced": { "memory": "hard", "tree": "contained" }
            }
        })
    }

    /// `entry` with no text to compare that the change of one field changes too.
    fn shown(data: Value) -> Entry {
        Entry {
            data_json: None,
            ..entry(data)
        }
    }

    #[test]
    fn every_field_is_taken_from_its_place() {
        let enforcement = |name: &str, value: &str| Enforcement {
            name: name.into(),
            value: value.into(),
        };
        assert_eq!(
            entry(full()),
            Entry {
                project: Some("handbook".into()),
                elapsed_ms: Some(7),
                clipped: true,
                omitted: Some(Omitted {
                    stdout_bytes: 1,
                    stderr_bytes: 2,
                    changed_files: 3,
                    changed_files_bytes: 4,
                }),
                never_stored: Some(Omitted {
                    stdout_bytes: 5,
                    stderr_bytes: 6,
                    changed_files: 7,
                    changed_files_bytes: 8,
                }),
                id: Some(ID.into()),
                data_json: Some(full().to_string()),
                local_name: Some("r1-0-x".into()),
                backend: Some("apple-container".into()),
                container_name: Some("es-r1-0-x".into()),
                entry: Some("cli".into()),
                unnamed: Some("inline-files".into()),
                ceiling_mib: Some(512),
                held_since: Some("2026-12-10T14:03:12Z".into()),
                timeout_ms: Some(60000),
                started_at: Some("2026-12-10T14:03:13Z".into()),
                ended_at: Some("2026-12-10T14:03:31Z".into()),
                description: Some("Runs the tests".into()),
                argv: Some(vec!["cargo".into(), "test".into()]),
                verdict: Some("ok".into()),
                interruption: Some("why".into()),
                refusal_key: Some("memoryMiB.max".into()),
                refusal_reason: Some("too much".into()),
                exit_code: Some(-1),
                signal: Some(9),
                peak_mib: Some(48),
                disk_peak_mib: Some(3),
                duration_ms: Some(4100),
                queued_ms: Some(20),
                enforced: Some(vec![
                    enforcement("memory", "hard"),
                    enforcement("tree", "contained"),
                ]),
                usage: Some(Usage {
                    memory_mib: Some(48),
                    host_mib: 300,
                    at: "2026-12-10T14:03:20Z".into(),
                }),
                waits_for: Some(WaitsFor::Memory),
                answer: Some("differs".into()),
            }
        );
    }

    /// The place of a field in the data, the values that are not of its type, and what of an entry goes
    /// with it.
    type Field = (&'static str, Vec<Value>, fn(&mut Entry));

    fn fields() -> Vec<Field> {
        let not = |wrong: &[Value]| -> Vec<Value> {
            [json!(null), json!(true), json!({}), json!([1])]
                .iter()
                .chain(wrong)
                .cloned()
                .collect()
        };
        let text = || not(&[json!(1), json!(["a"]), json!({"a": "b"})]);
        let count = || not(&[json!("1"), json!(1.5), json!(-1)]);
        let code = || not(&[json!("1"), json!(1.5), json!(1_i64 << 31), json!(u64::MAX)]);
        vec![
            ("/localName", text(), |e| {
                e.local_name = None;
                e.container_name = None;
            }),
            ("/backend", text(), |e| {
                e.backend = None;
                e.container_name = None;
            }),
            ("/entry", text(), |e| e.entry = None),
            ("/unnamed", text(), |e| e.unnamed = None),
            ("/ceilingMiB", count(), |e| e.ceiling_mib = None),
            ("/heldSince", text(), |e| e.held_since = None),
            ("/timeoutMs", count(), |e| e.timeout_ms = None),
            ("/startedAt", text(), |e| e.started_at = None),
            ("/endedAt", text(), |e| e.ended_at = None),
            ("/description", text(), |e| e.description = None),
            (
                "/argv",
                // One wrong item makes it another command, so none of it is shown.
                not(&[json!("cargo test"), json!(["cargo", 1])]),
                |e| e.argv = None,
            ),
            (
                "/omitted",
                not(&[
                    json!("5"),
                    json!({"stdoutBytes": 5}),
                    json!({"stdoutBytes": "5", "stderrBytes": 6, "changedFiles": 7, "changedFilesBytes": 8}),
                ]),
                |e| e.never_stored = None,
            ),
            ("/verdict/verdict", text(), |e| e.verdict = None),
            ("/verdict/interruption", text(), |e| e.interruption = None),
            ("/verdict/refusal/key", text(), |e| e.refusal_key = None),
            ("/verdict/refusal/reason", text(), |e| {
                e.refusal_reason = None;
            }),
            ("/verdict/exitCode", code(), |e| e.exit_code = None),
            ("/verdict/signal", code(), |e| e.signal = None),
            ("/verdict/peakMiB", count(), |e| e.peak_mib = None),
            ("/verdict/diskPeakMiB", count(), |e| e.disk_peak_mib = None),
            ("/verdict/durationMs", count(), |e| e.duration_ms = None),
            ("/verdict/queuedMs", count(), |e| e.queued_ms = None),
            (
                "/verdict/enforced",
                vec![json!(null), json!("hard"), json!(1), json!(["hard"])],
                |e| e.enforced = None,
            ),
        ]
    }

    /// Class: a field missing or of another type. It is absent, and every other field is as it was.
    #[test]
    fn a_field_of_another_type_is_absent_and_alone() {
        let mut nothing_left = shown(full());
        for (place, wrong, clear) in fields() {
            clear(&mut nothing_left);
            let mut expected = shown(full());
            clear(&mut expected);
            assert_ne!(expected, shown(full()), "{place} is not in the full data");
            for value in wrong {
                let mut data = full();
                *data.pointer_mut(place).unwrap() = value.clone();
                assert_eq!(shown(data), expected, "{place} = {value}");
            }
            let mut data = full();
            let (parent, name) = place.rsplit_once('/').unwrap();
            let parent = data.pointer_mut(parent).unwrap();
            parent.as_object_mut().unwrap().remove(name).unwrap();
            assert_eq!(shown(data), expected, "{place} missing");
        }
        // With every field of the table gone nothing is left, so the table has them all.
        assert_eq!(nothing_left, shown(json!({})));
    }

    /// Class: an object on the way to a field is something else. All that is under it is absent.
    #[test]
    fn data_of_another_shape_keeps_the_entry() {
        let under = |prefix: &str| {
            let mut expected = shown(full());
            for (place, _, clear) in fields() {
                if place.starts_with(prefix) {
                    clear(&mut expected);
                }
            }
            expected
        };
        for wrong in [json!(null), json!("text"), json!(3), json!([{}])] {
            assert_eq!(shown(wrong.clone()), under("/"), "data = {wrong}");
            assert_eq!(entry(wrong.clone()).data_json, Some(wrong.to_string()));
            for place in ["/verdict", "/verdict/refusal"] {
                let mut data = full();
                *data.pointer_mut(place).unwrap() = wrong.clone();
                assert_eq!(
                    shown(data),
                    under(&format!("{place}/")),
                    "{place} = {wrong}"
                );
            }
        }
    }

    #[test]
    fn an_enforcement_of_another_type_goes_alone() {
        let mut data = full();
        data["verdict"]["enforced"] = json!({ "disk": 1, "later": "some", "memory": null });
        let enforced = entry(data).enforced.unwrap();
        assert_eq!(enforced.len(), 1);
        assert_eq!((&*enforced[0].name, &*enforced[0].value), ("later", "some"));
    }

    #[test]
    fn names_this_version_does_not_know_are_kept_and_have_no_container() {
        let mut data = full();
        data["backend"] = json!("a-later-backend");
        data["verdict"]["verdict"] = json!("a_later_verdict");
        let entry = entry(data);
        assert_eq!(entry.backend.as_deref(), Some("a-later-backend"));
        assert_eq!(entry.container_name, None);
        assert_eq!(entry.verdict.as_deref(), Some("a_later_verdict"));
    }

    #[test]
    fn a_slot_with_no_readable_content_is_an_entry_with_nothing_in_it() {
        let entry = Entry::from(StatusEntry {
            project: None,
            elapsed_ms: None,
            envelope: None,
            omitted: None,
            clipped: false,
            verification: None,
            usage: None,
            waits_for: None,
        });
        assert_eq!((&entry.id, &entry.data_json), (&None, &None));
        assert_eq!(entry.local_name, None);
    }
}
