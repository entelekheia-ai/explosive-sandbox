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

# Task: The answers of `verify` that are kept

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), Answers |

---

## Context

`Verification` in `crates/core/src/state.rs` is what is kept, `journal::record_verification` and `journal::verifications` write and read it, and
`status` and `run_data` give the last one. `src/verify.rs` makes it of a report or a refusal, and `src/main.rs` asks for it after a run.

Done means: the acceptance the plan states, with the tests in `src/verify/tests.rs`, `crates/core/src/status.rs` and `tests/provenance.rs`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The form, the file and the reading | M |
| 2 | P0 | `run --verify` | S |

## Surprises & Discoveries

- Observation: a comparison went on after its client had cancelled the call, and held one of the four places of the MCP server. Evidence: a review
  counted the addresses asked. It ends now with the call, within the ten seconds a download may stand still, and keeps no answer.
- Observation: 0.2.0 refuses every run of a policy with a key it does not know, so `setup` writes `verifyNetwork` only when it is not `allow`.
- Ruling: a file of answers that cannot be read, or is a link, is as none, and the status is given — answers are beside what is asked — cost if wrong:
  nobody is told that they are lost.
- Ruling: a refusal that is about what was asked, a folder or a commit that is not there, is not kept — it says nothing of the run — cost if wrong: such an
  attempt leaves no trace.
- Ruling: the status has the result, the time, the commit and whether it was offline, and no sentence — the sentence can hold names the project chose — cost if
  wrong: a reader asks for the run by its name to see why.
- Reviewed: 95ee59b..761faf3, with the security lens, on the strongest model.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
