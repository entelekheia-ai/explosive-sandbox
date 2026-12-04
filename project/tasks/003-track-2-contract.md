---
vibe-ops-template: task@3
---

# Task: Track 2 — the contract

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | [Plan-001](../plans/001-sandbox-verdict-milestone-1.md) (explosive-sandbox milestone 1), Track 2 |

---

## Context

Every later track reads three documents: the run spec a caller sends, the policy file the user owns,
and the verdict a run returns. This track writes them as Rust types, generates their JSON Schemas from
those types, and implements the two pure functions everything else trusts: the tighten-only merge of a
spec into a policy, and the verdict precedence. No sandbox runs in this track.

Plan text: *"`spec`, `policy`, `verdict` modules; `schema` and `validate` subcommands. Acceptance:
`cargo test` covers tighten-only merge (every loosening refused with its key), verdict precedence for
each pair of simultaneous conditions, and schema round-trip."*

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `src/spec.rs` — `RunSpec`, `Limits`, `BackendId`, `NetworkProfile` | M |
| 2 | P0 | `src/policy.rs` — `Policy`, `resolve()` (tighten-only), `Refusal` | M |
| 3 | P0 | `src/verdict.rs` — `Verdict`, `VerdictKind`, `Enforced`, `Observations`, `decide()` | M |
| 4 | P0 | `src/main.rs` — clap front-end with `schema` and `validate` | S |

### The types, field by field

All three documents are JSON, `#[serde(rename_all = "camelCase", deny_unknown_fields)]`, deriving
`Serialize`, `Deserialize`, `JsonSchema` (schemars 1.x), `Debug`, `Clone`, `PartialEq`. Enums serialize
in kebab-case except `VerdictKind`, which is snake_case (`exit_nonzero`, `pid_limit`).

**`RunSpec`** (`src/spec.rs`):

| Field | Type | Meaning |
|---|---|---|
| `argv` | `Vec<String>`, at least one element | the command; never a shell string |
| `project` | `Option<PathBuf>` | absolute host path to clone into the run's workdir |
| `files` | `BTreeMap<String, String>` (default empty) | inline files, relative path → content |
| `cwd` | `Option<String>` | working directory relative to the workdir root |
| `env` | `BTreeMap<String, String>` (default empty) | extra environment |
| `backend` | `Option<BackendId>` | `apple-container` or `macos-native`; `None` = the policy's default |
| `network` | `Option<NetworkProfile>` | `offline`, `net-client`, `net-server`; `None` = `offline` |
| `image` | `Option<String>` | container image; `None` = the policy's default |
| `limits` | `Limits` (default all `None`) | `None` in any field = the policy's default |

**`Limits`**: `memoryMiB: Option<u64>`, `timeoutMs: Option<u64>`, `outputBytes: Option<u64>`,
`pids: Option<u32>`, `cpus: Option<u32>`.

A spec is rejected by `RunSpec::check()` — before any policy is read — when `argv` is empty, `project`
is relative or contains a `..` component, a `files` key or `cwd` is absolute or contains a `..`
component, or neither `project` nor `files` is given. That rejection is a `Refusal` with `key: None`.

**`Policy`** (`src/policy.rs`), the user's file:

| Field | Type |
|---|---|
| `memoryMiB`, `timeoutMs`, `outputBytes`, `pids`, `cpus` | each a `Bound<T> { default: T, max: T }` |
| `backends` | `{ default: BackendId, allowed: Vec<BackendId> }` |
| `networks` | `Vec<NetworkProfile>` — allowed profiles; the default policy allows `offline` only |
| `images` | `{ default: String, allowed: Vec<String> }` |
| `nativePaths` | `Vec<PathBuf>` — `macos-native` is allowed only for a `project` under one of these |
| `queue` | `{ memoryBudgetMiB: u64, maxConcurrent: u32 }` |

`Policy::load(path)` validates the file before anything uses it, refusing with `key: "policy"` and a
reason naming the field when a `Bound` has `default > max` or a zero, when `backends.default` is not in
`backends.allowed`, when `images.default` is not in `images.allowed`, when `networks` is empty, or when
`memoryMiB.default` exceeds `queue.memoryBudgetMiB`. `resolve()` may then fill a default without
re-checking it.

`Policy::default()` is the safe default `setup` will write later: memory 512 default / 2048 max, timeout
30 000 / 300 000 ms, output 1 MiB / 8 MiB, pids 256 / 1024, cpus 2 / 4, backends default
`apple-container` allowed `[apple-container]`, networks `[offline]`, images default and allowed
`alpine`, `nativePaths` empty, queue budget 4096 MiB and `maxConcurrent` 1.

**`resolve(spec: &RunSpec, policy: &Policy) -> Result<ResolvedRun, Refusal>`** — tighten-only:

- each limit: `None` takes the policy default; a value above the policy `max` is refused with `key`
  `"memoryMiB.max"`, `"timeoutMs.max"`, `"outputBytes.max"`, `"pids.max"` or `"cpus.max"`; zero is
  refused with the same key;
- a backend outside `backends.allowed` → `key: "backends.allowed"`;
- `macos-native` with no `project`, or a `project` not under any `nativePaths` entry → `key:
  "nativePaths"`. Both sides are canonicalized first (`std::fs::canonicalize`, so a symlink inside an
  allowed path cannot point out of it), and the comparison is by path component, never by string:
  `/a/bc` is not under `/a/b`. A `project` that cannot be canonicalized — it does not exist — is
  refused with `key: None`;
- a network profile outside `networks` → `key: "networks"`;
- an image outside `images.allowed` → `key: "images.allowed"`; an image given with `macos-native` is
  refused with `key: "image"`;
- a memory request above `queue.memoryBudgetMiB` → `key: "queue.memoryBudgetMiB"`, because it could
  never be scheduled.

`ResolvedRun` carries the spec with every `Option` filled. `Refusal { key: Option<String>, reason:
String }` — `reason` is one human sentence naming the requested and the allowed value.

**`Verdict`** (`src/verdict.rs`), what a run returns:

| Field | Type |
|---|---|
| `verdict` | `VerdictKind`: `ok`, `exit_nonzero`, `oom`, `timeout`, `pid_limit`, `refused` |
| `exitCode`, `signal` | `Option<i32>` |
| `peakMiB` | `Option<u64>` |
| `durationMs`, `queuedMs` | `u64` |
| `stdout`, `stderr` | `String` |
| `truncated` | `bool` — the output cap was hit; never changes `verdict` |
| `changedFiles` | `Vec<ChangedFile { path: String, content: Option<String>, truncated: bool }>`; `content` is `None` for a binary file |
| `refusal` | `Option<Refusal>` — set exactly when `verdict` is `refused` |
| `backend` | `Option<BackendId>` |
| `enforced` | `Option<Enforced>` — `None` only on a refusal that happened before a backend was chosen |

**`Enforced`**: `memory: Hard | Soft | None`, `network: Blocked | Open`, `filesystem: Clone | Mount`,
`pids: Hard | None`, `tree: Contained | BestEffort`. Each backend will build it from its capabilities;
this track only defines it.

**`decide(o: &Observations) -> VerdictKind`**, where `Observations { refused: bool, timed_out: bool,
oom_killed: bool, pid_limit_hit: bool, exit_code: Option<i32>, signal: Option<i32> }`. Precedence is
`refused > timeout > oom > pid_limit > exit_nonzero > ok`. `exit_nonzero` covers a non-zero exit code
and a death by a signal no other condition explains. `ok` requires `exit_code == Some(0)` and no
signal.

### `schema` and `validate`

- `explosive-sandbox schema <run-spec|verdict|policy>` prints that document's JSON Schema (pretty).
- `explosive-sandbox validate --spec <path|-> [--policy <path>]` reads the spec, validates it against
  the generated `RunSpec` schema with `jsonschema`, deserializes it, runs `check()` then `resolve()`,
  and prints one JSON object on stdout: `{"ok": true, "resolved": …}` with exit 0, or `{"ok": false,
  "refusal": …}` with exit 1. Schema errors become a refusal with `key: None` listing each error's
  instance path.
- The policy path: `--policy`, else `$EXPLOSIVE_SANDBOX_DATA/policy.json`, else
  `$HOME/Library/Application Support/explosive-sandbox/policy.json`. A missing policy file is a
  refusal with `key: Some("setup")` and a reason saying `setup` has not run — never a silent default.
  Malformed JSON in the policy is a refusal with `key: Some("policy")`.

Dependencies, pinned by the plan's survey: `serde` (derive), `serde_json`, `schemars` 1.x, `jsonschema`
0.64, `clap` 4.6 (derive). Dev: whatever the tests need (`tempfile` is fine). Every new `.rs` file
starts with `// SPDX-License-Identifier: Apache-2.0`.

## Implementation order

- [x] P0 — types with serde and schemars; `RunSpec::check()`
- [x] P0 — `resolve()` and its tests: one test per refusal key above, plus a test that a spec naming
      nothing gets every policy default; `project` `/allowed/../etc` refused by `check()`; a symlink
      under an allowed path pointing outside it refused with `nativePaths`
- [x] P0 — `Policy::load()` and its tests: one per invalid-policy rule above, each naming its field
- [x] P0 — `decide()` and its tests: every pair of the five conditions set together resolves to the
      higher one, plus `ok` and the signal-only case
- [x] P0 — round-trip test per document: a populated value serializes, validates against its own
      generated schema, and deserializes equal; an unknown field fails both the schema and serde
- [x] P0 — `schema` and `validate` subcommands, with one integration test each through the built binary
- [x] P0 — gate: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`,
      `./scripts/check.sh`

## Review triage (security lens, 6914fb3)

Fix in this track (follow-up dispatch):

- [x] R1 — `ResolvedRun.project` stores the canonical path that was checked, for every backend; the
  symlink test asserts `resolved.project == canonicalize(link)`.
- [x] R2 — the default policy path refuses with key `setup` when `EXPLOSIVE_SANDBOX_DATA` or `HOME` is
  set but empty or not absolute, or `HOME` is unset; never a path relative to the working directory.
- [x] R3 — `Policy::validate()` refuses a `nativePaths` entry that is not absolute (key `policy`), and
  `queue.maxConcurrent: 0` (key `policy`).
- [x] R5 — `RunSpec::check()` refuses: an empty or `.` `files` key, a key that is not in normal form
  (`./a`, `a/`, `a//b`), a key that is a path prefix of another key, a NUL in any argv element,
  `files` key, `cwd`, `project` or env key/value, and `=` or an empty name in an env key.
- [x] R6 — `validate` rejects duplicate JSON keys: deserialize the text into `RunSpec` first (serde
  reports the duplicate), then run the schema pass for its error paths.
- [x] R7 — a schema-error refusal lists at most the first 10 errors and then `(+N more)`.
- [x] R8 — `Verdict::refused(refusal, …)` and `Verdict::finished(observations, …)` constructors, the only
  way the crate builds one, so `refusal` is set exactly when `verdict` is `refused`; a test per side.
- [x] R10 — a refusal for a defaulted field says so: `network offline (the default) is not allowed by
  networks`.
- [x] R11 — writing the result to a closed stdout exits non-zero without a panic.
- [x] R12 — the spec read is capped at 16 MiB (a constant, not a policy key); past it, a refusal with
  `key: None`.

Recorded elsewhere, not fixed here:

- R4 — a requirement on the file writer of Tracks 4–5: inline files and `cwd` are written under the
  workdir with no symlink followed at any component (`openat` with `O_NOFOLLOW` per component), and the
  clone's own symlinks are never followed by that writer. Goes into those tracks' dossiers.
- R13 — refusals reveal host paths; trimmed when refusals reach an MCP caller (Track 6).
- Q1 — whether an `apple-container` `project` must sit under an allowed path list: parked as an open
  question in the plan for the maintainer.
- Ruling (Q2): the MCP surface accepts no policy path — the MCP tool's input is `RunSpec`, which has no
  such field, so the dossier's `--policy` stays a CLI flag only — cost if wrong: none for this track.

## Surprises & Discoveries

- Ruling: the policy file is JSON, not TOML — the run spec is already JSON under a published schema,
  and one format means one validator — cost if wrong: a later switch to TOML for hand-editing, behind
  the same types.
- Ruling: `output_truncated` was dropped from the verdict set in the design's Goals; the design's own
  "Calls made in writing" already said truncation is a flag beside the verdict — cost if wrong: none,
  the two sections disagreed and the later, more specific one wins.

- Ruling: `jsonschema` is added with `default-features = false` — the default pulls an HTTP client
  for remote `$ref`s, and the generated schemas have none; a spec validator must not touch the network —
  cost if wrong: re-enable the feature if a schema ever needs a remote reference.
- Ruling: `#![allow(dead_code)]` on the binary crate root, with a comment — `decide`, `Observations`,
  `Verdict` and the `Refusal` helpers have no caller until Tracks 3-6; clippy `-D warnings` would fail
  otherwise — cost if wrong: remove the attribute when the callers land; a genuinely dead item hides
  until then.
- Ruling: `ResolvedRun.image` is `None` for `macos-native` and `cwd`/`project` stay `Option` — "every
  Option filled" cannot hold where `None` is meaningful — cost if wrong: Track 4-5 read an `Option`
  they would have had filled.
- Ruling: checks in `resolve()` run in this order: limits (0 / above max), queue budget, backend,
  network, then image or native path — the dossier gave no order; when a spec breaks two rules the first
  key in this order is reported — cost if wrong: a different key on a doubly-bad spec.
- Ruling: a `nativePaths` entry that does not exist is skipped, not an error — it cannot contain the
  project, so refusing with `nativePaths` is the outcome anyway — cost if wrong: none observable.
- Ruling: `Policy::load` returns key `setup` for a missing file itself (not only `validate`), and
  `Policy::validate()` is public so `Policy::default()` can be checked — cost if wrong: none.
- Ruling: the round-trip tests live in `src/main.rs` (they need the schema helpers) and the CLI
  integration tests in `tests/cli.rs`; the crate is a binary only, so `tests/` can only drive the binary.
- Ruling: `Enforced` sub-enums are named `Strength` (memory and pids), `NetworkEnforcement`,
  `FilesystemEnforcement`, `TreeEnforcement`; the dossier named only the variants — cost if wrong: a
  rename before Tracks 4-5 use them.
- Ruling: R6 — duplicate map keys in `files` and `env` are rejected by a `deserialize_with = "unique_keys"` visitor in `src/spec.rs`, because serde derive reports a repeated struct field (`argv`) but a `BTreeMap` keeps the last value silently; `validate_text` deserializes first and runs the schema pass only on failure, for its paths — cost if wrong: none observable; a spec with both a duplicate and a type error reports the duplicate only when the schema pass is clean.
- Ruling: R8 — `Verdict::finished(o, backend, enforced, RunOutcome)` ignores `o.refused` (a started run was not refused; a refusal needs its reason, which only `Verdict::refused` takes), and the fields stay `pub` because serde and schemars need them; a deserialized `Verdict` is not checked — cost if wrong: Track 3+ must call the constructors by discipline; a private-field redesign costs a rename.
- Ruling: R1 — an `apple-container` `project` is canonicalized too, and one that does not exist is refused with `key: None`, as it already was for `macos-native` — cost if wrong: a run whose project is created later is refused.
- Ruling: R10 — only `network` can reach the "(the default)" wording; `backend` and `image` defaults are validated into their allowed lists by `Policy::validate`, so no refusal can name them as defaulted — cost if wrong: none.
- Ruling: R2 — `EXPLOSIVE_SANDBOX_DATA` set to the empty string is refused with `setup` (not treated as unset) — cost if wrong: a user who exports it empty must unset it.
- Ruling: R5 — `cwd` is checked for NUL and the existing absolute/`..` rules only, not for normal form; the triage listed normal form for `files` keys alone — cost if wrong: `./sub` as `cwd` is accepted.
- Observation: R2's CLI test passed before the fix when run from an empty directory (the relative path just did not exist); it was strengthened by planting valid policies at every relative path under the test's cwd, and went red.
- Observation: R8's tests were written with the constructors, so they were shown red against a planted fault (`refusal: None` in `refused`, no `refused: false` in `finished`), restored after.
- Observation: the work was written implementation-and-tests together, not strictly test-first; each
  test was run green once, and none was shown red against a planted fault.

- Observation: the commit gate does not enforce the SPDX header that `AGENTS.md` requires on `*.rs`.
  Evidence: a staged `src/nohdr.rs` with no header committed through the hook; a staged broken link
  in a Markdown file was refused by `[links]` in the same worktree, so the hook itself runs.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
