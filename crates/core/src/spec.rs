// SPDX-License-Identifier: Apache-2.0
//! The run spec a caller sends: the command, what to run it on, and the limits it asks for.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use schemars::JsonSchema;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::certificate::check_text;
use crate::policy::Refusal;

/// A sandbox backend a run can be sent to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BackendId {
    /// Apple `container`: a lightweight VM with hard limits.
    AppleContainer,
    /// A signed native launcher on the host.
    MacosNative,
}

impl BackendId {
    /// The wire name, as it appears in JSON and in refusal reasons.
    pub fn as_str(self) -> &'static str {
        match self {
            BackendId::AppleContainer => "apple-container",
            BackendId::MacosNative => "macos-native",
        }
    }
}

/// How much network a run may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkProfile {
    /// No network at all.
    Offline,
    /// Outbound connections only.
    NetClient,
    /// Outbound connections and listening sockets.
    NetServer,
}

impl NetworkProfile {
    /// The wire name, as it appears in JSON and in refusal reasons.
    pub fn as_str(self) -> &'static str {
        match self {
            NetworkProfile::Offline => "offline",
            NetworkProfile::NetClient => "net-client",
            NetworkProfile::NetServer => "net-server",
        }
    }
}

/// The limits a spec asks for; `None` in any field means the policy's default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    /// Memory ceiling in MiB.
    #[serde(rename = "memoryMiB")]
    pub memory_mib: Option<u64>,
    /// Wall-clock timeout in milliseconds, enforced by the host.
    pub timeout_ms: Option<u64>,
    /// Cap on captured output, in bytes.
    pub output_bytes: Option<u64>,
    /// Cap on the number of processes.
    pub pids: Option<u32>,
    /// Number of CPUs.
    pub cpus: Option<u32>,
    /// Ceiling, in MiB of allocated size, on the run's writable directory; only the container
    /// backend enforces it, so `macos-native` refuses a spec that asks for it.
    #[serde(rename = "diskMiB")]
    pub disk_mib: Option<u64>,
    /// How `diskMiB` is enforced: `soft` (the host measures the run's clone and kills past the
    /// ceiling) or `hard` (the run works inside a disk image of that size, so the kernel refuses the
    /// write). Only `apple-container` offers `hard`. `None` means the policy's floor.
    pub disk: Option<DiskMode>,
}

/// How a disk ceiling is enforced. Ordered: `Hard` is stricter than `Soft`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum DiskMode {
    /// The host polls the run's APFS clone and kills the run past `diskMiB`.
    #[default]
    Soft,
    /// The run's directory is a per-run sparse APFS disk image of `diskMiB`; writes past it fail.
    Hard,
}

impl DiskMode {
    /// The value as it appears in JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            DiskMode::Soft => "soft",
            DiskMode::Hard => "hard",
        }
    }
}

/// The most characters of a [`RunSpec::description`].
pub const MAX_DESCRIPTION: usize = 120;

/// One command to run in a disposable sandbox.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunSpec {
    /// The command; never a shell string.
    #[schemars(length(min = 1))]
    pub argv: Vec<String>,
    /// Absolute host path to clone into the run's workdir.
    pub project: Option<PathBuf>,
    /// Inline files, relative path to content.
    #[serde(default, deserialize_with = "unique_keys")]
    pub files: BTreeMap<String, String>,
    /// Working directory relative to the workdir root.
    pub cwd: Option<String>,
    /// Extra environment.
    #[serde(default, deserialize_with = "unique_keys")]
    pub env: BTreeMap<String, String>,
    /// Backend to use; `None` is the policy's default.
    pub backend: Option<BackendId>,
    /// Network profile; `None` is `offline`.
    pub network: Option<NetworkProfile>,
    /// Container image; `None` is the policy's default.
    pub image: Option<String>,
    /// Requested limits.
    #[serde(default)]
    pub limits: Limits,
    /// What this run is for, in one plain sentence. The user sees it as yours: beside the command in the queue and the history, and
    /// alone when they are asked to let the run use a folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = MAX_DESCRIPTION))]
    pub description: Option<String>,
    /// Keep no text of this run in the journal, only sizes: no command, output, or changed files. The
    /// verdict returned is complete. `false` turns off nothing the user's settings turned on.
    #[serde(default)]
    pub secure: bool,
}

/// Deserializes a string map, failing on a repeated key: `BTreeMap` would keep the last value
/// silently, and a caller whose duplicate was dropped never knows which file or variable won.
fn unique_keys<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    struct Unique;
    impl<'de> Visitor<'de> for Unique {
        type Value = BTreeMap<String, String>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a map of strings")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((k, v)) = m.next_entry::<String, String>()? {
                if out.contains_key(&k) {
                    return Err(serde::de::Error::custom(format!("duplicate key `{k}`")));
                }
                out.insert(k, v);
            }
            Ok(out)
        }
    }
    d.deserialize_map(Unique)
}

impl RunSpec {
    /// Refuses a description that is blank, too long, or has a character that is not seen as it is.
    pub fn check_description(&self) -> Result<(), Refusal> {
        let text = self.description.as_deref();
        text.map_or(Ok(()), |text| check_text(text, MAX_DESCRIPTION))
            .map_err(|why| Refusal::unkeyed(format!("the description {why}")))
    }
}

fn has_parent_component(p: &Path) -> bool {
    p.components().any(|c| matches!(c, Component::ParentDir))
}

fn check_relative(what: &str, p: &str) -> Result<(), Refusal> {
    let path = Path::new(p);
    if path.is_absolute() || has_parent_component(path) {
        return Err(Refusal::unkeyed(format!(
            "{what} `{p}` must be a relative path without `..`"
        )));
    }
    Ok(())
}

fn check_no_nul(what: &str, s: &str) -> Result<(), Refusal> {
    if s.contains('\0') {
        return Err(Refusal::unkeyed(format!(
            "{what} must not contain a NUL byte"
        )));
    }
    Ok(())
}

/// The folder of a project where the test files of a run are put: a key of [`RunSpec::files`] below it is a test file.
pub const TESTS: &str = ".explosive-sandbox/tests";

/// Whether `path`, from the project's root, is below [`TESTS`] as that is written. The folder itself is not.
pub fn is_test(path: &str) -> bool {
    path.strip_prefix(TESTS)
        .is_some_and(|rest| rest.len() > 1 && rest.starts_with('/'))
}

/// Whether [`TESTS`] is on the way of `path`, from any root, in any spelling a disk that ignores case takes for it.
pub fn passes_tests(path: &str) -> bool {
    let steps: Vec<_> = path
        .split('/')
        .filter(|s| !matches!(*s, "" | "."))
        .collect();
    let place: Vec<_> = TESTS.split('/').map(folded).collect();
    let mut each = steps.windows(place.len());
    each.any(|steps| {
        steps
            .iter()
            .zip(&place)
            .all(|(step, name)| folded(step) == *name)
    })
}

/// Whether `path` is or is in a `.git`, in any spelling a disk that ignores case takes for it.
fn is_in_git(path: &str) -> bool {
    path.split('/').any(|step| folded(step) == ".git")
}

/// `name` as a disk that ignores case has it: a Mac's opens `package-lock.json` for one with a Kelvin sign or a long s in it too.
pub fn folded(name: &str) -> String {
    name.to_uppercase().to_lowercase()
}

/// A `files` key must be a non-empty relative path in normal form: only plain components, joined
/// by single `/`, so two keys name the same file only when they are equal strings.
fn check_files_key(key: &str) -> Result<(), Refusal> {
    check_relative("files key", key)?;
    let normal = !key.is_empty()
        && Path::new(key)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && Path::new(key)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
            == key;
    if !normal {
        return Err(Refusal::unkeyed(format!(
            "files key `{key}` must be a non-empty path in normal form (no `.`, `//` or trailing `/`)"
        )));
    }
    check_key_reaches(key)
}

/// Refuses a key in normal form that a disk that ignores case takes into a repository's `.git`, or to [`TESTS`] under
/// another spelling than that one.
fn check_key_reaches(key: &str) -> Result<(), Refusal> {
    // What `verify` leaves out of its answer: nothing of a spec may be written there.
    if is_in_git(key) {
        return Err(Refusal::unkeyed(format!(
            "files key `{key}` writes into a `.git` folder, which no answer about the run covers"
        )));
    }
    let mut steps = key.split('/');
    for place in TESTS.split('/') {
        let Some(step) = steps.next() else { break };
        if folded(step) != folded(place) {
            break;
        }
        if step != place {
            return Err(Refusal::unkeyed(format!(
                "files key `{key}` reaches for `{TESTS}/`, where test files go, under another spelling"
            )));
        }
    }
    Ok(())
}

impl RunSpec {
    /// Checks the spec on its own, before any policy is read.
    ///
    /// Refuses (with `key: None`) when `argv` is empty, `project` is relative or has a `..`
    /// component, a `files` key or `cwd` is absolute or has a `..` component, or neither `project`
    /// nor `files` is given; also when a `files` key is empty or not in normal form (`.`, `./a`,
    /// `a/`, `a//b`), a `files` key is a path prefix of another, any argv element, `files` key or
    /// content, `cwd`, `project` or env name/value holds a NUL, or an env name is empty or has `=`.
    /// A `files` key and `cwd` are refused too when a component is `.git` in any letter case, and a key when it starts with
    /// [`TESTS`], or with its first folder, spelled as a disk that ignores case also takes it.
    pub fn check(&self) -> Result<(), Refusal> {
        self.check_description()?;
        if self.argv.is_empty() {
            return Err(Refusal::unkeyed("argv must have at least one element"));
        }
        if let Some(project) = &self.project
            && (!project.is_absolute() || has_parent_component(project))
        {
            return Err(Refusal::unkeyed(format!(
                "project `{}` must be an absolute path without `..`",
                project.display()
            )));
        }
        for key in self.files.keys() {
            check_files_key(key)?;
        }
        // Sorted keys: a prefix of another key is always followed immediately by an extension.
        let keys: Vec<&String> = self.files.keys().collect();
        for (i, a) in keys.iter().enumerate() {
            if keys[i + 1..].iter().any(|b| {
                b.strip_prefix(a.as_str())
                    .is_some_and(|r| r.starts_with('/'))
            }) {
                return Err(Refusal::unkeyed(format!(
                    "files key `{a}` is a path prefix of another files key"
                )));
            }
        }
        if let Some(cwd) = &self.cwd {
            check_relative("cwd", cwd)?;
            // It is made when it is not there, and what is in a `.git` is left out of what `verify` answers.
            if is_in_git(cwd) {
                return Err(Refusal::unkeyed(format!(
                    "cwd `{cwd}` is in a `.git` folder, which no answer about the run covers"
                )));
            }
        }
        for a in &self.argv {
            check_no_nul("argv element", a)?;
        }
        for (k, v) in &self.files {
            check_no_nul("files key", k)?;
            check_no_nul("files content", v)?;
        }
        if let Some(cwd) = &self.cwd {
            check_no_nul("cwd", cwd)?;
        }
        if let Some(p) = &self.project {
            check_no_nul("project", &p.to_string_lossy())?;
        }
        for (k, v) in &self.env {
            if k.is_empty() || k.contains('=') {
                return Err(Refusal::unkeyed(format!(
                    "env name `{k}` must be non-empty and must not contain `=`"
                )));
            }
            check_no_nul("env name", k)?;
            check_no_nul("env value", v)?;
        }
        if self.project.is_none() && self.files.is_empty() {
            return Err(Refusal::unkeyed(
                "the spec needs `project`, `files`, or both",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> RunSpec {
        RunSpec {
            description: None,
            secure: false,
            argv: vec!["true".into()],
            project: Some("/tmp/p".into()),
            files: BTreeMap::new(),
            cwd: None,
            env: BTreeMap::new(),
            backend: None,
            network: None,
            image: None,
            limits: Limits::default(),
        }
    }

    #[test]
    fn valid_spec_passes() {
        assert!(base().check().is_ok());
    }

    #[test]
    fn empty_argv_refused() {
        let mut s = base();
        s.argv.clear();
        assert_eq!(s.check().unwrap_err().key, None);
    }

    #[test]
    fn relative_or_dotdot_project_refused() {
        for p in ["rel/p", "/allowed/../etc"] {
            let mut s = base();
            s.project = Some(p.into());
            assert_eq!(s.check().unwrap_err().key, None, "{p}");
        }
    }

    #[test]
    fn bad_files_key_or_cwd_refused() {
        for k in ["/abs", "../up", "a/../b"] {
            let mut s = base();
            s.files.insert(k.into(), "x".into());
            assert_eq!(s.check().unwrap_err().key, None, "{k}");
            let mut s = base();
            s.cwd = Some(k.into());
            assert_eq!(s.check().unwrap_err().key, None, "{k}");
        }
    }

    fn key_is_refused(key: &str) -> bool {
        let mut s = base();
        s.files.insert(key.into(), "x".into());
        s.check().is_err()
    }

    /// What is under `.git` is in no answer of `verify`, so no file of a spec goes there.
    #[test]
    fn a_files_key_into_git_in_any_case_is_refused() {
        for k in [
            ".git",
            ".git/x",
            "a/.git/x",
            "a/b/.GIT",
            ".Git/hooks/pre-commit",
            ".explosive-sandbox/.git/x",
            ".explosive-sandbox/tests/.git",
        ] {
            assert!(key_is_refused(k), "{k}");
        }
        for k in [".gitignore", ".github/x", "a.git", "git/x", ".git-x/y"] {
            assert!(!key_is_refused(k), "{k}");
        }
    }

    /// A folder that the stage makes for `cwd` in a `.git` is in no answer either, and can be a state to git.
    #[test]
    fn a_cwd_in_git_in_any_case_is_refused() {
        for (cwd, is) in [
            (".git", true),
            (".GIT/rebase-merge", true),
            ("a/.git/x", true),
            (".github", false),
            ("a", false),
        ] {
            let mut s = base();
            s.cwd = Some(cwd.into());
            assert_eq!(s.check().is_err(), is, "{cwd}");
        }
    }

    /// A disk that ignores case takes each of these for the place of the test files, so none of them may reach it.
    #[test]
    fn a_files_key_that_reaches_the_tests_under_another_spelling_is_refused() {
        for k in [
            ".Explosive-Sandbox",
            ".Explosive-Sandbox/tests/a",
            ".EXPLOSIVE-SANDBOX/other",
            ".explo\u{17f}ive-sandbox/tests/a",
            ".explosive-sandbox/Tests",
            ".explosive-sandbox/Tests/a",
            ".explosive-sandbox/te\u{17f}ts/a",
            ".explosive-sandbox/te\u{fb06}s/a",
            ".explosive-sandbox/te\u{fb05}s/a",
        ] {
            assert!(key_is_refused(k), "{k}");
        }
        for k in [
            ".explosive-sandbox/tests/a",
            ".explosive-sandbox/tests/Deep/A.sh",
            ".explosive-sandbox/tests",
            ".explosive-sandbox",
            ".explosive-sandbox/tests-2/a",
            ".explosive-sandbox/journal/x",
            ".explosive-sandbox-2/Tests/a",
            "src/.Explosive-Sandbox/Tests/a",
        ] {
            assert!(!key_is_refused(k), "{k}");
        }
    }

    /// A test file is below the place as it is written, and the place is not one.
    #[test]
    fn only_what_is_below_the_place_is_a_test() {
        assert!(is_test(".explosive-sandbox/tests/a"));
        assert!(is_test(".explosive-sandbox/tests/a/b"));
        for k in [
            ".explosive-sandbox/tests",
            ".explosive-sandbox/tests/",
            ".explosive-sandbox/tests-2/a",
            ".explosive-sandbox/Tests/a",
            "a/.explosive-sandbox/tests/a",
        ] {
            assert!(!is_test(k), "{k}");
        }
    }

    #[test]
    fn needs_project_or_files() {
        let mut s = base();
        s.project = None;
        assert_eq!(s.check().unwrap_err().key, None);
        s.files.insert("a.txt".into(), "x".into());
        assert!(s.check().is_ok());
    }

    #[test]
    fn non_normal_files_keys_refused() {
        for k in ["", ".", "./a", "a/", "a//b", "a/./b"] {
            let mut s = base();
            s.files.insert(k.into(), "x".into());
            assert_eq!(s.check().unwrap_err().key, None, "{k:?}");
        }
    }

    #[test]
    fn files_key_that_prefixes_another_refused() {
        let mut s = base();
        s.files.insert("a".into(), "x".into());
        s.files.insert("a/b".into(), "y".into());
        assert_eq!(s.check().unwrap_err().key, None);
        let mut s = base();
        s.files.insert("a".into(), "x".into());
        s.files.insert("ab".into(), "y".into());
        assert!(s.check().is_ok());
    }

    type Mutation = Box<dyn Fn(&mut RunSpec)>;

    #[test]
    fn nul_refused_everywhere() {
        let nul = "a\0b";
        let cases: Vec<Mutation> = vec![
            Box::new(|s| s.argv.push(nul.into())),
            Box::new(|s| {
                s.files.insert(nul.into(), "x".into());
            }),
            Box::new(|s| {
                s.files.insert("ok".into(), nul.into());
            }),
            Box::new(|s| s.cwd = Some(nul.into())),
            Box::new(|s| s.project = Some(nul.into())),
            Box::new(|s| {
                s.env.insert(nul.into(), "v".into());
            }),
            Box::new(|s| {
                s.env.insert("K".into(), nul.into());
            }),
        ];
        for (i, f) in cases.iter().enumerate() {
            let mut s = base();
            f(&mut s);
            assert_eq!(s.check().unwrap_err().key, None, "case {i}");
        }
    }

    #[test]
    fn bad_env_names_refused() {
        for k in ["", "A=B", "=X"] {
            let mut s = base();
            s.env.insert(k.into(), "v".into());
            assert_eq!(s.check().unwrap_err().key, None, "{k:?}");
        }
        let mut s = base();
        s.env.insert("A".into(), "b=c".into());
        assert!(s.check().is_ok());
    }
}
