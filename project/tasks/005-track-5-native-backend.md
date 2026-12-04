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

- Reviewed: d2926e6..9e941b8 (Tracks 3 and 5, security lens). 7 BLOCKER/SHOULD-FIX findings stand;
  reproduced by rerunning the reviewer's probes: a `set -m` child held the pipes 15 s past a 1 s
  timeout with verdict `ok`; a 1.5 GB sparse file raised host RSS to 1436 MiB; a `set -m` child's
  memory went unseen (`peak_mib` 2); a FIFO at an inline-file path hung `Stage::create`.
- Observation: `sandbox_container_path_for_pid` (libsystem_sandbox, no header) returns the App Sandbox
  container of any pid, including a process that escaped the group and was reparented to launchd.
  Evidence: `launcher /tmp /bin/sh -c '(/bin/sleep 20 &)'`, then the probe on the sleep's pid (ppid 1)
  printed `rc=0 path=…/Containers/local.explosive-sandbox.offline/Data`; an unsandboxed pid returns -1.
- Observation: the host can create and delete entries inside a container's `Data`, but cannot move or
  delete the container directory itself (`mv` → `Operation not permitted`).

### Follow-up after the review — three classes, one rule each

- Ruling (class: *a process escapes the run* — findings 2, 3, 8, 11): every process whose sandbox
  container is one of the launchers' (`sandbox_container_path_for_pid` under
  `~/Library/Containers/local.explosive-sandbox.`) belongs to the run. Native runs take an exclusive
  lock on `<data>/native.lock` for their whole duration, so no two native runs share a container. Before
  the run, after it, and at timeout or ceiling: sweep — list the user's pids, SIGKILL every one in our
  containers, repeat until none is left (bounded rounds); a survivor refuses the run (`refused`, key
  `setup`). The watcher sums `ri_phys_footprint` over the same set, so the ceiling and `peak_mib` cover
  a child in its own group. Output readers are joined with a deadline after the sweep; `duration_ms` is
  measured last. `killpg` after the leader is reaped is gone — cost if wrong: native runs serialise even
  when `maxConcurrent` > 1, and the call is SPI that a macOS release could remove (the probe then
  refuses, naming `setup`).
- Ruling (class: *the host follows a path the workload controls* — findings 1, 5, 6, 10): every host
  operation inside a run directory or the queue directory goes through a directory descriptor opened
  `O_NOFOLLOW|O_DIRECTORY`, and every child through `openat`/`fstatat` with `O_NOFOLLOW` /
  `AT_SYMLINK_NOFOLLOW`. The project enters with `clonefileat(AT_FDCWD, project, run_fd, "project",
  CLONE_NOFOLLOW)` into a run directory the host just created and opened, never with `cp` on a path.
  An inline file is opened `O_WRONLY|O_CREAT|O_NOFOLLOW|O_NONBLOCK`, then `fstat` must say regular file,
  else `refused`. The snapshot walks with `openat` + `fdopendir`. Slot files open `O_NOFOLLOW`; the queue
  directory must be owned by the user with no group or other write bit, else `QueueError`. Cost if
  wrong: a project on another volume than the data directory gets `EXDEV` and is refused, naming the
  volume, instead of being copied.
- Ruling (class: *hostile size makes the host's work unbounded* — findings 4, 9): every host read of what
  the workload left is bounded by the output cap. Hashing streams; a file larger than the cap is compared
  by size and mtime only. The changed-file list counts each path's bytes against the cap, stops there,
  and sets `truncated`. Cost if wrong: a change that keeps size and mtime in a file over the cap is
  missed.
- Ruling (finding 7): the run directory holds `project/` (the clone, the only tree diffed), `home/` and
  `tmp/`; `HOME` and `TMPDIR` point at the last two. Before each run, under the lock, every top-level
  entry of each launcher container's `Data` that containermanagerd did not create (`Desktop Documents
  Downloads Library Movies Music Pictures SystemData tmp .CFUserTextEncoding`) is removed, and `tmp/` and
  `Documents/` are emptied — cost if wrong: what a tool writes under `Data/Library` through
  `NSHomeDirectory` persists between runs; see the deferred minor below.
- Ruling (finding 12): `probe()` also reads `codesign -d --entitlements -` and requires
  `com.apple.security.app-sandbox` — cost if wrong: none.
- Deferred minor: `Data/Library` of a launcher container persists between native runs; only a tool that
  ignores `HOME` reaches it.

### Follow-up implemented (Claude, a run of the follow-up dispatch — rulings of the run, not maintainer decisions)

- Ruling: `Stage::create` takes a sixth argument, `output_cap`, because the snapshot taken before the
  run must already know which files are hashed (those no larger than the cap) and which are compared by
  size and mtime — cost if wrong: Track 4 and Track 6 pass one more argument.
- Ruling: `Stage::dir()` now returns the clone (`<run>/project`), where inline files land, the command
  runs and `changed_files` reports; `root()` returns the run directory, `home()` and `tmp()` its two other
  subdirectories — cost if wrong: a caller that wanted the run root calls `root()`.
- Ruling: the queue directory must be owned by the user with no group or other access at all
  (`mode & 0o077 == 0`), not only no write bit as the class ruling said — the brief's test names a 0755
  directory, which has no write bit for others, and a readable directory lets a peer watch reservations
  — cost if wrong: a queue directory someone chmod-ed to 0750 is refused. The existing queue tests used
  the 0755 temp directory itself and now use a `q/` subdirectory the queue creates at 0700.
- Ruling: App Sandbox rewrites `HOME`, `TMPDIR` and `CFFIXED_USER_HOME` to the container's `Data`
  when the launcher starts (`env -i HOME=/x launcher /tmp /usr/bin/env` printed the container paths), so
  an env var set by the host never arrives. The launcher now takes `cwd home tmp program args…` and
  sets the three after the sandbox applied; a `HOME` in the spec's `env` is overridden by it — cost if
  wrong: a launcher signed before this change must be rebuilt and re-signed by `setup`; a caller who
  wanted its own `HOME` cannot have it on this backend.
- Ruling: `sandbox_container_path_for_pid` is found with `dlsym(RTLD_DEFAULT, …)` rather than an
  `extern` declaration, so a macOS without it makes `probe()` refuse naming `setup` instead of failing
  to link — cost if wrong: none observable.
- Ruling: a leader that exits with children left running is `ok`, not `timed_out`: the sweep kills
  them and the run ends at once (the brief's `set -m; sleep 15 & echo started` test asserted
  `timed_out`; the leader never overruns the timeout, so no host timeout fires). The variant where the
  leader waits (`… & wait`) is `timed_out` and is tested too — cost if wrong: a caller wanting
  "left a process behind" reported finds it only in the absence of a survivor, not in the verdict.
- Ruling: the project path is canonicalised before `clonefileat(…, CLONE_NOFOLLOW)`: the flag clones a
  symlink given as the project as a link, which would leave `project/` a link the run cannot enter — cost
  if wrong: none (the path is the host's own input, already checked by the policy).
- Ruling: `clean_containers` and the Drop of a stage are best effort: an entry they cannot delete is left
  and not reported — cost if wrong: a stuck entry persists until it can be deleted; refusing every run for
  it would be the alternative. Trees nested deeper than 64 directories are skipped by the snapshot (the
  list is flagged `truncated`) and left by the removal.
- Ruling: `changed_files` sorts by path after the walk and stops at the first path that does not fit the
  cap, so what a cut list keeps is the walk's first paths, not the alphabetically first — cost if wrong:
  a caller expecting a prefix of the sorted list.
- Observation: the unit test `changed_file_content_respects_the_cap` had to raise its cap from 4 to 11:
  a path's own bytes now count against the cap, so a cap of 4 cannot list even `big.txt`.
- Observation: faults planted once and caught — no `O_NONBLOCK` on the inline-file open (FIFO test hangs
  and fails by timeout); `Drop` removing by path (the swapped run directory test); content read
  uncapped and the path-cost check removed (the size test); queue slot opened without `O_NOFOLLOW`, the
  mode check removed, and the queue directory opened following links (the queue test); `sweep` a no-op,
  the footprint of the leader only, `clean_containers` not called, `changed_files` uncapped (the
  acceptance tests). Not planted: the launcher not setting `HOME` (the persistence test asserts the
  printed `HOME`), the `EXDEV` refusal (no second volume here), the entitlement check in `probe()`
  (no test; a launcher signed without the entitlement was not built).

- Deferred minor: the watcher still calls `killpg` on the leader's group beside the container sweep; if the leader was already reaped the id may name a reused group (review finding 11, unverified). The sweep alone suffices; drop the call when the file is next touched.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
