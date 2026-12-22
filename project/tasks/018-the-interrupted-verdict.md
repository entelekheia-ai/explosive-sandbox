---
vibe-ops-template: task@3
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# Task: The interrupted verdict — a run stopped from outside is not refused

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-003](../plans/003-the-run-state-format.md), Track 5 |

---

## Context

Track 5 of Plan-003. `src/backend/container.rs` reads the cgroup counters through `container exec` after the
workload ends; when the VM is gone, that read fails and the whole run becomes `refused`, with no output and a
duration of zero, though `refused` means "never ran". The same shape exists at every fallible step after the
workload was released.

Files owned: `src/verdict.rs`, `src/backend/`, the verdict lists in `README.md`,
`docs/explanation/sandbox-verdict-design.md` and the `sandbox_run` description in `src/mcp.rs`, the journal's
handling of the reason in `src/journal.rs` or `src/state.rs`, the fixture list in `src/main.rs` and
`tests/fixtures/run-state/journal-interrupted.json`. Track 4 runs at the same time in another worktree and
owns `src/setup.rs`, `src/data.rs`, the plugin's files and the rest of `README.md` and `src/main.rs`.

Gate: `cargo test`, `cargo clippy --all-targets --features integration -- -D warnings`,
`cargo fmt --check` and `./scripts/check.sh`, and `cargo test --features integration` with the container system running.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The kind, its reason and its place in `decide` | S |
| 2 | P0 | The container backend | M |
| 3 | P0 | The native backend | S |
| 4 | P0 | What a hostile workload can do with it | M |
| 5 | P1 | The documents, the schema's readers and the fixture | S |

### 1. The kind, its reason and its place in `decide` — P0

**What:** `VerdictKind::Interrupted`; the verdict gains `interruption`, a sentence, set exactly when the kind
is `interrupted`; `Observations` says whether the run was interrupted.
**Change:** `refused > timeout > oom > disk_limit > pid_limit > interrupted > exit_nonzero > ok`.

### 2. The container backend — P0

**What:** from the release of the workload on, no step returns `Err`. The output, the changed files, the
duration and every measurement that could be made are kept.
**Change:** a failure of the release itself is `interrupted` too: the command may have run, and `refused`
claims it did not. When the counters cannot be read, `peakMiB` is `null` and the reason says that an `oom`
or a `pid_limit` could not be ruled out.

### 3. The native backend — P0

**What:** a failed wait, and survivors past the sweep, end as `interrupted` with the reason they had.
**Change:** the guarantees around the native lock and later native stages stay as they are.

### 4. What a hostile workload can do with it — P0

**What:** tests in the container backend that try, from inside, to end the VM or make the counters
unreadable, after an `oom` and after hitting the process limit.
**Why:** `interrupted` must not become a way to hide a verdict unnoticed.
**Change:** what the tests show is written into the verdict's documentation.

### 5. The documents, the schema's readers and the fixture — P1

**What:** every list of verdict kinds names the new one, the MCP description lists the real kinds, and a
fixture shows the entry. With `--secure` the interruption's text is omitted, as a refusal's is.

## Implementation order

- [ ] P0 — a test that stops the container of a working run, failing with `refused` before the change
- [ ] P0 — the kind and `decide`
- [ ] P0 — the two backends
- [ ] P0 — the hostile tests
- [ ] P1 — the documents and the fixture

## Surprises & Discoveries

- Ruling: the reason has a field of its own, `interruption`, and `refusal` stays reserved to `refused` —
  readers take `refusal` as proof that nothing ran — cost if wrong: one more nullable field in the verdict.
- Ruling: `interrupted` comes after every limit and before `exit_nonzero` and `ok` — a limit somebody
  observed explains the end better, and an exit code beside a lost measurement cannot be trusted to be the
  whole story — cost if wrong: a run that ended well and lost its counters is not `ok`.
- Ruling: `exitCode` and `signal` are `null` when the run is `interrupted` — with the VM gone they are those
  of the `container exec` client, not the command's — cost if wrong: a real exit code is dropped when only
  the counters were lost.
- Ruling: a native command killed by a signal from outside stays `exit_nonzero` with its `signal` — the host
  observed the whole run and cannot tell who sent the signal — cost if wrong: that case is not told apart.
