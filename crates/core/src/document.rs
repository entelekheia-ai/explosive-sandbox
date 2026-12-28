// SPDX-License-Identifier: Apache-2.0
//! The published documents: their JSON Schemas, and spec text checked against its schema and the policy.

use std::path::Path;

use schemars::{JsonSchema, schema_for};
use serde::de::DeserializeOwned;

use crate::certificate::Declaration;
use crate::data;
use crate::policy::{self, MAX_POLICY_BYTES, Policy, Refusal, bad_policy, no_policy, resolve};
use crate::spec::RunSpec;
use crate::state::{self, JournalEntry, QueueEntry};
use crate::status::Status;
use crate::verdict::Verdict;

/// A document with a published schema.
#[derive(Clone, Copy)]
pub enum Document {
    RunSpec,
    Verdict,
    Policy,
    QueueEntry,
    JournalEntry,
    Status,
    Declaration,
}

/// The JSON Schema of a document, as a JSON value.
pub fn schema_of(document: Document) -> serde_json::Value {
    fn render<T: JsonSchema>() -> serde_json::Value {
        serde_json::to_value(schema_for!(T)).expect("a schema is always JSON")
    }
    match document {
        Document::RunSpec => render::<RunSpec>(),
        Document::Verdict => render::<Verdict>(),
        Document::Policy => render::<Policy>(),
        Document::QueueEntry => render::<QueueEntry>(),
        Document::JournalEntry => {
            let mut schema = render::<JournalEntry>();
            state::open_schema(&mut schema);
            schema
        }
        Document::Status => render::<Status>(),
        Document::Declaration => render::<Declaration>(),
    }
}

/// Checks `instance` against `schema`, returning one `path: message` line per error.
pub fn schema_errors(schema: &serde_json::Value, instance: &serde_json::Value) -> Vec<String> {
    let validator = jsonschema::validator_for(schema).expect("a generated schema compiles");
    validator
        .iter_errors(instance)
        .map(|e| {
            let path = e.instance_path().to_string();
            // A value there can be a secret, and what is said goes to a model and into the journal.
            match path.is_empty() || path.starts_with("/env") {
                true => format!("{path}: {}", e.masked()),
                false => format!("{path}: {e}"),
            }
        })
        .collect()
}

/// The most schema errors a refusal lists.
const MAX_SCHEMA_ERRORS: usize = 10;

/// Joins the first [`MAX_SCHEMA_ERRORS`] errors, then `(+N more)`.
fn cap_errors(errors: &[String]) -> String {
    let mut text = errors
        .iter()
        .take(MAX_SCHEMA_ERRORS)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if errors.len() > MAX_SCHEMA_ERRORS {
        text.push_str(&format!(" (+{} more)", errors.len() - MAX_SCHEMA_ERRORS));
    }
    text
}

/// Reads `text` as the `document` that `name` calls it, or says why it is not one.
///
/// The text is deserialized first, so serde rejects a repeated key; when that fails, the schema pass
/// names the instance paths of what is wrong.
fn read_text<T: DeserializeOwned>(document: Document, name: &str, text: &str) -> Result<T, String> {
    let read = serde_json::from_str::<T>(text);
    let instance = match serde_json::from_str::<serde_json::Value>(text) {
        Ok(instance) => instance,
        Err(e) => {
            return Err(format!("{name} is not valid JSON: {e}"));
        }
    };
    let errors = schema_errors(&schema_of(document), &instance);
    if !errors.is_empty() {
        return Err(format!(
            "{name} does not match the schema: {}",
            cap_errors(&errors)
        ));
    }
    read.map_err(|e| format!("{name} cannot be read: {e}"))
}

/// The run spec that `text` holds, or why it is none, without the value of any variable.
pub fn read_spec(text: &str) -> Result<RunSpec, String> {
    read_text(Document::RunSpec, "spec", text)
}

/// Reads spec text, then `check()`s and `resolve()`s it against the policy; returns the policy too,
/// because a run needs its masks and queue budget. A repeated key in the text is refused, and what does not
/// match the schema is named by its path.
pub fn validate_text(
    text: &str,
    policy_path: &Path,
) -> Result<(Policy, policy::ResolvedRun), Refusal> {
    validate_with(text, policy_path, None)
}

/// [`validate_text`], where a person let this one call use the project at `once`, a canonical path.
pub fn validate_with(
    text: &str,
    policy_path: &Path,
    once: Option<&Path>,
) -> Result<(Policy, policy::ResolvedRun), Refusal> {
    let spec = read_spec(text).map_err(Refusal::unkeyed)?;
    spec.check()?;
    let mut policy = Policy::load(policy_path)?;
    policy.once.extend(once.map(Path::to_owned));
    // Refused here, with the malformed policy, so `run`, `validate` and every MCP call refuse an
    // unknown variable alike.
    policy::ContainerService::effective(&policy)?;
    let resolved = resolve(&spec, &policy)?;
    Ok((policy, resolved))
}

/// The policy that `text` holds.
///
/// # Errors
///
/// Key `policy`: `text` is not JSON, repeats a key, does not match the schema (the reason lists the
/// errors by path) or fails [`Policy::validate`].
pub fn check_policy(text: &str) -> Result<Policy, Refusal> {
    let policy: Policy = read_text(Document::Policy, "policy", text).map_err(bad_policy)?;
    policy.validate()?;
    Ok(policy)
}

/// The text of a policy file, and why it is not a valid policy.
#[derive(Debug, Clone, PartialEq)]
pub struct PolicyText {
    /// The file's text, whether or not it is valid.
    pub text: String,
    /// What [`check_policy`] refuses in it; `None` for a valid policy.
    pub refusal: Option<Refusal>,
}

/// The policy file at `path`, to show or edit. One that is not a valid policy is returned with the
/// refusal, so that it can be mended.
///
/// # Errors
///
/// Key `setup` when the file does not exist; key `policy` when [`data::read_private`] refuses it for
/// this user and [`MAX_POLICY_BYTES`], or it is not UTF-8.
pub fn read_policy(path: &Path) -> Result<PolicyText, Refusal> {
    let refuse = |why: String| bad_policy(format!("{} {why}", path.display()));
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    let bytes = data::read_private(path, me, MAX_POLICY_BYTES)
        .map_err(refuse)?
        .ok_or_else(|| no_policy(path))?;
    let text = String::from_utf8(bytes).map_err(|_| refuse("is not UTF-8 text".to_owned()))?;
    let refusal = check_policy(&text).err();
    Ok(PolicyText { text, refusal })
}

/// Makes `text` the policy file at `path`, mode 0600, whole or not at all.
///
/// # Errors
///
/// What [`check_policy`] refuses, before anything is touched; key `policy` when `text` is over
/// [`MAX_POLICY_BYTES`], which [`read_policy`] would refuse; key `setup` when `path` is not absolute or
/// its directory does not pass [`data::check_private`], which judges a `policy.json` in it too; key `policy`
/// when a file of another name is a link or one others can write, or the write fails. After any of them the
/// old file is as it was and no other file is left.
pub fn write_policy(path: &Path, text: &str) -> Result<(), Refusal> {
    check_policy(text)?;
    if text.len() as u64 > MAX_POLICY_BYTES {
        return Err(bad_policy(format!(
            "policy is larger than {MAX_POLICY_BYTES} bytes"
        )));
    }
    data::replace_private(path, text.as_bytes())
}

/// Adds `folder`, a canonical path, to `projectPaths` of the policy file at `path`, and changes nothing else of its text. Nothing is
/// written when the policy admits it already.
///
/// # Errors
///
/// As [`read_policy`] and [`write_policy`]; key `policy` too when the file is no valid policy, and when `folder` is no text.
pub fn allow_folder(path: &Path, folder: &Path) -> Result<(), Refusal> {
    #[derive(serde::Deserialize)]
    struct Paths<'a> {
        #[serde(borrow, rename = "projectPaths")]
        paths: Option<&'a serde_json::value::RawValue>,
    }
    let PolicyText { text, refusal } = read_policy(path)?;
    if let Some(refusal) = refusal {
        return Err(refusal);
    }
    if check_policy(&text)?.admits_project(folder) {
        return Ok(());
    }
    let folder = folder
        .to_str()
        .ok_or_else(|| bad_policy("the folder's path is no text"))?;
    let new = serde_json::Value::from(folder).to_string();
    let Paths { paths } =
        serde_json::from_str(&text).map_err(|_| bad_policy("it cannot be read again"))?;
    let (at, new) = match paths {
        Some(paths) => {
            let list = paths.get();
            // Where the list is in the text it was read from.
            let start = list.as_ptr() as usize - text.as_ptr() as usize;
            let body = list[..list.len() - 1].trim_end();
            // As the item before it stands: on a line of its own or not.
            let lead = match body.rfind('\n') {
                Some(line) => {
                    let line = &body[line..];
                    line[..line.len() - line[1..].trim_start().len()].to_owned()
                }
                None => String::new(),
            };
            let new = match body {
                "[" => new,
                _ if lead.is_empty() => format!(", {new}"),
                _ => format!(",{lead}{new}"),
            };
            (start + body.len(), new)
        }
        None => {
            let start = text.find('{').map_or(0, |at| at + 1);
            (start, format!("\n  \"projectPaths\": [{new}],"))
        }
    };
    write_policy(path, &format!("{}{new}{}", &text[..at], &text[at..]))
}

/// The output of `validate` and `sandbox_validate`: `{ok: true, resolved}` or `{ok: false, refusal}`,
/// and whether it is the first.
pub fn validate_output(result: Result<policy::ResolvedRun, Refusal>) -> (serde_json::Value, bool) {
    match result {
        Ok(resolved) => (
            serde_json::json!({ "ok": true, "resolved": resolved }),
            true,
        ),
        Err(refusal) => (
            serde_json::json!({ "ok": false, "refusal": refusal }),
            false,
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Serialize;

    use super::*;
    use crate::context::RunContext;
    use crate::spec::{BackendId, Limits, NetworkProfile};
    use crate::state::Entry;
    use crate::verdict::*;

    /// Serializes, validates against the generated schema, deserializes, and compares.
    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(
        doc: Document,
        value: &T,
    ) -> serde_json::Value {
        let json = serde_json::to_value(value).unwrap();
        let errors = schema_errors(&schema_of(doc), &json);
        assert!(errors.is_empty(), "{errors:?}");
        let back: T = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(&back, value);
        json
    }

    fn assert_rejects_unknown_field<T: DeserializeOwned>(
        doc: Document,
        mut json: serde_json::Value,
    ) {
        json["bogus"] = serde_json::json!(1);
        assert!(
            !schema_errors(&schema_of(doc), &json).is_empty(),
            "schema accepted it"
        );
        assert!(
            serde_json::from_value::<T>(json).is_err(),
            "serde accepted it"
        );
    }

    #[test]
    fn run_spec_round_trips() {
        let spec = RunSpec {
            description: None,
            secure: false,
            argv: vec!["python".into(), "-c".into(), "1".into()],
            project: Some("/abs/project".into()),
            files: BTreeMap::from([("a.py".into(), "x".into())]),
            cwd: Some("sub".into()),
            env: BTreeMap::from([("K".into(), "V".into())]),
            backend: Some(BackendId::AppleContainer),
            network: Some(NetworkProfile::NetClient),
            image: Some("alpine".into()),
            limits: Limits {
                memory_mib: Some(256),
                timeout_ms: Some(1000),
                output_bytes: Some(1024),
                pids: Some(8),
                cpus: Some(1),
                disk_mib: Some(512),
                disk: Some(crate::spec::DiskMode::Hard),
            },
        };
        let json = round_trip(Document::RunSpec, &spec);
        assert_eq!(json["limits"]["memoryMiB"], 256);
        assert_rejects_unknown_field::<RunSpec>(Document::RunSpec, json);
    }

    #[test]
    fn run_spec_schema_rejects_empty_argv() {
        let json = serde_json::json!({"argv": [], "files": {"a": "b"}});
        assert!(!schema_errors(&schema_of(Document::RunSpec), &json).is_empty());
    }

    #[test]
    fn policy_round_trips() {
        let json = round_trip(Document::Policy, &Policy::default());
        assert_eq!(json["memoryMiB"]["max"], 2048);
        assert_rejects_unknown_field::<Policy>(Document::Policy, json);
    }

    #[test]
    fn verdict_round_trips() {
        let v = Verdict::finished(
            &Observations {
                exit_code: Some(2),
                ..Default::default()
            },
            BackendId::MacosNative,
            Enforced {
                memory: Strength::Soft,
                network: NetworkEnforcement::Blocked,
                filesystem: FilesystemEnforcement::Clone,
                pids: Strength::None,
                disk: Strength::None,
                tree: TreeEnforcement::BestEffort,
            },
            RunOutcome {
                peak_mib: Some(12),
                disk_peak_mib: None,
                duration_ms: 5,
                queued_ms: 1,
                stdout: "o".into(),
                stderr: "e".into(),
                cut: vec![crate::verdict::Cut::Stdout],
                changed_files: vec![ChangedFile {
                    bytes: None,
                    path: "a".into(),
                    content: None,
                    truncated: false,
                }],
            },
        );
        let json = round_trip(Document::Verdict, &v);
        assert_eq!(json["verdict"], "exit_nonzero");
        assert_eq!(json["enforced"]["tree"], "best-effort");
        assert_eq!(json["peakMiB"], 12);
        assert_rejects_unknown_field::<Verdict>(Document::Verdict, json);
    }

    #[test]
    fn refused_verdict_round_trips() {
        let v = Verdict::refused(Refusal::keyed("memoryMiB.max", "too much"), None, None);
        let json = round_trip(Document::Verdict, &v);
        assert_eq!(json["verdict"], "refused");
        assert_eq!(json["refusal"]["key"], "memoryMiB.max");
    }

    /// Every committed example of the run state is what the types write, the schema admits and the
    /// scheme stores; together they show every kind of verdict and every case with no project name.
    #[test]
    fn the_run_state_fixtures_hold() {
        fn check<T>(doc: Document, text: &str) -> state::Envelope<T>
        where
            T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
        {
            let value: state::Envelope<T> = serde_json::from_str(text).unwrap();
            let json = round_trip(doc, &value);
            let committed: serde_json::Value = serde_json::from_str(text).unwrap();
            assert_eq!(json, committed);
            value.to_line().unwrap();
            value
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/run-state");
        let mut seen = std::collections::BTreeSet::new();
        for file in std::fs::read_dir(dir).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if name == "status.json" {
                continue; // A view over entries, checked beside `status::read`.
            }
            let text = std::fs::read_to_string(&path).unwrap();
            if name.starts_with("queue-") {
                let e = check::<state::QueueData>(Document::QueueEntry, &text);
                seen.insert(format!("held {}", e.data.held_since.is_some()));
            } else {
                let e = check::<state::JournalData>(Document::JournalEntry, &text);
                let v = &e.data.verdict;
                assert_eq!(v.enforced.is_some(), v.backend.is_some(), "{name}");
                assert_eq!(e.data.backend, v.backend, "{name}");
                seen.insert(format!("{:?}", v.verdict));
                seen.extend(e.data.unnamed.map(|u| u.as_str().to_owned()));
                seen.extend(e.data.omitted.map(|_| "omitted".to_owned()));
                seen.extend(e.sets.map(|_| "members".to_owned()));
                let files = e.data.files.unwrap_or_default();
                seen.extend(files.root.map(|_| "root".to_owned()));
                seen.extend(files.incomplete.map(|_| "incomplete".to_owned()));
            }
        }
        for want in [
            "held true",
            "held false",
            "Ok",
            "ExitNonzero",
            "Oom",
            "Timeout",
            "DiskLimit",
            "PidLimit",
            "Interrupted",
            "Refused",
            "inline-files",
            "unnamed-project",
            "unreadable-spec",
            "omitted",
            "members",
            "root",
            "incomplete",
        ] {
            assert!(seen.contains(want), "no fixture shows {want}");
        }
    }

    /// Class: an entry a later version wrote. A field added to any object at any depth passes the schema,
    /// and it and a new enum value are read and kept.
    #[test]
    fn an_entry_of_a_later_version_is_still_read() {
        fn add_everywhere(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(map) => {
                    map.values_mut().for_each(add_everywhere);
                    map.insert("later".into(), serde_json::json!(1));
                }
                serde_json::Value::Array(items) => items.iter_mut().for_each(add_everywhere),
                _ => {}
            }
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/run-state");
        for (doc, name) in [
            (Document::QueueEntry, "queue-holder.json"),
            (Document::JournalEntry, "journal-ok.json"),
            (
                Document::JournalEntry,
                "journal-refused-before-a-backend.json",
            ),
        ] {
            let text = std::fs::read_to_string(dir.join(name)).unwrap();
            let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
            add_everywhere(&mut json["data"]);
            let errors = schema_errors(&schema_of(doc), &json);
            assert!(errors.is_empty(), "{name}: {errors:?}");
            json["data"]["backend"] = serde_json::json!("a-later-backend");
            let stored: state::StoredEntry = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(&stored).unwrap(), json);
        }
    }

    #[test]
    fn a_new_entry_round_trips() {
        let run = RunContext::mint(Entry::Mcp, None, false);
        let verdict = Verdict::refused(Refusal::unkeyed("no"), None, None);
        round_trip(
            Document::JournalEntry,
            &JournalEntry::ended(&run, None, verdict),
        );
    }

    fn policy_text(edit: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut json = serde_json::to_value(Policy::default()).unwrap();
        edit(&mut json);
        json.to_string()
    }

    /// Policy text that is refused, and what the reason names.
    fn bad_policies() -> Vec<(String, &'static str)> {
        let repeated = policy_text(|_| {}).replacen('{', r#"{"masks":[],"#, 1);
        vec![
            ("{".into(), "not valid JSON"),
            (repeated, "duplicate field `masks`"),
            (
                policy_text(|p| p["memoryMiB"]["max"] = "big".into()),
                "/memoryMiB/max",
            ),
            (policy_text(|p| p["bogus"] = 1.into()), "bogus"),
            (
                policy_text(|p| p["queue"]["maxConcurrent"] = 0.into()),
                "queue.maxConcurrent",
            ),
        ]
    }

    #[test]
    fn a_bad_policy_is_refused_naming_what_is_wrong() {
        assert_eq!(check_policy(&policy_text(|_| {})), Ok(Policy::default()));
        for (text, names) in bad_policies() {
            let e = check_policy(&text).unwrap_err();
            assert_eq!(e.key.as_deref(), Some("policy"), "{text}");
            assert!(e.reason.contains(names), "{names}: {}", e.reason);
        }
    }

    /// A private data directory whose policy file holds `old`.
    fn data_with(old: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let data = data::create_layout(&t.path().join("d")).unwrap();
        let path = data::policy_path(&data);
        std::fs::write(&path, old).unwrap();
        (t, path)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names = crate::dirs::names_in(dir).unwrap();
        names.sort();
        names
    }

    fn chmod(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_policy_is_written_private_and_read_back() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, path) = data_with("old");
        let before = names(path.parent().unwrap());
        let text = policy_text(|p| p["memoryMiB"]["max"] = 4096.into());
        write_policy(&path, &text).unwrap();
        assert_eq!(
            read_policy(&path),
            Ok(PolicyText {
                text: text.clone(),
                refusal: None
            })
        );
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(names(path.parent().unwrap()), before);
        // One that is not there yet is created.
        std::fs::remove_file(&path).unwrap();
        write_policy(&path, &text).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn a_data_directory_that_is_a_link_is_written_as_it_is_read() {
        let (t, path) = data_with("old");
        let link = t.path().join("link");
        std::os::unix::fs::symlink(path.parent().unwrap(), &link).unwrap();
        let text = policy_text(|_| {});
        write_policy(&data::policy_path(&link), &text).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    /// Class: a write that is refused, for its text or its place, changes nothing on disk.
    #[test]
    fn a_refused_write_leaves_the_old_policy_and_no_other_file() {
        let (t, path) = data_with("old bytes\n");
        let dir = path.parent().unwrap().to_owned();
        let before = names(&dir);
        let refused = |path: &Path, text: &str, key: &str| {
            let e = write_policy(path, text).unwrap_err();
            assert_eq!(e.key.as_deref(), Some(key), "{}", e.reason);
            assert_eq!(names(&dir), before, "{}", e.reason);
        };
        let old = |path: &Path| assert_eq!(std::fs::read(path).unwrap(), b"old bytes\n");
        for (text, _) in bad_policies() {
            refused(&path, &text, "policy");
            old(&path);
        }
        let good = policy_text(|_| {});
        let large = format!("{good}{}", " ".repeat(1 << 20));
        refused(&path, &large, "policy");
        old(&path);
        for mode in [0o770, 0o702] {
            chmod(&dir, mode);
            refused(&path, &good, "setup");
            old(&path);
        }
        chmod(&dir, 0o700);
        chmod(&path, 0o620);
        refused(&path, &good, "setup");
        old(&path);
        refused(Path::new("policy.json"), &good, "setup");
        refused(&t.path().join("absent/policy.json"), &good, "setup");
        assert!(!t.path().join("absent").exists());

        // A link at the destination, under the policy's own name and under another.
        let kept = t.path().join("kept");
        std::fs::rename(&path, &kept).unwrap();
        chmod(&kept, 0o600);
        std::os::unix::fs::symlink(&kept, &path).unwrap();
        refused(&path, &good, "setup");
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, "x").unwrap();
        let other = dir.join("other.json");
        std::os::unix::fs::symlink(&kept, &other).unwrap();
        let e = write_policy(&other, &good).unwrap_err();
        assert_eq!(e.key.as_deref(), Some("policy"), "{}", e.reason);
        assert_eq!(std::fs::read_link(&other).unwrap(), kept);
        old(&kept);
    }

    #[test]
    fn a_policy_is_read_even_when_it_is_not_valid() {
        for (text, names) in bad_policies() {
            let (_t, path) = data_with(&text);
            let read = read_policy(&path).unwrap();
            assert_eq!(read.text, text);
            assert!(read.refusal.unwrap().reason.contains(names));
        }
    }

    #[test]
    fn a_policy_that_cannot_be_read_is_refused() {
        let (_t, path) = data_with("{}");
        let key = |path: &Path| read_policy(path).unwrap_err().key.unwrap();
        assert_eq!(key(&path.with_file_name("absent.json")), "setup");
        std::fs::write(&path, b"\xff").unwrap();
        assert_eq!(key(&path), "policy");
        std::fs::write(&path, vec![b' '; (1 << 20) + 1]).unwrap();
        assert_eq!(key(&path), "policy");
        std::fs::write(&path, "{}").unwrap();
        chmod(&path, 0o622);
        assert_eq!(key(&path), "policy");
        let link = path.with_file_name("link.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(key(&link), "policy");
    }
}
