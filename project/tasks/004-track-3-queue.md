---
vibe-ops-template: task@3
---

# Task: Track 3 — the queue

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | [Plan-001](../plans/001-sandbox-verdict-milestone-1.md) (explosive-sandbox milestone 1), Track 3 |

---

## Context

CLI invocations and the MCP server are separate processes, so the limit on concurrent runs and the
global memory budget live on disk: slot files under a queue directory, locked with
`std::fs::File::try_lock` (stable since Rust 1.89). No daemon. A slot held by a process that died is
released by the kernel, because the lock dies with the file descriptor.

Plan text: *"`queue` module. Acceptance: tests with two processes show the second waits while the
first holds the only slot, a slot held by a killed process is released, and a run whose ceiling
exceeds the remaining budget waits with `queuedMs > 0`."*

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `src/queue.rs` — `Queue`, `Slot`, `QueueError` | M |
| 2 | P0 | a hidden `queue-hold` subcommand, used only by the two-process tests | S |
| 3 | P0 | `tests/queue.rs` — the three acceptance tests through the built binary | M |

### The API (Track 6 calls this; keep it exactly)

```rust
pub struct Queue { /* dir, budget_mib, max_concurrent */ }
pub struct Slot { /* the locked File; index; ceiling */ }   // Drop releases the lock
pub enum QueueError { Io(std::io::Error), NeverFits { ceiling_mib: u64, budget_mib: u64 }, TimedOut }

impl Queue {
    pub fn new(dir: PathBuf, budget_mib: u64, max_concurrent: u32) -> Queue; // from QueuePolicy
    /// Blocks until a slot is free AND the ceilings of all held slots plus `ceiling_mib` fit the
    /// budget. Returns the slot and the milliseconds spent waiting.
    pub fn acquire(&self, ceiling_mib: u64, deadline: Option<Instant>) -> Result<(Slot, u64), QueueError>;
}
```

### How it works

- Files under `dir`: `queue.lock` (the selection mutex) and `slot-0` … `slot-<max_concurrent - 1>`.
  `dir` is created with mode `0700` if missing; the files with `0600`.
- One acquisition attempt: take `queue.lock` with a **blocking** `lock()`; for each slot file,
  `try_lock()` — success means free (keep the first free one locked, release the others), `WouldBlock`
  means held, and its ceiling is read from the file; if a free slot exists and the held ceilings plus
  `ceiling_mib` fit `budget_mib`, write `ceiling_mib` into the chosen slot (truncate, write, flush) and
  keep its lock; release `queue.lock` in every case.
- No fit: release what was taken, sleep, retry. Sleep starts at 20 ms and doubles to a 250 ms cap.
  `deadline` passed → `TimedOut`.
- `ceiling_mib > budget_mib` → `NeverFits` at once, never a wait (the policy's `resolve()` already
  refuses this; the queue checks again because it must not spin forever).
- A held slot whose content does not parse counts as `budget_mib` (conservative: it blocks the budget
  rather than overcommit), and the case gets a test.
- A slot file left behind by a dead process is free by construction: the kernel dropped its lock. The
  stale ceiling inside is overwritten on the next take.

### `queue-hold` (hidden)

`explosive-sandbox queue-hold --dir <d> --budget-mib <n> --max-concurrent <n> --ceiling-mib <n>
--hold-ms <n>` acquires a slot, prints one line `acquired queued_ms=<n>` and flushes, sleeps
`hold-ms`, then exits releasing it. `#[command(hide = true)]`. It exists so the tests can use real
processes, since the crate has no library target.

### The tests (`tests/queue.rs`)

1. **Second waits for the only slot.** Process A holds the single slot (`--max-concurrent 1`) for
   about 1500 ms; process B, started once A printed `acquired`, prints `queued_ms` ≥ 1000.
2. **A killed holder releases its slot.** Process A holds for 60 s; the test SIGKILLs it after
   `acquired`; process B then acquires with `queued_ms` < 1000.
3. **Budget wait.** `--max-concurrent 2`, budget 1000: A holds 700 MiB for about 1500 ms; B asks
   600 MiB and prints `queued_ms` ≥ 1000; a third run asking 200 MiB while A holds acquires at once
   (it fits beside A).
4. Unit tests in `queue.rs`: `NeverFits`, `TimedOut` with a deadline, an unparsable held slot blocking
   the budget.

Every test gets its own `tempfile` directory. Timing assertions keep wide margins: CI-free, but a
loaded laptop must not flake.

## Implementation order

- [x] P0 — `queue.rs` and its unit tests
- [x] P0 — `queue-hold`
- [x] P0 — the three process tests
- [x] P0 — gate: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`,
      `./scripts/check.sh`

## Surprises & Discoveries

- Ruling: the queue has no wait limit of its own in the run spec; `deadline` exists for tests and for
  a later caller that wants one — cost if wrong: a run queued behind a stuck one waits until that one's
  host timeout kills it, which bounds the wait anyway.
- Ruling: `Slot` exposes `index()` and `ceiling_mib()` accessors and `QueueError` implements `Display` and `Error` — Track 6 needs to print it and the dossier left the accessors open — cost if wrong: dead code a later track may drop.
- Ruling: the process tests call `queue-hold` with `--hold-ms 0` for the waiter and have B print before exiting, and the budget test starts the fitting 200 MiB run before the 600 MiB one — so the fitting run is certainly observed while A holds — cost if wrong: none.
- Ruling: `cargo fmt` was run over the crate; it changed only the formatting of `src/main.rs` lines this track added — cost if wrong: none.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
