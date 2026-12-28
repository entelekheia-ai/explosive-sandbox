// SPDX-License-Identifier: Apache-2.0
//! The user's policy file and the tighten-only merge of a run spec into it.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::spec::{BackendId, DiskMode, NetworkProfile, RunSpec};

/// Why a run or a policy was refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Refusal {
    /// The policy key the request exceeded, or a pseudo-key (`policy`, `setup`); `None` when the
    /// refusal is not about a policy key.
    pub key: Option<String>,
    /// One human sentence naming the requested and the allowed value.
    pub reason: String,
}

impl Refusal {
    /// A refusal that names no policy key.
    pub fn unkeyed(reason: impl Into<String>) -> Self {
        Refusal {
            key: None,
            reason: reason.into(),
        }
    }

    /// A refusal naming the policy key that was exceeded.
    pub fn keyed(key: &str, reason: impl Into<String>) -> Self {
        Refusal {
            key: Some(key.to_string()),
            reason: reason.into(),
        }
    }
}

/// The most bytes of a policy file that is adopted, read for editing or written.
pub const MAX_POLICY_BYTES: u64 = 1 << 20;

/// A default and the ceiling a caller may not exceed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Bound<T> {
    /// Value used when the spec names none.
    pub default: T,
    /// Largest value a spec may request.
    pub max: T,
}

/// Which backends are allowed and which is the default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Backends {
    /// Backend used when the spec names none; must be in `allowed`.
    pub default: BackendId,
    /// Backends a spec may name.
    pub allowed: Vec<BackendId>,
}

/// Which images are allowed and which is the default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Images {
    /// Image used when the spec names none; must be in `allowed`.
    pub default: String,
    /// Images a spec may name.
    pub allowed: Vec<String>,
}

/// The queue's admission budget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QueuePolicy {
    /// Total memory, in MiB, that concurrent runs may hold.
    #[serde(rename = "memoryBudgetMiB")]
    pub memory_budget_mib: u64,
    /// The most runs at work at once, a limit below the one the machine gives: four, and fewer with little memory or few processors.
    /// That one applies alone when this is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent: Option<u32>,
}

/// The user's policy file. Caller input can only tighten it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    /// Memory limits in MiB.
    #[serde(rename = "memoryMiB")]
    pub memory_mib: Bound<u64>,
    /// Timeout limits in milliseconds.
    pub timeout_ms: Bound<u64>,
    /// Output cap limits in bytes.
    pub output_bytes: Bound<u64>,
    /// Process count limits.
    pub pids: Bound<u32>,
    /// CPU count limits.
    pub cpus: Bound<u32>,
    /// Limits, in MiB of allocated size, on a run's writable directory (the container's `/work`).
    /// Absent in a policy file written before the key existed: the default below applies.
    #[serde(rename = "diskMiB", default = "default_disk_mib")]
    pub disk_mib: Bound<u64>,
    /// Allowed backends.
    pub backends: Backends,
    /// Allowed network profiles.
    pub networks: Vec<NetworkProfile>,
    /// Allowed images.
    pub images: Images,
    /// A `project` is admitted, for every backend, only under one of these absolute paths. Empty by
    /// default: no project is admitted until the user names a directory.
    #[serde(default)]
    pub project_paths: Vec<PathBuf>,
    /// `macos-native` is allowed only for a `project` under one of these, which must also be under
    /// `projectPaths`.
    pub native_paths: Vec<PathBuf>,
    /// Globs relative to the project root; every file or directory they match is removed from the
    /// clone before anything runs (`.env`, `.env.*`, `**/*.pem`). `*` and `?` do not cross a `/`.
    #[serde(default)]
    pub masks: Vec<String>,
    /// Queue admission budget.
    pub queue: QueuePolicy,
    /// Whether a run may start the container system when it is stopped. Absent in a policy file
    /// written before the key existed: `refuse`.
    #[serde(default)]
    pub container_service: ContainerService,
    /// Whether a comparison may ask npm's registry, crates.io and the git hosts of Swift packages about a run's packages, which tells the first two their names and versions, and each host the address of the repository. Written only when it is not `allow`: a version that does not know the key refuses every run of a policy that has it.
    #[serde(default, skip_serializing_if = "VerifyNetwork::is_default")]
    pub verify_network: VerifyNetwork,
    /// The weakest disk enforcement a run may get: a spec may ask for `hard` under a `soft` floor,
    /// never for `soft` under a `hard` one. Absent in a policy file written before the key existed:
    /// `soft`.
    #[serde(default)]
    pub disk: DiskMode,
}

/// Whether the `apple-container` backend may start a stopped container system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ContainerService {
    /// A stopped system is a refusal naming `containerService`, and whoever can ask the user may start it and run again.
    #[default]
    Refuse,
    /// A stopped system is started with `container system start --disable-kernel-install`.
    Start,
    /// A stopped system is a refusal, and nobody is asked. Versions before the app refuse a policy that says so.
    Never,
}

/// Whether a comparison may use the network. One that may not is made all the same, with what the caches of this machine and the commit's lockfile say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum VerifyNetwork {
    /// One asked for on the command line may, since the command is the user's own. One a tool asked for may once the user said yes to
    /// it, which only what starts the run for the tool can say.
    #[default]
    Ask,
    /// It may.
    Allow,
    /// It may not, whoever asks.
    Never,
}

impl VerifyNetwork {
    fn is_default(&self) -> bool {
        *self == VerifyNetwork::default()
    }
}

/// The environment variable the plugin sets from its `container_service` setting.
pub const CONTAINER_SERVICE_ENV: &str = "EXPLOSIVE_SANDBOX_CONTAINER_SERVICE";

impl ContainerService {
    /// The value a run uses: `Start` only when the policy and `env` both say `start`, and `Never` when the policy says so. `env` of
    /// `None` or an empty string is absent, so the policy alone decides.
    ///
    /// Refuses, naming `EXPLOSIVE_SANDBOX_CONTAINER_SERVICE`, a present value other than `refuse` or
    /// `start`, even when the policy already says `refuse`.
    pub fn resolve(policy: Self, env: Option<&str>) -> Result<Self, Refusal> {
        let from_env = match env {
            None | Some("") => return Ok(policy),
            Some("refuse") => Self::Refuse,
            Some("start") => Self::Start,
            Some(other) => {
                return Err(Refusal::unkeyed(format!(
                    "{CONTAINER_SERVICE_ENV} is {other:?}: expected `refuse` or `start`"
                )));
            }
        };
        Ok(match (policy, from_env) {
            (Self::Never, _) => Self::Never,
            (Self::Start, Self::Start) => Self::Start,
            _ => Self::Refuse,
        })
    }

    /// [`ContainerService::resolve`] for `policy` and the process environment. A value that is not
    /// valid Unicode is refused like any other unknown value.
    pub fn effective(policy: &Policy) -> Result<Self, Refusal> {
        match std::env::var(CONTAINER_SERVICE_ENV) {
            Ok(v) => Self::resolve(policy.container_service, Some(&v)),
            Err(std::env::VarError::NotPresent) => Ok(policy.container_service),
            Err(std::env::VarError::NotUnicode(_)) => {
                Self::resolve(policy.container_service, Some("<not unicode>"))
            }
        }
    }
}

/// The disk enforcement a run gets: the spec's request when it is at least the policy's floor, the
/// floor when the spec asks for none. A request weaker than the floor is refused naming `disk`.
fn disk_mode(asked: Option<DiskMode>, floor: DiskMode) -> Result<DiskMode, Refusal> {
    match asked {
        None => Ok(floor),
        Some(m) if m >= floor => Ok(m),
        Some(m) => Err(Refusal::keyed(
            "disk",
            format!(
                "disk {} requested; the policy requires at least {}",
                m.as_str(),
                floor.as_str()
            ),
        )),
    }
}

/// The default `diskMiB` bound: 2 GiB holds an ordinary project, since the clone's own size counts,
/// plus what a build writes; the 8 GiB max leaves a loose policy well under a laptop's free space.
fn default_disk_mib() -> Bound<u64> {
    Bound {
        default: 2048,
        max: 8192,
    }
}

impl Default for Policy {
    /// The safe default that `setup` writes: offline, one container backend, small limits.
    fn default() -> Self {
        Policy {
            memory_mib: Bound {
                default: 512,
                max: 2048,
            },
            timeout_ms: Bound {
                default: 30_000,
                max: 300_000,
            },
            output_bytes: Bound {
                default: 1 << 20,
                max: 8 << 20,
            },
            pids: Bound {
                default: 256,
                max: 1024,
            },
            cpus: Bound { default: 2, max: 4 },
            disk_mib: default_disk_mib(),
            backends: Backends {
                default: BackendId::AppleContainer,
                allowed: vec![BackendId::AppleContainer],
            },
            networks: vec![NetworkProfile::Offline],
            images: Images {
                default: "alpine".into(),
                allowed: vec!["alpine".into()],
            },
            project_paths: Vec::new(),
            native_paths: Vec::new(),
            masks: Vec::new(),
            queue: QueuePolicy {
                memory_budget_mib: 4096,
                max_concurrent: None,
            },
            container_service: ContainerService::Refuse,
            verify_network: VerifyNetwork::Ask,
            disk: DiskMode::Soft,
        }
    }
}

/// Compiles one `masks` glob; the error says what is wrong with it. A mask is relative to the project
/// root, matched against the whole relative path, so a bare name (`.env`) matches only at the root.
///
/// The mask is normalised before it is compiled, so what the policy file spells and what the stage
/// matches are one pattern: leading `./` components, a trailing `/` and doubled `/` are dropped
/// (`secrets/`, `./id_rsa` and `a//b` mean `secrets`, `id_rsa` and `a/b`). Refused: an empty mask, an
/// absolute one, one that normalises to nothing, one with a `..` component (it can never match) or
/// one with a `.` component left after the leading ones (it would match nothing, silently), and an
/// invalid glob.
pub fn compile_mask(mask: &str) -> Result<glob::Pattern, String> {
    if mask.is_empty() || Path::new(mask).is_absolute() {
        return Err("must be a non-empty path relative to the project root".into());
    }
    let mut rest = mask;
    while let Some(r) = rest.strip_prefix("./") {
        rest = r.trim_start_matches('/');
    }
    let parts: Vec<&str> = rest.split('/').filter(|c| !c.is_empty()).collect();
    if parts.is_empty() {
        return Err("must name a path below the project root".into());
    }
    if parts.contains(&"..") {
        return Err("must not contain a `..` component".into());
    }
    if parts.contains(&".") {
        return Err("must not contain a `.` component (only a leading `./` is dropped)".into());
    }
    glob::Pattern::new(&parts.join("/")).map_err(|e| format!("is not a valid glob: {e}"))
}

/// A refusal with key `policy`.
pub(crate) fn bad_policy(reason: impl Into<String>) -> Refusal {
    Refusal::keyed("policy", reason)
}

/// The refusal of a policy file that does not exist, with key `setup`.
pub(crate) fn no_policy(path: &Path) -> Refusal {
    Refusal::keyed(
        "setup",
        format!("no policy file at {}: `setup` has not run", path.display()),
    )
}

fn check_bound<T: PartialOrd + Default + Display>(name: &str, b: &Bound<T>) -> Result<(), Refusal> {
    let zero = T::default();
    if b.default == zero || b.max == zero {
        return Err(bad_policy(format!(
            "{name}: default ({}) and max ({}) must be above zero",
            b.default, b.max
        )));
    }
    if b.default > b.max {
        return Err(bad_policy(format!(
            "{name}: default ({}) exceeds max ({})",
            b.default, b.max
        )));
    }
    Ok(())
}

impl Policy {
    /// The keys that leave something to the user's word, for one who can ask for it: what a run would be refused, or do without,
    /// unless the user says yes.
    pub fn asks(&self) -> Vec<&'static str> {
        let service = ContainerService::effective(self) == Ok(ContainerService::Refuse);
        let network = self.verify_network == VerifyNetwork::Ask;
        [("containerService", service), ("verifyNetwork", network)]
            .into_iter()
            .filter_map(|(key, is_open)| is_open.then_some(key))
            .collect()
    }

    /// Whether `real`, a canonical path, is under one of [`project_paths`](Policy::project_paths), compared by path
    /// component after the links of each entry are resolved. An entry that does not exist holds nothing.
    pub fn admits_project(&self, real: &Path) -> bool {
        under_any(real, &self.project_paths)
    }

    /// Reads and validates the policy file at `path`.
    ///
    /// Refuses with key `setup` when the file does not exist (`setup` has not run), with key
    /// `policy` when it is unreadable, not valid JSON for this schema, or internally inconsistent:
    /// a `Bound` with `default > max` or a zero, `backends.default` outside `backends.allowed`,
    /// `images.default` outside `images.allowed`, empty `networks`, or `memoryMiB.default` above
    /// `queue.memoryBudgetMiB`, a non-absolute `projectPaths` or `nativePaths` entry, a `masks` entry
    /// that is not a valid glob, is absolute or has a `..` component, or `queue.maxConcurrent` of zero.
    /// The reason names the field.
    pub fn load(path: &Path) -> Result<Policy, Refusal> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(no_policy(path));
            }
            Err(e) => return Err(bad_policy(format!("cannot read {}: {e}", path.display()))),
        };
        let policy: Policy = serde_json::from_str(&text)
            .map_err(|e| {
                let e = e.to_string();
                // Passing over what is not known could drop a limit the user set.
                let newer = e.starts_with("unknown field") || e.starts_with("unknown variant");
                let hint = match newer {
                    true => "; if a newer version of explosive-sandbox wrote it, restart this session to use that version",
                    false => "",
                };
                bad_policy(format!("{} is not a valid policy: {e}{hint}", path.display()))
            })?;
        policy.validate()?;
        Ok(policy)
    }

    /// Checks the policy's internal consistency; see [`Policy::load`] for the rules.
    pub fn validate(&self) -> Result<(), Refusal> {
        check_bound("memoryMiB", &self.memory_mib)?;
        check_bound("timeoutMs", &self.timeout_ms)?;
        check_bound("outputBytes", &self.output_bytes)?;
        check_bound("pids", &self.pids)?;
        check_bound("cpus", &self.cpus)?;
        check_bound("diskMiB", &self.disk_mib)?;
        if !self.backends.allowed.contains(&self.backends.default) {
            return Err(bad_policy(format!(
                "backends.default ({}) is not in backends.allowed",
                self.backends.default.as_str()
            )));
        }
        if !self.images.allowed.contains(&self.images.default) {
            return Err(bad_policy(format!(
                "images.default ({}) is not in images.allowed",
                self.images.default
            )));
        }
        if let Some(p) = self.native_paths.iter().find(|p| !p.is_absolute()) {
            return Err(bad_policy(format!(
                "nativePaths entry {} must be an absolute path",
                p.display()
            )));
        }
        if let Some(p) = self.project_paths.iter().find(|p| !p.is_absolute()) {
            return Err(bad_policy(format!(
                "projectPaths entry {} must be an absolute path",
                p.display()
            )));
        }
        for m in &self.masks {
            compile_mask(m).map_err(|why| bad_policy(format!("masks entry {m:?} {why}")))?;
        }
        if self.queue.max_concurrent == Some(0) {
            return Err(bad_policy("queue.maxConcurrent must be above zero"));
        }
        if self.networks.is_empty() {
            return Err(bad_policy("networks must allow at least one profile"));
        }
        if self.memory_mib.default > self.queue.memory_budget_mib {
            return Err(bad_policy(format!(
                "memoryMiB.default ({}) exceeds queue.memoryBudgetMiB ({})",
                self.memory_mib.default, self.queue.memory_budget_mib
            )));
        }
        Ok(())
    }
}

/// The limits of a run after the policy's defaults were applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolvedLimits {
    /// Memory ceiling in MiB.
    #[serde(rename = "memoryMiB")]
    pub memory_mib: u64,
    /// Timeout in milliseconds.
    pub timeout_ms: u64,
    /// Output cap in bytes.
    pub output_bytes: u64,
    /// Process cap.
    pub pids: u32,
    /// CPU count.
    pub cpus: u32,
    /// Ceiling in MiB on the allocated size of the run's writable directory.
    #[serde(rename = "diskMiB")]
    pub disk_mib: u64,
    /// How `diskMiB` is enforced for this run: the spec's request, or the policy's floor.
    pub disk: DiskMode,
}

/// A spec with every policy-governed `Option` filled.
///
/// `project` and `cwd` stay optional because `None` is meaningful for them; `image` is `None`
/// only for the `macos-native` backend, which has no image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolvedRun {
    /// The command.
    pub argv: Vec<String>,
    /// Host path to clone, if any.
    pub project: Option<PathBuf>,
    /// Inline files.
    pub files: BTreeMap<String, String>,
    /// Working directory relative to the workdir root.
    pub cwd: Option<String>,
    /// Extra environment.
    pub env: BTreeMap<String, String>,
    /// The backend chosen.
    pub backend: BackendId,
    /// The network profile chosen.
    pub network: NetworkProfile,
    /// The container image, `None` for `macos-native`.
    pub image: Option<String>,
    /// Final limits.
    pub limits: ResolvedLimits,
}

fn limit<T: Copy + PartialOrd + Default + Display>(
    key: &str,
    requested: Option<T>,
    b: &Bound<T>,
) -> Result<T, Refusal> {
    let Some(v) = requested else {
        return Ok(b.default);
    };
    if v == T::default() {
        return Err(Refusal::keyed(
            &format!("{key}.max"),
            format!(
                "{key} of 0 requested; it must be above zero (policy max {})",
                b.max
            ),
        ));
    }
    if v > b.max {
        return Err(Refusal::keyed(
            &format!("{key}.max"),
            format!(
                "{key} of {v} requested; the policy allows at most {}",
                b.max
            ),
        ));
    }
    Ok(v)
}

fn list<T: Display>(items: &[T]) -> String {
    items
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Merges a spec into the policy, tighten-only.
///
/// A `None` takes the policy default. A request above the policy is refused, never clamped, with
/// the offending policy key: `<limit>.max` (also for a zero), `backends.allowed`, `nativePaths`,
/// `networks`, `images.allowed`, `image` (an image with `macos-native`) or
/// `queue.memoryBudgetMiB`, `pids`, `cpus` or `diskMiB` (asked of `macos-native`, which enforces none), or
/// `projectPaths` (a `project` outside every `projectPaths` entry, for
/// every backend; the empty default admits none). A `project` that does not exist is refused with
/// `key: None`. The
/// resolved `project` is the canonical path, for every backend. Assumes `spec.check()` passed and the policy was validated by [`Policy::load`].
pub fn resolve(spec: &RunSpec, policy: &Policy) -> Result<ResolvedRun, Refusal> {
    let limits = ResolvedLimits {
        memory_mib: limit("memoryMiB", spec.limits.memory_mib, &policy.memory_mib)?,
        timeout_ms: limit("timeoutMs", spec.limits.timeout_ms, &policy.timeout_ms)?,
        output_bytes: limit(
            "outputBytes",
            spec.limits.output_bytes,
            &policy.output_bytes,
        )?,
        pids: limit("pids", spec.limits.pids, &policy.pids)?,
        cpus: limit("cpus", spec.limits.cpus, &policy.cpus)?,
        disk_mib: limit("diskMiB", spec.limits.disk_mib, &policy.disk_mib)?,
        disk: disk_mode(spec.limits.disk, policy.disk)?,
    };
    if limits.memory_mib > policy.queue.memory_budget_mib {
        return Err(Refusal::keyed(
            "queue.memoryBudgetMiB",
            format!(
                "memoryMiB of {} requested; the queue budget is {} and the run could never be scheduled",
                limits.memory_mib, policy.queue.memory_budget_mib
            ),
        ));
    }

    let backend = spec.backend.unwrap_or(policy.backends.default);
    if !policy.backends.allowed.contains(&backend) {
        return Err(Refusal::keyed(
            "backends.allowed",
            format!(
                "backend {} requested; the policy allows: {}",
                backend.as_str(),
                list(
                    &policy
                        .backends
                        .allowed
                        .iter()
                        .map(|b| b.as_str())
                        .collect::<Vec<_>>()
                )
            ),
        ));
    }

    // A limit the caller asked for and the backend cannot enforce is refused, never run without it
    // (AGENTS.md: refuse, never fall back). The policy's defaults still apply silently: they are the
    // user's own, and the verdict's `enforced` says what held.
    if backend == BackendId::MacosNative {
        for (key, asked) in [
            ("pids", spec.limits.pids.is_some()),
            ("cpus", spec.limits.cpus.is_some()),
            ("diskMiB", spec.limits.disk_mib.is_some()),
            (
                "disk",
                spec.limits.disk.is_some() || limits.disk == DiskMode::Hard,
            ),
        ] {
            if asked {
                return Err(Refusal::keyed(
                    key,
                    format!("{key} requested; macos-native cannot enforce it (it reports none)"),
                ));
            }
        }
    }

    let network = spec.network.unwrap_or(NetworkProfile::Offline);
    if !policy.networks.contains(&network) {
        let subject = if spec.network.is_none() {
            format!(
                "network {} (the default) is not allowed by networks",
                network.as_str()
            )
        } else {
            format!("network {} requested", network.as_str())
        };
        return Err(Refusal::keyed(
            "networks",
            format!(
                "{subject}; the policy allows: {}",
                list(
                    &policy
                        .networks
                        .iter()
                        .map(|n| n.as_str())
                        .collect::<Vec<_>>()
                )
            ),
        ));
    }

    let mut project = spec.project.clone();
    if let Some(p) = &spec.project {
        project = Some(check_project_admitted(p, policy)?);
    }
    let image = match backend {
        BackendId::MacosNative => {
            project = Some(check_native_project(spec, policy)?);
            if let Some(image) = &spec.image {
                return Err(Refusal::keyed(
                    "image",
                    format!("image {image} requested; macos-native runs take no image"),
                ));
            }
            None
        }
        BackendId::AppleContainer => {
            let image = spec
                .image
                .clone()
                .unwrap_or_else(|| policy.images.default.clone());
            if !policy.images.allowed.contains(&image) {
                return Err(Refusal::keyed(
                    "images.allowed",
                    format!(
                        "image {image} requested; the policy allows: {}",
                        list(&policy.images.allowed)
                    ),
                ));
            }
            Some(image)
        }
    };

    Ok(ResolvedRun {
        argv: spec.argv.clone(),
        project,
        files: spec.files.clone(),
        cwd: spec.cwd.clone(),
        env: spec.env.clone(),
        backend,
        network,
        image,
        limits,
    })
}

/// Canonicalizes a `project`; refuses with `key: None` when it cannot be resolved.
fn canonical_project(project: &Path) -> Result<PathBuf, Refusal> {
    std::fs::canonicalize(project).map_err(|e| {
        Refusal::unkeyed(format!(
            "project {} cannot be resolved: {e}",
            project.display()
        ))
    })
}

/// A `project` must be under a `projectPaths` entry, compared like `nativePaths`: canonicalized on both
/// sides and by path component. Returns the canonical path it checked.
fn check_project_admitted(project: &Path, policy: &Policy) -> Result<PathBuf, Refusal> {
    let real = canonical_project(project)?;
    if policy.admits_project(&real) {
        return Ok(real);
    }
    Err(Refusal::keyed(
        "projectPaths",
        format!(
            "project {} is not under an allowed path; the policy admits projects only under: {}",
            real.display(),
            if policy.project_paths.is_empty() {
                "(none: projectPaths is empty)".to_string()
            } else {
                list(
                    &policy
                        .project_paths
                        .iter()
                        .map(|p| p.display())
                        .collect::<Vec<_>>(),
                )
            }
        ),
    ))
}

/// Whether `real` (canonical) is under one of `allowed`; an allowed path that does not exist cannot
/// contain anything, so it is skipped.
fn under_any(real: &Path, allowed: &[PathBuf]) -> bool {
    allowed
        .iter()
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .any(|a| real.starts_with(a))
}

/// `macos-native` needs a `project` under a `nativePaths` entry, compared after canonicalizing
/// both sides and by path component, so a symlink cannot lead out and `/a/bc` is not under `/a/b`.
///
/// Returns the canonical path it checked, so the backend uses that path and not the symlink the
/// caller named.
fn check_native_project(spec: &RunSpec, policy: &Policy) -> Result<PathBuf, Refusal> {
    let outside = |what: String| {
        Refusal::keyed(
            "nativePaths",
            format!(
                "{what}; macos-native is allowed only under: {}",
                if policy.native_paths.is_empty() {
                    "(none: nativePaths is empty)".to_string()
                } else {
                    list(
                        &policy
                            .native_paths
                            .iter()
                            .map(|p| p.display())
                            .collect::<Vec<_>>(),
                    )
                }
            ),
        )
    };
    let Some(project) = &spec.project else {
        return Err(outside("macos-native requires a `project`".into()));
    };
    let real = canonical_project(project)?;
    if under_any(&real, &policy.native_paths) {
        Ok(real)
    } else {
        Err(outside(format!(
            "project {} is not under an allowed path",
            real.display()
        )))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn container_service_resolves_to_the_stricter_source() {
        use ContainerService::{Never, Refuse, Start};
        for (policy, env, want) in [
            (Refuse, None, Refuse),
            (Refuse, Some(""), Refuse),
            (Refuse, Some("refuse"), Refuse),
            (Refuse, Some("start"), Refuse),
            (Start, None, Start),
            (Start, Some(""), Start),
            (Start, Some("refuse"), Refuse),
            (Start, Some("start"), Start),
            (Never, None, Never),
            (Never, Some("start"), Never),
            (Never, Some("refuse"), Never),
        ] {
            assert_eq!(
                ContainerService::resolve(policy, env),
                Ok(want),
                "{policy:?} {env:?}"
            );
        }
        for policy in [Refuse, Start, Never] {
            let r = ContainerService::resolve(policy, Some("Start")).unwrap_err();
            assert!(r.reason.contains(CONTAINER_SERVICE_ENV), "{r:?}");
        }
    }

    #[test]
    fn a_spec_may_ask_for_a_harder_disk_mode_but_never_a_softer_one() {
        use DiskMode::{Hard, Soft};
        assert_eq!(disk_mode(None, Soft), Ok(Soft));
        assert_eq!(disk_mode(None, Hard), Ok(Hard));
        assert_eq!(disk_mode(Some(Hard), Soft), Ok(Hard));
        assert_eq!(disk_mode(Some(Hard), Hard), Ok(Hard));
        let r = disk_mode(Some(Soft), Hard).unwrap_err();
        assert_eq!(r.key.as_deref(), Some("disk"), "{r:?}");
    }

    #[test]
    fn macos_native_refuses_a_hard_disk_from_the_spec_or_the_floor() {
        let mut p = Policy::default();
        p.backends.allowed.push(BackendId::MacosNative);
        let mut s = spec();
        s.backend = Some(BackendId::MacosNative);
        s.limits.disk = Some(DiskMode::Hard);
        assert_eq!(resolve(&s, &p).unwrap_err().key.as_deref(), Some("disk"));
        s.limits.disk = None;
        p.disk = DiskMode::Hard;
        assert_eq!(resolve(&s, &p).unwrap_err().key.as_deref(), Some("disk"));
    }

    /// Native enforces no disk ceiling at all, so an explicit `soft` is refused as `diskMiB` is,
    /// rather than accepted and echoed back as `soft`; the default floor still applies silently.
    #[test]
    fn macos_native_refuses_any_explicit_disk_mode() {
        let mut p = Policy::default();
        p.backends.allowed.push(BackendId::MacosNative);
        let mut s = spec();
        s.backend = Some(BackendId::MacosNative);
        s.limits.disk = Some(DiskMode::Soft);
        assert_eq!(resolve(&s, &p).unwrap_err().key.as_deref(), Some("disk"));
        s.limits.disk = None;
        assert_ne!(
            resolve(&s, &p).err().and_then(|r| r.key).as_deref(),
            Some("disk")
        );
    }

    #[test]
    fn container_service_defaults_to_refuse_and_is_in_the_schema() {
        let mut v = serde_json::to_value(Policy::default()).unwrap();
        v.as_object_mut().unwrap().remove("containerService");
        let p: Policy = serde_json::from_value(v).unwrap();
        assert_eq!(p.container_service, ContainerService::Refuse);
        let schema = serde_json::to_string(&schemars::schema_for!(Policy)).unwrap();
        assert!(schema.contains("containerService"), "{schema}");
        let p: Policy = serde_json::from_value(
            serde_json::json!({"containerService": "start"})
                .as_object()
                .unwrap()
                .iter()
                .fold(
                    serde_json::to_value(Policy::default()).unwrap(),
                    |mut acc, (k, v)| {
                        acc[k] = v.clone();
                        acc
                    },
                ),
        )
        .unwrap();
        assert_eq!(p.container_service, ContainerService::Start);
    }

    use super::*;
    use crate::spec::Limits;

    fn spec() -> RunSpec {
        RunSpec {
            secure: false,
            argv: vec!["true".into()],
            project: None,
            files: BTreeMap::from([("a.txt".to_string(), "x".to_string())]),
            cwd: None,
            env: BTreeMap::new(),
            backend: None,
            network: None,
            image: None,
            limits: Limits::default(),
        }
    }

    fn key(r: Result<ResolvedRun, Refusal>) -> Option<String> {
        r.unwrap_err().key
    }

    #[test]
    fn empty_spec_gets_every_default() {
        let p = Policy::default();
        let r = resolve(&spec(), &p).unwrap();
        assert_eq!(r.limits.memory_mib, 512);
        assert_eq!(r.limits.timeout_ms, 30_000);
        assert_eq!(r.limits.output_bytes, 1 << 20);
        assert_eq!(r.limits.pids, 256);
        assert_eq!(r.limits.cpus, 2);
        assert_eq!(r.limits.disk_mib, 2048);
        assert_eq!(r.backend, BackendId::AppleContainer);
        assert_eq!(r.network, NetworkProfile::Offline);
        assert_eq!(r.image.as_deref(), Some("alpine"));
    }

    #[test]
    fn limit_above_max_or_zero_refused_with_key() {
        let p = Policy::default();
        type Set = fn(&mut Limits, u64);
        let cases: [(&str, Set); 6] = [
            ("memoryMiB.max", |l, v| l.memory_mib = Some(v)),
            ("timeoutMs.max", |l, v| l.timeout_ms = Some(v)),
            ("outputBytes.max", |l, v| l.output_bytes = Some(v)),
            ("pids.max", |l, v| l.pids = Some(v as u32)),
            ("cpus.max", |l, v| l.cpus = Some(v as u32)),
            ("diskMiB.max", |l, v| l.disk_mib = Some(v)),
        ];
        for (k, set) in cases {
            for v in [0, 100_000_000] {
                let mut s = spec();
                set(&mut s.limits, v);
                assert_eq!(key(resolve(&s, &p)), Some(k.to_string()), "{k}={v}");
            }
        }
    }

    #[test]
    fn a_spec_may_tighten_disk_mib_but_never_loosen_it() {
        let p = Policy::default();
        let mut s = spec();
        s.limits.disk_mib = Some(128);
        assert_eq!(resolve(&s, &p).unwrap().limits.disk_mib, 128);
        s.limits.disk_mib = Some(p.disk_mib.max + 1);
        let r = resolve(&s, &p).unwrap_err();
        assert_eq!(r.key.as_deref(), Some("diskMiB.max"), "{r:?}");
        // A policy that lowers the max binds a spec that fits the stock one.
        let tight = Policy {
            disk_mib: Bound {
                default: 100,
                max: 200,
            },
            ..Policy::default()
        };
        s.limits.disk_mib = Some(300);
        assert_eq!(
            resolve(&s, &tight).unwrap_err().key.as_deref(),
            Some("diskMiB.max")
        );
    }

    #[test]
    fn a_policy_file_written_before_disk_mib_existed_loads_with_the_default() {
        let d = tempfile::tempdir().unwrap();
        let mut json = serde_json::to_value(Policy::default()).unwrap();
        json.as_object_mut().unwrap().remove("diskMiB").unwrap();
        let path = d.path().join("policy.json");
        std::fs::write(&path, json.to_string()).unwrap();
        assert_eq!(Policy::load(&path).unwrap().disk_mib, default_disk_mib());
    }

    #[test]
    fn limit_at_max_is_accepted() {
        let mut s = spec();
        s.limits.memory_mib = Some(2048);
        assert_eq!(
            resolve(&s, &Policy::default()).unwrap().limits.memory_mib,
            2048
        );
    }

    #[test]
    fn backend_outside_allowed_refused() {
        let mut s = spec();
        s.backend = Some(BackendId::MacosNative);
        assert_eq!(
            key(resolve(&s, &Policy::default())),
            Some("backends.allowed".into())
        );
    }

    #[test]
    fn network_outside_allowed_refused() {
        let mut s = spec();
        s.network = Some(NetworkProfile::NetClient);
        assert_eq!(
            key(resolve(&s, &Policy::default())),
            Some("networks".into())
        );
    }

    #[test]
    fn image_outside_allowed_refused() {
        let mut s = spec();
        s.image = Some("ubuntu".into());
        assert_eq!(
            key(resolve(&s, &Policy::default())),
            Some("images.allowed".into())
        );
    }

    #[test]
    fn memory_above_queue_budget_refused() {
        let mut p = Policy::default();
        p.queue.memory_budget_mib = 1024;
        let mut s = spec();
        s.limits.memory_mib = Some(2048);
        assert_eq!(key(resolve(&s, &p)), Some("queue.memoryBudgetMiB".into()));
    }

    fn native_policy(allowed: &Path) -> Policy {
        let mut p = Policy::default();
        p.backends.allowed.push(BackendId::MacosNative);
        p.native_paths = vec![allowed.to_path_buf()];
        // Admit every project so these tests isolate the `nativePaths` gate.
        p.project_paths = vec![PathBuf::from("/")];
        p
    }

    fn native_spec(project: Option<&Path>) -> RunSpec {
        let mut s = spec();
        s.backend = Some(BackendId::MacosNative);
        s.project = project.map(Path::to_path_buf);
        s
    }

    #[test]
    fn native_without_project_refused() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            key(resolve(&native_spec(None), &native_policy(d.path()))),
            Some("nativePaths".into())
        );
    }

    #[test]
    fn an_empty_native_paths_is_named_not_left_blank() {
        let d = tempfile::tempdir().unwrap();
        let mut p = native_policy(d.path());
        p.native_paths.clear();
        let r = resolve(&native_spec(Some(d.path())), &p).unwrap_err();
        assert_eq!(r.key.as_deref(), Some("nativePaths"));
        assert!(
            r.reason.ends_with("(none: nativePaths is empty)"),
            "{}",
            r.reason
        );
    }

    #[test]
    fn native_under_allowed_path_accepted_and_has_no_image() {
        let d = tempfile::tempdir().unwrap();
        let proj = d.path().join("proj");
        std::fs::create_dir(&proj).unwrap();
        let r = resolve(&native_spec(Some(&proj)), &native_policy(d.path())).unwrap();
        assert_eq!(r.backend, BackendId::MacosNative);
        assert_eq!(r.image, None);
    }

    #[test]
    fn native_outside_allowed_path_refused() {
        let d = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        assert_eq!(
            key(resolve(
                &native_spec(Some(other.path())),
                &native_policy(d.path())
            )),
            Some("nativePaths".into())
        );
    }

    #[test]
    fn native_sibling_prefix_is_not_under() {
        let d = tempfile::tempdir().unwrap();
        let allowed = d.path().join("b");
        let sibling = d.path().join("bc");
        std::fs::create_dir(&allowed).unwrap();
        std::fs::create_dir(&sibling).unwrap();
        assert_eq!(
            key(resolve(
                &native_spec(Some(&sibling)),
                &native_policy(&allowed)
            )),
            Some("nativePaths".into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn native_symlink_out_of_allowed_path_refused() {
        let d = tempfile::tempdir().unwrap();
        let allowed = d.path().join("allowed");
        let outside = d.path().join("outside");
        std::fs::create_dir(&allowed).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, allowed.join("link")).unwrap();
        assert_eq!(
            key(resolve(
                &native_spec(Some(&allowed.join("link"))),
                &native_policy(&allowed)
            )),
            Some("nativePaths".into())
        );
    }

    #[test]
    fn native_nonexistent_project_refused_unkeyed() {
        let d = tempfile::tempdir().unwrap();
        let missing = d.path().join("nope");
        assert_eq!(
            key(resolve(
                &native_spec(Some(&missing)),
                &native_policy(d.path())
            )),
            None
        );
    }

    #[test]
    fn native_with_image_refused() {
        let d = tempfile::tempdir().unwrap();
        let mut s = native_spec(Some(d.path()));
        s.image = Some("alpine".into());
        assert_eq!(
            key(resolve(&s, &native_policy(d.path()))),
            Some("image".into())
        );
    }

    fn load_str(text: &str) -> Result<Policy, Refusal> {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("policy.json");
        std::fs::write(&f, text).unwrap();
        Policy::load(&f)
    }

    fn load_policy(p: &Policy) -> Result<Policy, Refusal> {
        load_str(&serde_json::to_string(p).unwrap())
    }

    fn assert_names(p: Policy, field: &str) {
        let r = load_policy(&p).unwrap_err();
        assert_eq!(r.key.as_deref(), Some("policy"));
        assert!(r.reason.contains(field), "{} lacks {field}", r.reason);
    }

    #[test]
    fn default_policy_loads() {
        let p = Policy::default();
        assert_eq!(load_policy(&p).unwrap(), p);
    }

    #[test]
    fn invalid_policies_name_their_field() {
        let mut p = Policy::default();
        p.memory_mib.default = 4096;
        p.queue.memory_budget_mib = 8192;
        assert_names(p, "memoryMiB");

        let mut p = Policy::default();
        p.timeout_ms.default = 0;
        assert_names(p, "timeoutMs");

        let mut p = Policy::default();
        p.output_bytes.max = 0;
        assert_names(p, "outputBytes");

        let mut p = Policy::default();
        p.pids.default = 2000;
        assert_names(p, "pids");

        let mut p = Policy::default();
        p.cpus.default = 9;
        assert_names(p, "cpus");

        let mut p = Policy::default();
        p.disk_mib.default = 9000;
        assert_names(p, "diskMiB");

        let mut p = Policy::default();
        p.backends.default = BackendId::MacosNative;
        assert_names(p, "backends.default");

        let mut p = Policy::default();
        p.images.default = "other".into();
        assert_names(p, "images.default");

        let mut p = Policy::default();
        p.networks.clear();
        assert_names(p, "networks");

        let mut p = Policy::default();
        p.queue.memory_budget_mib = 100;
        assert_names(p, "queue.memoryBudgetMiB");
    }

    #[test]
    fn missing_file_is_setup_refusal() {
        let d = tempfile::tempdir().unwrap();
        let r = Policy::load(&d.path().join("absent.json")).unwrap_err();
        assert_eq!(r.key.as_deref(), Some("setup"));
        assert!(r.reason.contains("setup"));
    }

    #[test]
    fn malformed_json_is_policy_refusal() {
        let r = load_str("{ not json").unwrap_err();
        assert_eq!(r.key.as_deref(), Some("policy"));
    }

    #[test]
    fn defaulted_network_refusal_says_it_is_the_default() {
        let p = Policy {
            networks: vec![NetworkProfile::NetClient],
            ..Policy::default()
        };
        let r = resolve(&spec(), &p).unwrap_err();
        assert_eq!(r.key.as_deref(), Some("networks"));
        assert!(
            r.reason
                .contains("network offline (the default) is not allowed by networks"),
            "{}",
            r.reason
        );
        let mut s = spec();
        s.network = Some(NetworkProfile::Offline);
        let r = resolve(&s, &p).unwrap_err();
        assert!(!r.reason.contains("the default"), "{}", r.reason);
    }

    #[test]
    fn resolved_project_is_the_canonical_path_for_every_backend() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let canon = std::fs::canonicalize(&link).unwrap();

        let r = resolve(&native_spec(Some(&link)), &native_policy(d.path())).unwrap();
        assert_eq!(r.project, Some(canon.clone()));

        let mut s = spec();
        s.project = Some(link.clone());
        let admit = Policy {
            project_paths: vec![d.path().to_path_buf()],
            ..Policy::default()
        };
        let r = resolve(&s, &admit).unwrap();
        assert_eq!(r.project, Some(canon));

        s.project = Some(d.path().join("missing"));
        assert_eq!(key(resolve(&s, &admit)), None);
    }

    #[test]
    fn a_limit_native_cannot_enforce_is_refused_when_asked() {
        let d = tempfile::tempdir().unwrap();
        for key in ["pids", "cpus", "diskMiB"] {
            let mut spec = native_spec(Some(d.path()));
            match key {
                "pids" => spec.limits.pids = Some(64),
                "cpus" => spec.limits.cpus = Some(1),
                _ => spec.limits.disk_mib = Some(64),
            }
            let r = resolve(&spec, &native_policy(d.path())).unwrap_err();
            assert_eq!(r.key.as_deref(), Some(key), "{r:?}");
        }
        resolve(&native_spec(Some(d.path())), &native_policy(d.path())).unwrap();
    }

    #[test]
    fn non_absolute_native_path_is_a_policy_refusal() {
        let p = Policy {
            native_paths: vec!["relative/dir".into()],
            ..Policy::default()
        };
        assert_names(p, "nativePaths");
    }

    /// 0.2.0 refuses a policy without the key, so it is left out only where there was no file.
    #[test]
    fn the_default_policy_leaves_the_number_of_runs_to_the_machine() {
        let written = serde_json::to_value(Policy::default()).unwrap();
        assert_eq!(
            written["queue"],
            serde_json::json!({"memoryBudgetMiB": 4096})
        );
        let read: Policy = serde_json::from_value(written).unwrap();
        assert_eq!(read, Policy::default());
    }

    #[test]
    fn zero_max_concurrent_is_a_policy_refusal() {
        let mut p = Policy::default();
        p.queue.max_concurrent = Some(0);
        assert_names(p, "queue.maxConcurrent");
    }

    fn container_spec(project: &Path) -> RunSpec {
        let mut s = spec();
        s.project = Some(project.to_path_buf());
        s
    }

    #[test]
    fn project_with_empty_project_paths_is_refused_for_every_backend() {
        let d = tempfile::tempdir().unwrap();
        let mut p = native_policy(d.path());
        p.project_paths.clear();
        assert_eq!(
            key(resolve(&container_spec(d.path()), &p)),
            Some("projectPaths".into())
        );
        assert_eq!(
            key(resolve(&native_spec(Some(d.path())), &p)),
            Some("projectPaths".into())
        );
        let r = resolve(&container_spec(d.path()), &Policy::default()).unwrap_err();
        assert_eq!(r.key.as_deref(), Some("projectPaths"));
        assert!(r.reason.contains("projectPaths is empty"), "{}", r.reason);
    }

    #[test]
    fn project_outside_project_paths_is_refused_and_inside_is_admitted() {
        let d = tempfile::tempdir().unwrap();
        let allowed = d.path().join("b");
        let inside = allowed.join("proj");
        let sibling = d.path().join("bc");
        for dir in [&inside, &sibling] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let p = Policy {
            project_paths: vec![allowed],
            ..Policy::default()
        };
        assert!(resolve(&container_spec(&inside), &p).is_ok());
        assert_eq!(
            key(resolve(&container_spec(&sibling), &p)),
            Some("projectPaths".into())
        );
        let escape = inside.join("../../bc");
        assert_eq!(
            key(resolve(&container_spec(&escape), &p)),
            Some("projectPaths".into())
        );
    }

    #[test]
    fn native_project_under_native_paths_but_not_project_paths_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let mut p = native_policy(d.path());
        let elsewhere = tempfile::tempdir().unwrap();
        p.project_paths = vec![elsewhere.path().to_path_buf()];
        assert_eq!(
            key(resolve(&native_spec(Some(d.path())), &p)),
            Some("projectPaths".into())
        );
    }

    #[test]
    fn projectless_container_run_needs_no_project_paths() {
        assert!(resolve(&spec(), &Policy::default()).is_ok());
    }

    #[test]
    fn non_absolute_project_path_is_a_policy_refusal() {
        let p = Policy {
            project_paths: vec!["relative/dir".into()],
            ..Policy::default()
        };
        assert_names(p, "projectPaths");
    }

    #[test]
    fn bad_masks_are_policy_refusals_naming_masks() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "[unclosed",
            "a/./b",
            ".",
            "./",
            "./.",
            "a/.",
        ] {
            let p = Policy {
                masks: vec![bad.into()],
                ..Policy::default()
            };
            assert_names(p, "masks");
        }
        let ok = Policy {
            masks: vec![".env".into(), ".env.*".into(), "**/*.pem".into()],
            ..Policy::default()
        };
        assert_eq!(load_policy(&ok).unwrap(), ok);
    }

    #[test]
    fn mask_spellings_are_normalised_to_one_pattern() {
        for (given, want) in [
            ("secrets/", "secrets"),
            ("./id_rsa", "id_rsa"),
            (".//id_rsa", "id_rsa"),
            ("a//b", "a/b"),
            ("./a//b/", "a/b"),
            (".env", ".env"),
            ("**/*.pem", "**/*.pem"),
        ] {
            assert_eq!(compile_mask(given).unwrap().as_str(), want, "{given:?}");
        }
        assert!(compile_mask("secrets/").unwrap().matches("secrets"));
    }

    #[test]
    fn a_policy_file_without_the_new_keys_still_loads() {
        let mut v = serde_json::to_value(Policy::default()).unwrap();
        v.as_object_mut().unwrap().remove("projectPaths");
        v.as_object_mut().unwrap().remove("masks");
        let p = load_str(&v.to_string()).unwrap();
        assert!(p.project_paths.is_empty() && p.masks.is_empty());
    }

    #[test]
    fn what_waits_for_the_users_word_is_what_the_policy_leaves_open() {
        let asks = |service, network| {
            let policy = Policy {
                container_service: service,
                verify_network: network,
                ..Policy::default()
            };
            policy.asks()
        };
        use ContainerService as Service;
        assert_eq!(
            Policy::default().asks(),
            ["containerService", "verifyNetwork"]
        );
        assert_eq!(asks(Service::Start, VerifyNetwork::Ask), ["verifyNetwork"]);
        assert_eq!(
            asks(Service::Refuse, VerifyNetwork::Never),
            ["containerService"]
        );
        assert_eq!(asks(Service::Never, VerifyNetwork::Allow), [""; 0]);
    }

    /// Two versions share one policy file, and the older refuses a key it does not know: `setup` writes none that is new.
    #[test]
    fn the_default_policy_has_no_key_an_earlier_version_does_not_know() {
        let written = serde_json::to_value(Policy::default()).unwrap();
        let mut keys: Vec<_> = written.as_object().unwrap().keys().cloned().collect();
        keys.sort_unstable();
        // Those of 0.2.0.
        let known = [
            "backends",
            "containerService",
            "cpus",
            "disk",
            "diskMiB",
            "images",
            "masks",
            "memoryMiB",
            "nativePaths",
            "networks",
            "outputBytes",
            "pids",
            "projectPaths",
            "queue",
            "timeoutMs",
        ];
        assert_eq!(keys, known);
        let never = Policy {
            verify_network: VerifyNetwork::Never,
            ..Policy::default()
        };
        assert_eq!(
            serde_json::to_value(never).unwrap()["verifyNetwork"],
            "never"
        );
    }

    #[test]
    fn a_policy_of_a_later_version_is_refused_with_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("policy.json");
        let refusal = |key: &str, value: &str| {
            let mut policy = serde_json::to_value(Policy::default()).unwrap();
            policy[key] = value.into();
            std::fs::write(&path, policy.to_string()).unwrap();
            Policy::load(&path).unwrap_err().reason
        };
        for (key, value) in [("later", "x"), ("verifyNetwork", "later")] {
            let reason = refusal(key, value);
            assert!(
                reason.contains("later") && reason.contains("restart this session"),
                "{reason}"
            );
        }
        assert!(!refusal("masks", "x").contains("restart"));
    }
}
