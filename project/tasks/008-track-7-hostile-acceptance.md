---
vibe-ops-template: task@3
---

# Task: Track 7 — hostile acceptance and security review

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | [Plan-001](../plans/001-sandbox-verdict-milestone-1.md) (explosive-sandbox milestone 1), Track 7 |

---

## Context

Plan text: *"The full acceptance table on this Mac, with Activity Monitor's memory pressure staying out
of red; then a security review of the whole branch. Acceptance: the table, plus every review finding
fixed or recorded here with its reason."*

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `scripts/acceptance.sh` — the table through the built binary, `memory_pressure` sampled every 0.5 s during each row | S |
| 2 | P0 | the table run on this Mac, results below | S |
| 3 | P0 | security review of `main..plan-037`, split by concern, findings triaged | L |

## The table (release build, `scripts/acceptance.sh`, 2026-12-04)

| Row | apple-container | macos-native |
|---|---|---|
| gradual memory bomb, ceiling 512 MiB | `oom`, peak 512 MiB, memory `hard` | not run — the ceiling is `soft` (guardrail); first run gave `oom` at 777 MiB |
| infinite loop, timeout 3 s | `timeout`, 4.6 s wall | `timeout`, 3.6 s wall |
| fork bomb | `pid_limit` (pids 64) | `refused`, key `pids`, never run |
| tree-sitter with a `.dylib` grammar | not applicable | `ok` (`parse`), original untouched |
| `curl`/`wget` to 1.1.1.1, offline | `exit_nonzero` | `exit_nonzero` |

Memory pressure stayed `normal` on every row (`memory_pressure -Q`, sampled every 0.5 s). The
original project's checksum was unchanged after the whole table. No container or launcher process was
left running.

## Surprises & Discoveries

- Observation: `tree-sitter fuzz` always recompiles the parser through `xcrun`, which refuses to run
  inside App Sandbox (`xcrun: error: cannot be used within an App Sandbox.`), even with `--lib-path`.
  A compiler is therefore unavailable to any native workload. Evidence: the fuzz row's first run,
  `exit_nonzero` in 110 ms with that stderr; `tree-sitter parse --lib-path ./tiny.dylib` in the same
  clone returned `ok` with the parse tree.
- Ruling: the tree-sitter row proves its property — a macOS binary loading a `.dylib` grammar from the
  clone, original untouched — with `parse`; a fuzz harness must be built on the host and run as a
  binary — cost if wrong: the plan's success criterion names fuzzing, and a user who expects
  `tree-sitter fuzz` to work natively is refused by the toolchain, not by us. The docs must say so.
- Observation: the native soft ceiling overshoots by up to one allocation step. The gradual bomb
  doubles its string every 0.2 s; the watcher (50 ms) saw 777 MiB against a 512 MiB ceiling before it
  killed. The verdict reports the real peak, so it does not lie.
- Observation, fixed in this track: `macos-native` accepted a spec asking `limits.pids` and ran it with
  no process limit (`enforced.pids: none`) — against the invariant "refuse, never fall back". Evidence:
  `{"argv":["/usr/bin/true"],"backend":"macos-native",…,"limits":{"pids":64}}` → `ok`. Now a native
  spec that asks `pids` or `cpus` is refused naming the key; the policy's own defaults still apply
  silently (they are the user's, and `enforced` reports what held). Test:
  `a_limit_native_cannot_enforce_is_refused_when_asked`.
- Decision (maintainer, plan Decision Log): the native memory-bomb row left `scripts/acceptance.sh` —
  the guardrail admits a hostile workload only where `enforced` is `hard`; the small native memory
  integration test stays.
- Observation: the container fork-bomb row was first refused with "the spec needs `project`, `files`,
  or both" — a spec with neither is refused on every backend. The script now passes the fixture.

- Reviewed: 17a25cc..afb7735, security lens, three reviewers split by concern. Reports
  (not kept in the repository): `sec-native.md`, `sec-container.md`, `sec-cli-mcp.md`.
- Observation: reproduced by hand — a project that ships `Z.app` (host-cloned, so no
  quarantine) escapes App Sandbox through LaunchServices: the workload `/usr/bin/open -g -j -n Z.app`
  got verdict `ok` with `filesystem: clone`, while Z ran as the user outside every sandbox and wrote a
  file into the original project. Parked for the maintainer (plan Open questions).

### Follow-up after the whole-branch review

- Ruling (container, finding 1 — the second instance of *a process escapes the run*, now in the guest):
  the counters exec first writes `1` to `work/cgroup.kill` and waits for `cgroup.events` `populated 0`
  (bounded, else the run is refused), then reads; `tree: contained` then holds before the read, not
  only after `container stop` — cost if wrong: none.
- Ruling (container, finding 2, part a): the container runs `--read-only --tmpfs /tmp` (probe line
  `rootfs-readonly`), so the guest's own disk takes no writes; the bound on `/work` waits on the
  maintainer — cost if wrong: a workload expecting a writable `/` outside `/tmp` and `/work` fails.
- Ruling (container, findings 3–5): a mask with a trailing `/`, `./` or `//` is normalised at load, and a
  mask that still contains `.` or `..` components is refused; the native refusal names `none` instead
  of a field `Enforced` lacks, and `resolve`'s doc lists `pids`/`cpus`; the workload runs with
  `exec -- "$@"`.
- Ruling (CLI/MCP, findings 1, 2, 4): the queue wait gets a deadline (the run's timeout, at least 60 s)
  and refuses past it; `sandbox_run` checks rmcp's cancellation token in the queue loop and before the
  stage and the run; at most 4 `sandbox_run` calls are pending, the rest refused at once, so
  `sandbox_validate` stays answerable; the server shuts down with a 5 s timeout. The data directory,
  `policy.json` and `launchers/` must be owned by the user with no group or other write bit, checked
  through descriptors at `setup` and at every run. Schema errors are collected with `take`.
- Ruling (CLI/MCP implementation, a ruling of the run, not a maintainer decision): `Queue::acquire_unless`
  (queue.rs) takes a `cancelled` check beside the deadline and `acquire` calls it with `|| false`;
  `run_text_unless` (run.rs) is the cancellable entrance and `run_text` stays the CLI's — cost if wrong:
  one more public queue method.
- Ruling (same run): the queue wait is `max(timeout, 60 s)` and past it the refusal reads "queue wait ended
  after N s without a free slot" — unkeyed, since no policy key is at fault. `drive` takes the wait as a
  parameter so a unit test uses 300 ms, not 60 s.
- Ruling (same run): the pending cap counts runs waiting and running (4), and the refusal for the fifth is
  an unkeyed `refused` verdict (a result, not a tool error), no backend — cost if wrong: a client that
  expects an error frame gets a verdict.
- Ruling (same run): rmcp already drains in-flight work for 5 s after stdin closes, so the runtime's own
  `shutdown_timeout` is 500 ms (not 5 s): the server exits about 5.5 s after stdin closes with a run it
  cannot stop. A run in progress is abandoned, not stopped (the native launcher child may finish alone).
- Ruling (same run): `data::check_private` checks the data directory, its `policy.json` and `launchers/`
  by `fstat` on descriptors opened with `O_NOFOLLOW` (a link is refused), owner = effective uid and no
  group/other WRITE bit (read bits are allowed: a 0755 directory passes). `run` calls it before the policy
  is parsed; a `--policy` file outside the data directory is not checked. A part that is absent passes.
  The owner branch has no test (needs another user); the mode branch has.
- Observation: the native `RunLock::take` wait (native.rs, frozen) still has no deadline and no
  cancellation check; a cancelled call that is already past the queue waits there. Fits the parked slice.
- Observation: the MCP-level tests reach the queue only on a backend that probes, so they run under
  `--features integration` with signed launchers; the unit tests in run.rs prove the same cancel and
  deadline paths without a backend.
- Decision (maintainer): native — a spike stacking a second sandbox profile that denies LaunchServices;
  if it fails, `filesystem`/`network`/`tree` report `best-effort`; F2–F5 are fixed either way. Container
  disk — Apple `container` 1.7.1 has no VM disk option and `/work` is a host bind mount, so a policy key
  `diskMiB` with a `disk_limit` verdict.

- Ruling (container follow-up, implemented): with `--read-only` the rootfs refused `mkdir /run/es`, so the
  gate's directory is its own `--tmpfs /run/es` that setup `chmod 755`s before `mkfifo` — uid 1000 can open
  the FIFO but, the directory being root's and the FIFO root's, cannot replace it — cost if wrong: a
  workload could write into `/run/es` if the mode were left at the tmpfs default 1777.
- Ruling (container follow-up): masks are normalised inside `compile_mask` (leading `./`, doubled and
  trailing `/` dropped), so policy load and `Stage` (frozen, it calls `compile_mask`) agree with no edit to
  `stage.rs`; a mask left with a `.` or `..` component, or with none, is refused — cost if wrong: a policy
  that spelled `a/./b` stops loading.
- Observation: the review's late-fork evasion (`watch.sh`) cannot yield `pid_limit` after the fix: the
  kill at the head of the counters exec leaves the watcher (which detects the exec by polling `/proc`)
  no time to fork, so the verdict is `ok` and `late` is never written.
- Ruling: the `watch.sh` test asserts the property — `late*` never in `changedFiles`, verdict `ok` or
  `pid_limit` — rather than `pid_limit`; passed 3/3, and went red with the counters read moved before
  `cgroup.kill` — cost if wrong: none, `pid_limit` was never the property.
- Ruling: `container_infinite_loop_times_out_from_the_host`'s wall bound widens 10 s → 20 s — under the
  parallel suite it took 10.008 s (a dozen VMs booting), alone 4 s; the verdict and `durationMs` remain
  the proof — cost if wrong: a host timeout slower by up to 10 s would go unseen by that bound.

### Native slice and the container disk ceiling

- Observation: a second sandbox profile cannot be stacked from inside App Sandbox —
  `sandbox_init`, `sandbox_init_with_parameters` and `sandbox_compile_string` + `sandbox_apply` all
  return EPERM in the launcher. The LaunchServices escape (`open -n`, `open -a`, `open -b`,
  `launchctl submit`, `osascript`) stays open, reproduced by
  `a_run_cannot_start_a_project_app_through_launchservices`, kept `#[ignore]`d as the only
  reproduction.
- Decision applied (maintainer's fallback): native reports `filesystem: best-effort` and, offline,
  `network: best-effort` — new `BestEffort` variants of both enums in `verdict.rs`; `tree` was already
  best-effort. The redesign that would close it (the launcher applying a full profile of its own instead
  of the entitlement-based App Sandbox) breaks the per-container process discovery the sweep and the
  watcher rely on — a later plan, not this track.
- Ruling: F2 — `stage::reset_dir` replaces a native root that is a file, a link, frozen or mode 000,
  following no link; survivors refuse keyed `setup` naming the path and the repair.
- Ruling: F3 — `unprotect` clears `UF_IMMUTABLE`/`UF_APPEND` (`fchflags`) and strips ACLs
  (`acl_set_fd`) on no-follow descriptors; `UF_COMPRESSED` is kept (clearing it corrupts compressed
  files); a system-flagged survivor refuses keyed `setup` — cost if wrong: an `schg` entry blocks native
  runs until removed by hand.
- Ruling: F4 — the launcher forks a watcher before `execv` that waits on the host's exit (kqueue
  `EVFILT_PROC`) and sweeps its own sandbox container; it lists processes with `sysctl(KERN_PROC_UID)`
  because `proc_listpids` and kin return EPERM inside App Sandbox; a watcher that cannot arm refuses the
  run (exit 126) — cost if wrong: a workload can kill its own watcher, which matters only if the host
  dies afterwards.
- Ruling: F5 — paths inside the run root are checked with `fstatat(AT_SYMLINK_NOFOLLOW)` per component
  after lexical `..` folding; host paths (`/bin/sh`, Homebrew shims) still follow links.
- Ruling: F6 — `RunLock::take_until` and `NativeBackend::stage_until` give the native lock the queue's
  wait and cancellation; `run.rs` calls `stage_until` with the same wait.
- Ruling: `disk_limit` sits after `oom` and before `pid_limit` (`refused > timeout > oom > disk_limit >
  pid_limit > exit_nonzero > ok`) — a disk kill is a host decision and explains the signal better.
- Ruling: policy `diskMiB` default 2048, max 8192; the ceiling bounds the clone's total allocated size
  (`st_blocks` × 512, hard links once), not its growth — APFS clones report shared blocks in full, and a
  delta could be evaded by deleting cloned files; a project already over the limit is refused keyed
  `diskMiB` before any container starts — cost if wrong: projects over 2 GiB need a policy edit.
- Ruling: the walk (`openat(O_NOFOLLOW)`/`fstatat(AT_SYMLINK_NOFOLLOW)`, its own thread every 100 ms)
  fails closed as `disk_limit` when it cannot finish — budget 1M entries, 2 s, depth 64, or an unreadable
  directory — because `refused` means "never ran"; one last walk after the workload ends decides too, and
  `diskPeakMiB` is a lower bound — cost if wrong: a benign `chmod 000` directory kills the run.
- Ruling: `enforced.disk` is the `Strength` enum (`soft` for the polled clone, `none` on native, `hard`
  reserved for the disk-image mode after milestone 1); native asking `diskMiB` is refused keyed `diskMiB`.
- Observation: measured — 1 GiB into `/work` under `diskMiB` 128 gave `disk_limit`, `diskPeakMiB` 196
  (68 MiB over), and the host's free space dropped 211 MiB.
- Observation: `Stage::changed_files` walks the clone after a kill; whether it has an entry budget
  against millions of tiny files was not checked.

### Second review round (`2880ab0..07b5365`, security lens)

- Reviewed: report `sec-round2.md` (not kept in the repository). Finding 5 (no `diskMiB` test) was false —
  the tests live in `src/backend/container.rs`, the reviewer grepped `tests/` only.
- Observation: the container disk ceiling missed a file deleted while still open (`diskMiB` 128, 1000
  MiB written, verdict `ok`); probed by hand: the host's
  `com.apple.Virtualization.VirtualMachine` process holds the deleted file open under the clone path,
  with its size, so the host can count it through `libproc` without trusting the guest. Maintainer
  chose that (plan Decision Log).
- Ruling: `src/backend/openfiles.rs` identifies the run's VM as the user's
  `com.apple.Virtualization.VirtualMachine` process holding a directory descriptor on the canonicalised
  clone — `container inspect` names no VM pid; none after 5 s, or more than one, refuses the run
  unkeyed — cost if wrong: a future VM that does not hold the share directory open refuses every run.
- Ruling: each poll adds the VM's open regular files under the clone (path compared by components,
  `vst_blocks` × 512), skipping any `(dev, ino)` the walk saw; `vst_dev` is not used, since the
  container's `rootfs.ext4` sits on the same device. A VM gone or a `libproc` failure fails closed as
  `disk_limit`; `enforced.disk` stays `soft`. Measured: 1000 MiB into a deleted-open file under 128 MiB →
  `disk_limit`, peak 212 MiB, host free-space drop 218 MiB.
- Ruling: `DiskWatch::settle` samples with open files before `container stop` (the VM is gone after it);
  the final sample after the stop is walk-only — cost if wrong: a file deleted-while-open after the
  settle escapes, but the cgroup is already killed then.
- Ruling: the two free-space-sampling tests serialise on a static mutex — in parallel each saw the other's
  writes; under that contention the deleted-file peak reached 1001 MiB, so the soft overshoot grows with
  load.
- Ruling: native finding 2 — cleanup unfreezes an entry through its parent descriptor
  (`setattrlistat` with `FSOPT_NOFOLLOW`, then `fchmodat` with `AT_SYMLINK_NOFOLLOW`) without opening
  it, and a directory below the depth cap is renamed to `.deep-N` in the cleaned root and drained from
  there; the `Sweep` budget is 2^24 entries — cost if wrong: a future SDK that changes the `attrlist`
  layout would silently skip the flag clearing.
- Ruling: native finding 3 — the watcher is double-forked, so it is not the workload's child yet stays
  in the launcher's sandbox container; a program that reaps every child now ends `ok`.
- Ruling: native finding 4 — the launcher's argv gained a leading host pid
  (`launcher <host-pid> cwd home tmp program args…`), and the launcher refuses (exit 126) when
  `getppid()` differs; an environment variable was rejected because it would reach the workload.
- Observation: an entry with a deny-write-security ACL and mode 000 cannot be cleared without an open;
  it still fails closed as a `setup` refusal.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
