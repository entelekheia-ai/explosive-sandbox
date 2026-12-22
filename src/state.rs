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

use crate::context::{RunContext, Timestamp};
use crate::spec::{BackendId, Limits, RunSpec};
use crate::verdict::Verdict;

/// The version both entries are written at. It rises when a field is removed or changes meaning; a new
/// field or a new enum value keeps it, and a reader passes over what it does not know.
pub const FORMAT_VERSION: u32 = 1;

/// The longest identifier a run gets: [`context`](crate::context) bounds each part the project supplies.
pub const MAX_ID_BYTES: usize = 4096;

/// The entrance a run came through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Entry {
    /// The `run` command.
    Cli,
    /// The `sandbox_run` tool.
    Mcp,
}

/// Why a run's identifier names no project. The identifier is then `ref:folder:<case>`, which can equal
/// a real folder's name: read this field, never the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
#[expect(
    clippy::enum_variant_names,
    reason = "the wire name is `unnamed-project`"
)]
pub enum Unnamed {
    /// The spec has no project, only inline files.
    InlineFiles,
    /// The project has no `origin` remote and no manifest name the scheme accepts.
    UnnamedProject,
    /// The spec could not be read.
    UnreadableSpec,
}

impl Unnamed {
    /// The wire name, which is also the folder name in the identifier.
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
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the queue and the journal write through it")
    )]
    pub fn to_line(&self) -> Result<String, String> {
        let value = serde_json::to_value(self).map_err(|e| e.to_string())?;
        let checked = ref_id::validate_envelope(&self.id, &value).map_err(|e| format!("{e:?}"))?;
        if !checked.admissible {
            return Err(checked.reason.unwrap_or_default());
        }
        Ok(value.to_string())
    }
}

/// An entry as it is on disk, whichever version wrote it: a reader takes from `data` only the fields it
/// needs. An entry read and passed on keeps every field.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the queue and the journal read it")
)]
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
}

impl QueueEntry {
    /// The entry of a run that waits.
    pub fn waiting(run: &RunContext, backend: BackendId, ceiling_mib: u64) -> QueueEntry {
        Envelope {
            id: run.id.clone(),
            sets: None,
            data: QueueData {
                format_version: FORMAT_VERSION,
                local_name: run.local_name.clone(),
                pid: std::process::id(),
                entry: run.entry,
                unnamed: run.unnamed,
                backend,
                ceiling_mib,
                held_since: None,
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
    /// The spec's command; absent when the spec could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<String>>,
    /// The spec's project path; absent when it has none or could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PathBuf>,
    /// The limits the spec asked for, before the policy filled the rest; absent when it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
    /// The verdict the caller received.
    pub verdict: Verdict,
}

impl JournalEntry {
    /// The entry of a run that ended now with `verdict`; `spec` is `None` when it could not be read.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the journal records through it")
    )]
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
                argv: spec.map(|s| s.argv.clone()),
                project: spec.and_then(|s| s.project.clone()),
                limits: spec.map(|s| s.limits.clone()),
                verdict,
            },
        }
    }
}
