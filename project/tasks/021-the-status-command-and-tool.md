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

# Task: The status command and the sandbox_status tool

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-004](../plans/004-the-status-command-and-the-pane.md), Track 2 |

---

## Context

Track 2 of Plan-004 gives the status document its two channels. At the end, `explosive-sandbox status` prints a
document that validates, `sandbox_status` answers while four `sandbox_run` calls are in flight, and a data
directory with a group-writable root gives a refusal and exit code 2.

Files owned: `src/main.rs` and `src/mcp.rs` for the two entrances, `src/status.rs`, `tests/status.rs`,
`tests/mcp_bounds.rs`, `README.md`.

Gate: `cargo test`, `cargo clippy --all-targets --features integration -- -D warnings`, `cargo fmt --check`,
`./scripts/check.sh`, and `cargo test --features integration --test mcp_bounds`. Never the whole integration
suite: `tests/container_service.rs` stops the container system for every process of the user.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The command and the tool | S |

### 1. The command and the tool — P0

**What:** `status [--recent N]` and `sandbox_status {recent?}` over `status::output`.
**Why:** the pane polls the tool, Claude reads it before a run, and the macOS app starts from the command.
**Change:** as in the plan's Design.

## Implementation order

- [x] P0 — the command and the tool

## Surprises & Discoveries

- Ruling: Track 2 ran in the main loop, not in an implementer as the plan's entry says — the contract had just
  been written there and the change is two entrances — cost if wrong: none for the result.
- Ruling: `recent` over 100 is refused, not cut to 100 — a request is refused, never changed in silence — cost
  if wrong: a caller has to ask again.
- Ruling: `sandbox_status` reads once at a time and refuses after five seconds — the queue's lock is waited for
  without a limit, so a process stopped while it holds the lock would keep a caller that polls waiting, one
  thread per call — cost if wrong: a refusal under a very slow disk. The command has no such limit; its caller
  can end it.
- Ruling: a refusal is `{"ok": false, "refusal": …}`, the shape `validate` uses, and the document has no `ok` —
  cost if wrong: a reader has to test for `ok: false` before it reads the document.
- Reviewed: 01fe93b and 7e04e8d, on Opus with the security lens. No BLOCKER, three SHOULD-FIX, four NOTE, fixed: the
  timeout's refusal named the queue also when the journal was held (1); no test guarded the single reader (2);
  the tool's description did not say that project names are untrusted (3); text under an unknown member of a
  refusal, and output in an unknown form (4); four sentences (5, 6, 7).
- Deferred minor: text a later version adds beside the verdict, in `data` itself, is shown, cut to size. Those
  members describe the run; output belongs to the verdict.
- Deferred minor: the number of waiters has no limit in the document. One server adds at most four, and only a
  process of the same user can add more.
- Observation: `the_mcp_server_lists_both_tools_with_the_spec_schema` in `tests/refusals.rs` expected two tools and
  failed from 7e04e8d until 357f5f0, unseen because the test output was filtered and the commit did not depend on it.
