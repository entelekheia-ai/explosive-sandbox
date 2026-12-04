---
vibe-ops-template: task@3
---

# Task: Track 4 — the apple-container backend

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | Plan-001 (explosive-sandbox milestone 1), Track 4 |

---

## Context

The container backend is the one whose verdicts may say `hard`: a Linux VM per run under Apple
`container` 1.7.1, its memory and process count bounded by cgroup v2 limits the workload cannot
rewrite. Every assumption below names the line of `scripts/probe-container.sh` that proves it
(Track 1).

Plan text: *"Argument builder (pure, unit-tested against the Track 1 facts), runner, guest cgroup
wrapper, OOM mapping. Acceptance: the container column of the acceptance table passes in an
integration suite gated on `container` being present."*

The column: gradual memory bomb, ceiling 512 MiB → `oom`, `peakMiB` ≈ ceiling, `enforced.memory:
"hard"`; infinite loop, timeout 3 s → `timeout`; fork bomb → `pid_limit`; `curl` offline → non-zero
exit, no egress. The original folder's checksum is unchanged after every run.

## Decisions taken for this track

- **Project admission** (Decision Log, 2026-12-04, maintainer): `projectPaths` (absolute, empty by
  default) admits a `project` for every backend; `nativePaths` stays the narrower list for
  `macos-native`; `masks` (globs relative to the project root, user-owned) remove every match from the
  clone before the workload starts.
- **The container mounts the run's clone, never the original** (same decision). Ruling: the clone is
  mounted read-write at the spec's `cwd` root (`/work`), so `changedFiles` works the same on both
  backends; the host reads it back only through the descriptor-based snapshot of Track 5's follow-up —
  cost if wrong: a guest can plant symlinks in the clone, which the host never follows. `AGENTS.md`'s
  invariant "a read-only mount for the container backend" is rewritten to say the clone is mounted.
- Offline profile: `--network none` (`net-none`). Mount sources are directories only (`mount-dir-only`).
- Memory: the guest root cgroup's `memory.max` equals `--memory` (`cgroup-root`); a bomb exits 137 with
  `oom_kill 1` (`oom-kill`). The guest sees less than requested (`vm-memtotal`: 359 MiB for 256M).

## Work items

| # | Priority | Item | By | Effort |
|---|---|---|---|---|
| 1 | P0 | `policy.rs`: `projectPaths`, `masks`; `resolve()` refuses a `project` outside `projectPaths` (key `projectPaths`), keeps `nativePaths` as the native gate | implementer | S |
| 2 | P0 | `stage.rs`: apply `masks` after the clone, through the descriptor walk; masked paths never appear in `changedFiles` | implementer | S |
| 3 | P0 | `src/backend/container.rs` — argument builder, pure, unit-tested against each probe line | implementer | M |
| 4 | P0 | the pid arrangement proved end to end (below) | main loop | M |
| 5 | P0 | runner: start, timeout from the host (`container stop`), read counters, map to `RunOutcome` | main loop | M |
| 6 | P0 | integration suite, the container column, gated on `container` and `--features integration` | main loop | M |

### The pid arrangement — to prove before the runner is written

`enforced.pids: "hard"` is claimed only when the workload is confined by a limit it cannot rewrite and a
process outside the workload reads `memory.*` and `pids.*` after it ends. Ruled out: busybox `setpriv`
(no uid change) and `--user` with `nproc` (the workload's shell dies, so nothing reads the counters).
Candidate, from the Track 4 notes: a root supervisor container (`run -d --rm … sleep`); a root `exec`
creates child cgroup `work` with `pids.max` and `memory.max`, moves the workload's pid into it, and
releases it through a FIFO; the workload runs as uid 1000, which cannot rewrite `pids.max`; the reader
lives in a sibling cgroup, so the workload's pid budget never starves it. `--memory` is the ceiling plus
a headroom so the reader survives an OOM inside `work`. If no arrangement holds, the fork-bomb row
reports what was enforced and the gap is parked for the maintainer.

## Gate

`cargo test`; `cargo test --features integration -- --test-threads=1`; `cargo clippy --all-targets
--features integration -- -D warnings`; `cargo fmt --check`; `./scripts/check.sh`.

## Implementation order

- [ ] P0 — items 1–3 (implementer, after Track 5's follow-up lands: it owns `stage.rs` now)
- [x] P0 — the pid arrangement (Surprises & Discoveries, first entry)
- [ ] P0 — runner and the container column
- [ ] P0 — gate

## Surprises & Discoveries

- Observation: the pid arrangement holds end to end on `container` 1.7.1, `alpine`. Evidence, one
  container `run -d --rm --init --network none --memory 384M alpine sleep 300`:
  1. root `exec`: `mkdir sup work`, every pid of `/` into `sup`, `+pids +memory` into `/`'s
     `cgroup.subtree_control` (the container's `/` is a namespaced non-root cgroup, `cgroup.type`
     `domain`, so it must be emptied first), `sup/pids.max 64`, `work/pids.max 32`, `work/memory.max`,
     a FIFO `/run/es/gate` mode 666. Later `exec`s land in `/sup`.
  2. `exec --user 1000:1000`: `read < gate || exit 124`, then `[ "$(cat /proc/self/cgroup)" =
     "0::/work" ] || exit 125`, then `exec` the workload — the gate fails closed.
  3. root `exec`: every uid-1000 pid into `work/cgroup.procs`, then `echo go > gate`.
  Results: a fork bomb held at `pids.peak` 32, `pids.events` `max 93`, the workload's exit status 0 —
  so `pid_limit` is read from `pids.events`, never from the exit; `cgroup.kill` then empties `work`
  (`pids.current` 0); an `awk` memory bomb in `work` with `memory.max` 128M exited 137 with
  `memory.events` `oom_kill 1` and `memory.peak` 128 MiB, and the root reader in `sup` answered
  afterwards. uid 1000 cannot write `work/pids.max`, `work/cgroup.procs` or `sup/cgroup.procs`
  (`Permission denied`).
- Observation: without `--init`, `sleep` is PID 1 and never reaps, so a fork bomb's orphans stay as
  zombies counted in `pids.current` and `cgroup.kill` leaves 31 of 32 — the next workload in `work`
  cannot fork. Evidence: `after-kill=31` without `--init`, `after-kill=0` with it.
- Observation: the first attempt released the gate with the workload still in `sup` — the move had
  failed on a stale pid and the release ran anyway — and an unconfined fork bomb saturated the
  container until `container stop`. Hence step 2's check: the workload refuses to start outside `work`.
- Ruling: the arrangement above is the runner's design; `--memory` is the ceiling plus a 128 MiB
  headroom for `sup` — cost if wrong: the global budget undercounts by the headroom and the VM
  overhead, which Track 7 measures.

- Ruling: masks use the `glob` crate (0.3, already in `Cargo.lock` through a build dependency; `globset`
  is not in the local registry cache) — matched with `require_literal_separator` and case-insensitively
  (the project's volume may be case-insensitive) — cost if wrong: a mask also hides a differently cased
  sibling.
- Ruling: `Stage::create` keeps its signature and delegates to the new `Stage::create_masked(…,
  masks)`; masks are not a `ResolvedRun` field — the caller passes `&policy.masks`. Masks apply after
  the clone and before inline files and the snapshot; an inline file matching a mask is written (the
  caller's own). Walk depth beyond 64 or a mask that cannot be removed refuses the stage — cost if
  wrong: the runner must pass `policy.masks` or masks silently do not apply.
- Ruling: `projectPaths` and `masks` are `#[serde(default)]` so a policy file written before them
  loads (and then admits no project); `masks` entries that are empty, absolute, hold `..` or are not
  valid globs are a `policy` refusal at load. `nativePaths` does not imply `projectPaths`: both must
  hold for `macos-native`, and `projectPaths` is checked first — cost if wrong: a native-only user
  lists a path twice.
- Ruling: the builder returns `Vec<Vec<String>>`, each starting with `container`, indexed by the
  `START/SETUP/WORKLOAD/RELEASE/COUNTERS` constants; workload env defaults `HOME`/`TMPDIR` to `/tmp`
  (spec env overrides); supervisor `sleep` lasts timeout + 60 s; `--cpus` from the resolved limits; a
  non-`offline` network, a comma in the clone path, or a bad name is refused — cost if wrong: the
  runner adjusts the constants or the defaults.
- Observation: the builder's five invocations were run once by hand (a scratch test dumped them) on
  `container` 1.7.1 against a 0777 scratch clone: uid 1000 in `0::/work`, wrote `/work/out.txt`,
  `pids.peak 32`, `pids.events max 1`, counters read from `sup`. Not shown: a clone owned by the
  host user with mode 0700 (the stage's default) — whether uid 1000 can write it is the runner's to
  prove.
- Observation: `AGENTS.md` still says "a read-only mount for the container backend"; the ruling above
  says the clone is mounted read-write (not in this run's file set).

- Ruling (main loop, on the implementer's `create_masked` ruling): masks fail open if a caller uses
  `Stage::create` — so Track 6's runner MUST build every stage through `create_masked(…, &policy.masks)`,
  and Track 6's acceptance MUST include a test that a masked file is absent inside a run started through
  `run`, on both backends — cost if wrong: a refactor of 13 test call sites deferred to Track 6.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
