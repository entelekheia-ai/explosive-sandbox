// SPDX-License-Identifier: Apache-2.0
//! The run spec a caller sends: the command, what to run it on, and the limits it asks for.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
}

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
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Working directory relative to the workdir root.
    pub cwd: Option<String>,
    /// Extra environment.
    #[serde(default)]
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

impl RunSpec {
    /// Checks the spec on its own, before any policy is read.
    ///
    /// Refuses (with `key: None`) when `argv` is empty, `project` is relative or has a `..`
    /// component, a `files` key or `cwd` is absolute or has a `..` component, or neither `project`
    /// nor `files` is given.
    pub fn check(&self) -> Result<(), Refusal> {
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
            check_relative("files key", key)?;
        }
        if let Some(cwd) = &self.cwd {
            check_relative("cwd", cwd)?;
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

    #[test]
    fn needs_project_or_files() {
        let mut s = base();
        s.project = None;
        assert_eq!(s.check().unwrap_err().key, None);
        s.files.insert("a.txt".into(), "x".into());
        assert!(s.check().is_ok());
    }
}
