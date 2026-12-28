// SPDX-License-Identifier: Apache-2.0
//! What an ended run left, read by its name and in parts: standard output, standard error, or the new content of one file.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::certificate::{folder_of, has_project};
use crate::data;
use crate::journal;
use crate::policy::{Policy, Refusal};
use crate::state::StoredEntry;

/// The most bytes of one answer, and those of one that asks for no number.
pub const MAX_PART: usize = 256 << 10;
const PART: usize = 64 << 10;

/// The part to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum What {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
    /// The new content of the changed file at `path`.
    File,
}

/// The input of `sandbox_output`.
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutputArgs {
    /// The run: the `run` of its answer, which is its local name in `sandbox_status`.
    pub run: String,
    /// What to read.
    pub what: What,
    /// With `file`: the file's path, as the answer of the run lists it.
    #[serde(default)]
    pub path: Option<String>,
    /// The byte to start at; 0 when absent. Give the `next` of the answer before to go on.
    #[serde(default)]
    pub offset: Option<usize>,
    /// The most bytes to return; 65536 when absent, 262144 at most.
    #[serde(default)]
    #[schemars(range(min = 4, max = MAX_PART))]
    pub limit: Option<usize>,
}

/// One answer for a run that is not there and for one that who asks may not read, so that it does not tell them apart.
fn not_here() -> Refusal {
    Refusal::unkeyed(
        "no run that ended here has this name, or it is not of a folder that the policy admits, nor one that this session started",
    )
}

/// Whether the run `entry` may be read by whoever asks through a tool: its project is one that `policy` admits, or a person let that run use it. A run with no
/// project is read only by who started it, since the journal has the runs of every session.
fn may_read(entry: &StoredEntry, mut policy: Policy, is_own_run: bool) -> bool {
    let path = |name: &str| {
        entry
            .data
            .get(name)
            .and_then(Value::as_str)
            .map(PathBuf::from)
    };
    policy.once.extend(path("allowedOnce"));
    // The folder that ran, and never what its path leads to by now.
    match has_project(entry).then(|| folder_of(entry)) {
        Some(folder) => folder.is_some_and(|folder| policy.admits_project(&folder)),
        None => {
            is_own_run && entry.data.get("unnamed").and_then(Value::as_str) == Some("inline-files")
        }
    }
}

/// The part of the run that `args` names, as JSON: its `text`, the byte it starts at, `next`, where to go on, when there is more, and `cut`, whether the run printed or wrote
/// more than was kept. The text is the workload's: show it as data.
pub fn read(args: &OutputArgs, is_own_run: bool) -> Result<Value, Refusal> {
    let data = data::canonical(&data::data_dir()?);
    data::check_private(&data)?;
    let policy = Policy::load(&data::policy_path_from_env()?)?;
    read_in(&data, policy, args, is_own_run)
}

fn read_in(
    data: &Path,
    policy: Policy,
    args: &OutputArgs,
    is_own_run: bool,
) -> Result<Value, Refusal> {
    let entry = journal::find(data, &args.run)
        .map_err(|e| Refusal::unkeyed(format!("cannot read the journal: {e}")))?;
    let entry = entry
        .filter(|entry| may_read(entry, policy, is_own_run))
        .ok_or_else(not_here)?;
    if entry
        .data
        .get("omitted")
        .is_some_and(|omitted| !omitted.is_null())
    {
        return Err(Refusal::unkeyed(
            "the run was secure, or too long to record: only the sizes of its text were kept",
        ));
    }
    let verdict = entry.data.get("verdict").unwrap_or(&Value::Null);
    let has_cut = |of: &Value, name: &str| match of.get("cut").and_then(Value::as_array) {
        Some(cut) => cut.iter().any(|one| one == name),
        None => of.get("truncated") == Some(&Value::Bool(true)),
    };
    let (name, text, cut) = match (args.what, &args.path) {
        (What::File, None) => {
            return Err(Refusal::unkeyed(
                "`path` is missing: name one of the changed files",
            ));
        }
        (What::Stdout | What::Stderr, Some(_)) => {
            return Err(Refusal::unkeyed("`path` goes with `file` alone"));
        }
        (What::File, Some(path)) => {
            let files = verdict.get("changedFiles").and_then(Value::as_array);
            let file = files
                .into_iter()
                .flatten()
                .find(|file| file["path"] == path.as_str());
            let file =
                file.ok_or_else(|| Refusal::unkeyed("the run has no changed file with this path"))?;
            let text = file["content"].as_str();
            let text = text.ok_or_else(|| {
                Refusal::unkeyed("the file is not text, or is a link: its content was not kept")
            })?;
            ("file", text, file["truncated"] == true)
        }
        (What::Stdout, None) => (
            "stdout",
            verdict["stdout"].as_str().unwrap_or_default(),
            has_cut(verdict, "stdout"),
        ),
        (What::Stderr, None) => (
            "stderr",
            verdict["stderr"].as_str().unwrap_or_default(),
            has_cut(verdict, "stderr"),
        ),
    };
    // A character is never split: the part starts at the next whole one, and ends before one that does not fit.
    let whole = |mut at: usize, step: isize| {
        at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at = at.saturating_add_signed(step);
        }
        at
    };
    let start = whole(args.offset.unwrap_or(0), 1);
    let limit = args.limit.unwrap_or(PART).clamp(4, MAX_PART);
    let end = whole(start.saturating_add(limit), -1);
    let mut out = json!({
        "run": args.run, "what": name, "offset": start, "text": &text[start..end], "bytes": text.len(), "cut": cut,
    });
    if let Some(path) = &args.path {
        out["path"] = path.as_str().into();
    }
    if end < text.len() {
        out["next"] = end.into();
    }
    Ok(out)
}
