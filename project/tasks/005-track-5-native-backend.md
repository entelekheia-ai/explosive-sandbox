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
| Plan | [Plan-001](../plans/001-sandbox-verdict-milestone-1.md) (explosive-sandbox milestone 1), Track 5 |

---

## Context

Code that needs macOS binaries (a fuzzer loading a `.dylib` grammar) cannot run in a Linux VM. This
backend runs it under App Sandbox through a launcher signed per network profile, on an APFS clone of
the project, with a memory ceiling a watcher enforces from outside. Its guarantees are weaker than
the container's, and its verdict says so.

Plan text: *"Launchers, `stage`, watcher, host timeout, process-group kill. Acceptance: the native
column of the acceptance table passes; the original folder's checksum is unchanged after every run."*
The plan keeps this track with its author rather than delegating it: it is a judgement about what a verdict may claim.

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

- Reviewed: 8d2c699..82a491d (Tracks 3 and 5, security lens). 7 BLOCKER/SHOULD-FIX findings stand;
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

- Reviewed: 16d55b9 (security re-review). Four findings stand: F1 a pid-hopping chain (each process
  forks once and exits) beats the 50-round sweep in 20 of 20 runs — the verdict is `refused`, but the
  survivor keeps running unwatched, reads the next run's clone (created before the lock), and refuses
  every later native run; F2 the lock is per data directory while the containers are per user, so two
  data directories kill each other's runs (4 of 8 acceptance tests fail under parallel `cargo test`);
  F3 the work root carries a file from run 1 to run 2 with no escape; F4 the container match is a
  prefix, so an app signed `local.explosive-sandbox.zz-other-app` was SIGKILLed. Report:
  `rereview-e5f56ec.md` (not kept in the repository).
- Observation: App Sandbox confines signals to the same sandbox: a sandboxed `kill -0 <unsandboxed pid>`
  fails with `Operation not permitted`, while a sibling in the same sandbox can be signalled. But
  `kill(-1, 0)` from a lone sandboxed process returns 0, so whether `kill(-1, SIGKILL)` stays inside
  the sandbox is unknown — and a wrong guess kills the user's session. Not tested with a real signal.

### Second follow-up — the escape class, stated as one rule

- Ruling (class *a process escapes the run*, second round — F1, F2, F5): **no process in our
  containers ever runs unwatched.** One lock per user, at `~/Library/Caches/local.explosive-sandbox.native.lock`
  (home from `getpwuid`, never `$HOME`; opened `O_NOFOLLOW`), held from before the stage is created
  until the containers are empty. The pre-sweep runs before `Stage::create`. Each sweep pass sends
  SIGSTOP to every match as soon as it is found, then SIGKILL to all of them, with no pause between
  passes. After the run, the sweep continues for as long as any process remains, up to the run's
  timeout again (at least 10 s); past that the run is `refused` naming the survivors, and the lock is
  released only when they are gone — so later runs wait in the lock instead of running beside a
  survivor. Container matching is equality against the three `container_data(p)` paths (F4). Cost if
  wrong: a hopper that never stops holds the native backend busy; the residual is a question for the
  maintainer (plan Open questions).
- Observation (second follow-up, Claude — a run of the dispatch): baseline at 9d5eaf1 — `cargo test`
  90+11+3 pass; `--features integration -- --test-threads=1` 106+11+3 pass; `--features integration`
  in parallel 96 pass / 10 fail: 3 native (F2) and 7 container. The 7 container failures are not F2:
  `no_containers_left()` (src/backend/container.rs:1049-1056) asserts `container ls --all` is empty
  across the whole machine and its comment says "the suite runs on one thread". The re-review's "4 of 8"
  predates the container acceptance tests (9d5eaf1), so "the parallel run must pass" cannot hold for the
  container column without changing those tests, which are outside this dispatch's files. F2 is proved
  on the native subset run in parallel.
- Observation: `sandbox_container_path_for_pid` returns exactly
  `<getpwuid home>/Library/Containers/local.explosive-sandbox.offline/Data` (no trailing slash) for a
  sandboxed `sleep`; equality against that string is what the F4 match uses.
- Ruling (F3): native runs get their own root, `<data>/work/native/`, which is the launchers'
  read-write exception (launchers are re-signed); before each run, under the lock, every entry there
  except the new run's directory is removed through the descriptor helpers. Container stages live under
  `<data>/work/container/`. Cost if wrong: an interrupted native run's directory is deleted by the
  next one rather than kept for inspection.

### Second follow-up implemented (Claude, a run of the dispatch — rulings of the run, not maintainer decisions)

- Ruling: a native stage is built only by `NativeBackend::stage(run_id, project, files, cwd,
  output_cap, masks) -> Result<NativeStage, Refusal>` — `Stage::create_masked`'s arguments without the
  work root. It takes the per-user lock, pre-sweeps, cleans the containers and empties
  `<data>/work/native/`, then builds the stage there. `NativeStage` derefs to `Stage` (so
  `backend.run(&run, &native_stage)` type-checks through the trait) and, dropped unrun, releases the
  lock. The lock waits in a process-wide slot keyed by the run directory and a per-stage token;
  `run()` takes it and refuses (unkeyed, naming `NativeBackend::stage`) a stage that does not match it
  or lies outside the native root — the trait passes `run()` a stage already built, so nothing else lets
  the lock precede the stage. `Stage::create`/`create_masked` keep their signatures; `stage.rs` and `container.rs` are
  unchanged (container.rs names a work root only in its tests' temp directories). Cost if wrong: Track 6
  (dossier 007 line 39: "build the stage only through `Stage::create_masked`") must call
  `NativeBackend::stage` for native runs; holding an unrun native stage while asking for another
  blocks forever.
- Ruling: `run()` returns only when the containers are empty — after the post-run budget it keeps
  sweeping (`drain`) and then returns `refused` naming the pids, rather than leaving a background
  thread to hold the lock. A one-shot CLI that exits releases the `flock`, and a background sweeper would
  die with it and free the survivor. Same for a pre-sweep survivor in `stage()`. Cost if wrong: a chain
  that never stops makes `run()` (and the CLI or MCP call) never return, instead of only keeping the
  backend busy.
- Ruling: the F3 ruling's second half — container stages under `<data>/work/container/` — is not
  implemented here: no production code in `container.rs` builds a work root (only its tests, under their
  own temp directories), so it falls to Track 6, which builds the stages. Cost if wrong: if Track 6 put
  container stages under `work/native/`, the next native `stage()` would delete a live container run.
- Ruling: `sign_launchers(unsigned_dir, data_dir, runtime_prefixes)` drops its `work_root` argument
  and signs `native_root(data_dir)` = `<data>/work/native/` as the read-write exception, so a caller
  cannot sign a root the backend does not stage under. Cost if wrong: Track 6's `setup` passes one
  argument fewer; launchers signed before this must be signed again.
- Ruling: waiting for the lock is a blocking `flock`; the lock's directory `~/Library/Caches` is
  created when missing. A first version released an abandoned stage's lock only when another `stage()`
  in the same process noticed its directory was gone — an MCP server refusing after staging would have
  blocked every other process — so `NativeStage`'s `Drop` releases it instead. Cost if wrong: none
  known; the drop-unrun case is tested.
- Ruling: the deferred minor on `killpg` is closed — the watcher no longer signals the leader's group;
  on timeout or ceiling it runs a sweep pass on every sample until the leader is reaped. Cost if wrong:
  none observed; the suite's timeout and ceiling tests pass.
- Ruling: the acceptance tests time a run from after its stage is built (`run_in` returns that
  duration), because a test in parallel now waits on the per-user lock inside `stage()`; the bounds
  (5 s, 60 s) are unchanged. Cost if wrong: none — the verdict's `duration_ms` was already measured
  from the spawn.
- Ruling: the hopper test's heartbeat lives in the offline container's `Data/Library/` (kept by
  `clean_containers`, removed by the test), because the next run's `stage()` empties the native root and
  would delete a heartbeat kept in the run's own `tmp/`. Its oracles do not use the container match:
  `pgrep -f` on the chain's program path, the heartbeat's size, and the next run's start time against
  the chain's last heartbeat.
- Ruling: the tests count survivors (`survivors()`, and the hopper test's 2 s check) while holding the
  per-user lock without sweeping. Counting without it raced another test's live run in a parallel
  suite (seen once: `left: 1` after an `ok` hopper run under an unrelated planted fault). Under the lock
  no run is active, and a survivor another test's run swept first makes that run `refused` "before the
  run", failing that test. Cost if wrong: a survivor could be reported by a different test than the one
  that left it.
- Observation: faults planted once on the code as it stood before the confirmed-empty sweep (the last
  ruling below), each in a scratch copy, native subset run in parallel. That change touches none of the
  planted rules (matching, native-root cleanup, lock path, pause) — prefix match restored: `an_app_whose_bundle_id_shares_our_prefix_survives_a_run` red;
  native-root cleanup skipped: `a_run_cannot_read_what_a_previous_run_left_in_the_native_root` red;
  lock per data directory: 6 red, `two_data_directories_do_not_kill_each_others_runs` among them, with
  the loop, memory bomb, hostile-size, escape and hopper tests; 10 ms pause restored between sweep
  passes: nothing red — the hopper was still caught (`refused=false`, 6 heartbeats), because SIGSTOP on
  sight stops the chain where it is seen whatever the pause. The pause rule is therefore not guarded by
  any test.
- Observation: further plants on the hopper test (3 and 2 runs) — SIGSTOP removed, no pause: still
  caught (`ok`, 5-7 heartbeats), so neither rule is guarded on its own; pause and no SIGSTOP together
  (the 16d55b9 sweep): the chain ran about 9 s (875-998 heartbeats), one of two runs `refused`, and the
  test still passed because `run()` drains before returning; the same with the drain removed and the
  old 0.5 s budget: red both times, "the heartbeat grew after run()". What the hopper test guards is the
  class rule itself — `run()` never returns with a process left.
- Ruling: a sweep counts the containers as empty only after 3 passes in a row over at least 50 ms find
  nobody, rather than after one empty pass, and `drain` uses the same test. One pass can come up empty
  while a chain lives: the pid listed for it may fork and exit before it is queried, with its child
  born after the list was taken. Not observed — reasoned from the listing order. Cost if wrong: about
  100 ms more per native run (one confirmation before, one after).
- Observation: final gate — `cargo test` 90+11+3 pass; `--features integration -- --test-threads=1`
  110+11+3 pass; `--features integration` in parallel 103 pass / 7 fail, all 7 container tests at
  `no_containers_left()` (container.rs:1055), every native test passing (the native subset alone, in
  parallel: 15/15 three times); clippy `-D warnings` clean; `cargo fmt --check` clean; `check.sh` 69
  checks, 0 failed. `pgrep -fl 'hopper|launchers/|zz-other'` empty after every run. The test
  `an_app_whose_bundle_id_shares_our_prefix_survives_a_run` leaves
  `~/Library/Containers/local.explosive-sandbox.zz-other-app`, which the host cannot delete.
- Observation: with SIGSTOP on sight and no pause between passes, the 2-chain hopper was caught by the
  post-run sweep in 8 of 8 runs (`run()` returned `ok` in about 300 ms; 2-6 heartbeats written first) —
  the refused branch never ran. Command: the test `a_pid_hopping_chain_never_runs_beside_a_later_run`
  with a temporary print, 8 runs.

- Ruling (on the delegate's questions): Track 6 branches per backend and calls
  `NativeBackend::stage` for native; dossier 007 follows the per-user lock; `run()` that never returns
  while a chain lives stays, and the residual is the plan's open question; lock wait counts in
  `queuedMs` (dossier 007). The container acceptance tests now check only their own containers, so the
  integration suite passes in parallel (`cargo test --features integration`: 110 + 11 + 3) — cost if
  wrong: none.

- Ruling: no third review round now — the follow-up f7b5cc1 is read again by Track 7's security review of the whole branch, which comes before anything is released — cost if wrong: a defect in f7b5cc1 surfaces two tracks later.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
