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

# Task: Track 2 — the mod that asks

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-08 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-002](../plans/002-milestone-2.md), Track 2 |

---

## Context

With `containerService: refuse` (the default), a `sandbox_run` against a stopped container system comes
back `refused` keyed `containerService`. Plan-002 Track 2 adds a Claude Code hooks module to the plugin
that turns that refusal into a question: on yes it starts the system and repeats the call once; on no,
or when the start fails, the refusal stands unchanged. The policy is never touched.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | Probe the result shape `next(e)` returns, and whether `next(e)` may run twice | S |
| 2 | P0 | `hooks/hooks.json` and `hooks/register.ts`, with `hooks/register.test.ts` | S |
| 3 | P0 | `scripts/package-plugin.sh` ships the module; README says what it does | S |
| 4 | P0 | Live acceptance: a stopped system, the question, a yes, the retried verdict | S |

## Implementation order

Main loop, per the plan's Decision Log.

- [x] P0 — probe (2026-12-08)
- [x] P0 — module and tests (`claude plugin test .`: 7 pass after the final review's follow-up)
- [x] P0 — packaging and README
- [x] P0 — live acceptance, 2026-12-08, CLI session `claude --plugin-dir <packaged tree of 0c6a20a's
      sources>`, policy `containerService: refuse`, system stopped (`apiserver is not running`): a
      `sandbox_run` of `echo ok` showed the question, the maintainer chose **Start it**, and the retried
      call returned `verdict: ok`, `exitCode: 0`, stdout `ok`; the system was `running` afterwards. The
      no path is covered by the module tests only.

## Surprises & Discoveries

- Observation: a plugin loaded with `--plugin-dir` gets its own data directory (`…/plugins/data/explosive-sandbox-inline`), empty until `setup` runs there, so a live test of an unreleased build starts with `setup --data <that dir>`.
- Reviewed: 925fe21..4271572 (final review point, two reviewers split by concern: Rust backend under security+architecture, the mod under tests+product-claims).
- Observation: two of the four mod tests passed with `register` deleted, and the `process.run` stand-ins answered without `{ value }`. Fixed in 4271572: `$.ui.ask` is stubbed as the `AskUserQuestion` tool call it is; yes, no and failed-start tests; mutants killed: register removed, argv inlined, retry after a failed start.
- Deferred minor: "about 680 MB" for the kernel download has no measurement in the repository; it appears in the question, the README and a refusal.
- Deferred minor: the README says `claude -p` gets the refusal unchanged because `$.ui.ask` rejects there; not run headless in this track.
- Observation: a `tool.call` hook on an MCP tool gets `{ ref, result, text }` from `next(e)`, with the
  verdict as a JSON string in both `result` and `text`; calling `next(e)` a second time runs the tool
  again and answers a new `ref`. So the module can repeat the call itself, which settles the plan's open
  question.
  Evidence: a probe mod logged `first: {"ref":1,"result":"{\"backend\":null,…\"verdict\":\"refused\"}",…}`
  and `second next(e): {"ref":2,…}` for one `sandbox_run` (Claude Code 2.1.335, 2026-12-08).
- Ruling: the module always starts with `--enable-kernel-install`, and the question says a missing kernel
  is downloaded (about 680 MB). Checking for the kernel from the module needs `$.env`/`$.fs`, which `claude
  plugin test` cannot stub without an answer shape the types do not show; telling the person up front
  keeps the consent where the plan put it. Cost if wrong: a person who already has a kernel reads one
  sentence they did not need.
- Ruling: only `sandbox_run` is wrapped — `sandbox_validate` never probes the container system, so it is
  never refused for a stopped one. Cost if wrong: none today.
- Ruling: the yes path (ask, start, repeat) has no automated test: `$.ui.ask` in `claude plugin test`
  answers through the AskUserQuestion tool, whose result shape the shipped types do not state. It is
  covered by the live acceptance (item 4). Cost if wrong: a regression in that path shows only live.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
