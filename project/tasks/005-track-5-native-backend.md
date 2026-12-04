---
vibe-ops-template: task@3
---

# Task: Track 5 — the macos-native backend

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | Plan-001 (explosive-sandbox milestone 1), Track 5 |

---

## Context

Code that needs macOS binaries (a fuzzer loading a `.dylib` grammar) cannot run in a Linux VM. This
backend runs it under App Sandbox through a launcher signed per network profile, on an APFS clone of
the project, with a memory ceiling a watcher enforces from outside. Its guarantees are weaker than
the container's, and its verdict says so.

Plan text: *"Launchers, `stage`, watcher, host timeout, process-group kill. Acceptance: the native
column of the acceptance table passes; the original folder's checksum is unchanged after every run."*
The plan keeps this track in the main loop: it is a judgement about what a verdict may claim.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `launcher/launcher.c`, `scripts/build-launchers.sh` (written while Track 2 ran) | S |
| 2 | P0 | `src/backend/mod.rs` — the `Backend` trait both backends implement | S |
| 3 | P0 | `src/stage.rs` — clone, inline files without following symlinks, changed files, cleanup | M |
| 4 | P0 | `src/backend/native.rs` — sign, probe, run, watcher, timeout, group kill | L |
| 5 | P0 | `tests/native.rs` — the native column, gated on signed launchers being buildable | M |

### The trait (Track 4 implements it too)

```rust
pub trait Backend {
    fn id(&self) -> BackendId;
    /// Refuses, naming `setup`, when the backend cannot run on this machine as configured.
    fn probe(&self) -> Result<(), Refusal>;
    /// What this backend guarantees for this run; copied into the verdict.
    fn enforced(&self, run: &ResolvedRun) -> Enforced;
    /// Runs to completion, enforcing the timeout and the ceiling from the host.
    fn run(&self, run: &ResolvedRun, stage: &Stage) -> Result<RunReport, Refusal>;
}
pub struct RunReport { observations: Observations, outcome: RunOutcome }  // feeds Verdict::finished
```

### Stage

- Work root: `<data>/work/`; one run gets `<work root>/<run id>/`, `0700`.
- `project` enters by `cp -c -R <project>/. <run dir>` (APFS clone). The original is never in any
  sandbox exception.
- Inline `files` are written after the clone, each opened component by component with `O_NOFOLLOW`
  (review item R4): a symlink anywhere on the path — from the clone or planted earlier — refuses the
  run. `cwd` is resolved the same way.
- Before the run, a snapshot (relative path → size and SHA-256); after it, the diff gives
  `changedFiles` (created or modified, content up to the output cap, `None` for non-UTF-8).
- `Drop` removes the run directory (`std::fs::remove_dir_all`, which does not follow symlinks).

### Native run

- Launchers live in `<data>/launchers/<profile>`, signed ad-hoc by `sign_launchers()` (called by
  Track 6's `setup`) with: `app-sandbox`; `network.client` for `net-client`; `network.client` and
  `network.server` for `net-server`; read-only exceptions for runtime prefixes (`/opt/homebrew/` by
  default); a read-write exception for the work root.
- `probe()`: the launcher for each allowed profile exists and `codesign --verify` passes, else
  `refused` with key `setup`.
- `argv[0]` not absolute is resolved on the host `PATH` before the launcher sees it.
- Environment: cleared, then `PATH` and `LANG` from a fixed list, then the spec's `env` — minus any
  `DYLD_*` key, which is refused (the reviewer's open point: they act before the sandbox applies).
- Process group: `CommandExt::process_group(0)`; timeout and ceiling both `killpg(SIGKILL)`.
- Watcher: every 50 ms, list the group's pids (`libproc` `listpids(ProcPGRPOnly)`) and sum
  `ri_phys_footprint`; past the ceiling → kill, `oom_killed`. Peak is the largest sum seen.
- `enforced`: memory `soft`, network `blocked` for `offline` else `open`, filesystem `clone`, pids
  `none`, tree `best-effort`.

## Implementation order

- [x] P0 — launcher and build script; a signed `offline` copy ran `/bin/echo` and blocked `curl`
- [x] P0 — trait and `RunReport`
- [x] P0 — stage with its unit tests (clone leaves the original unchanged; a symlinked file key and a
      symlinked `cwd` are refused; changed-file diff)
- [x] P0 — native backend
- [x] P0 — native column: memory bomb → `oom` soft; loop 3 s → `timeout`; fork bomb → not run,
      refused by policy (no `nativePaths`); `curl` offline → non-zero, no egress; original checksum
      unchanged after each
- [x] P0 — gate

## Surprises & Discoveries

- Ruling: the launcher bundle ids use the prefix `local.explosive-sandbox` — no domain is owned for the
  project yet — cost if wrong: a rename moves the launchers' `~/Library/Containers/` directories.
- Observation: the read-write exception covers the whole work root, so a native run can write into a
  concurrent run's directory. With `maxConcurrent` 1 (the default) no other run exists.
  Evidence: the entitlement takes a path prefix fixed at signing; the run id is chosen per call.

- Observation: App Sandbox resets a sandboxed process's working directory to its container's
  `Data` directory, whatever directory it was launched from, so relative writes landed in
  `~/Library/Containers/local.explosive-sandbox.offline/Data` instead of the clone.
  Evidence: `cd <run dir> && launcher /bin/sh -c 'echo new > made.txt; pwd'` printed the container's
  `Data` path and left the run directory empty. Fixed: the launcher takes the working directory as its
  first argument and calls `chdir` before `execv`.
- Ruling: the acceptance tests live in `src/backend/native.rs` behind the cargo feature `integration`
  (`cargo test --features integration`) — the crate has no library target, so a `tests/` file cannot
  reach the backend, and the run orchestration that a CLI test would drive is Track 6's — cost if
  wrong: they move to `tests/` once `run` exists.
- Ruling: the tree-sitter fuzz row is proved in Track 7; this track proves its two properties with a
  stand-in that writes into the clone (changed files listed, original checksum unchanged) and one that
  writes to the original's absolute path (refused by the sandbox, checksum unchanged) — cost if
  wrong: none until Track 7 runs the real workload.
- Ruling: tests were written with the code, then each new protection was shown to catch a planted
  fault (reading through a symlink in `stage`); the acceptance tests went red for a real defect (the
  working-directory reset) before going green.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
