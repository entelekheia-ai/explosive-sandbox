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

# Task: One executable
# Task: A process for each run, that ends well

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-26 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 2 |

---

## Context

The track is "A process per run, that ends well" in the plan; its design is in "The tools in Claude Code", "Asking the person" and "A
run is a process, and can be ended", and its acceptance is the track's own text. It settles the plan's "Carried" items for
Track 2.

It writes `src/run.rs`, `src/lib.rs`, `src/mcp.rs`, `src/backend/`, `crates/core/`, and a new folder for the app's plugin. The plugin at
the repository's root is not touched, and neither are `src/stage.rs`, `src/compose.rs`, `src/packages.rs` or, but for who asks, `src/verify.rs`.

Gate: that of [Track 1](./055-one-executable.md), and `claude plugin test` over the plugin's folder.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | Who asked a run to end, seen by both backends on every turn, and a verdict that says so | M |
| 2 | P0 | The signals and the end of the parent, in the process of a run | S |
| 3 | P0 | `stop`: the owner proven, the signal, the wait | M |
| 4 | P0 | The queue's lock is waited for with a limit; a run's start is written as soon as it can be | S |
| 5 | P0 | The MCP server starts a process per run, on one thread | M |
| 6 | P0 | "Asking the person", the core's side: the three values, what needs a yes, the flag | M |
| 7 | P0 | `tools`, and the app's plugin: the three tools, the one question, the pane | L |
| 8 | P0 | The plugin in the bundle; the acceptance in real sessions | M |
| 9 | P0 | ADR-0003 | S |
| 10 | P0 | The security review on the strongest model | M |

## Implementation order

- [x] P0 — items 1 to 4
- [x] P0 — items 5 and 6
- [x] P0 — items 7 and 8
- [x] P0 — items 9 and 10

## Surprises & Discoveries

- Ruling: the end of the parent is seen by asking for the parent's pid on every turn, and not with `kqueue` — the loops that act on it turn
  every 10 to 50 ms anyway, and a thread would be one more thing to end — cost if wrong: a run is ended some milliseconds later.
- Ruling: `container` runs in a process group of its own, so Ctrl-C in a terminal reaches the run alone — the plan had the flag win
  over the status of a client that the same key ended, which is a race for each of a run's calls — cost if wrong: none seen.
- Observation: Escape in an interactive session ended its run in 0.4 s as `interrupted` with its output, while two other runs went
  on; Claude Code killed with `SIGKILL` did the same in 0.7 s; so did `SIGINT` to a `claude -p`. Real sessions of 2.1.354 over the plugin in
  the built app, with real containers.
- Observation: `/reload-plugins` typed while a run is at work is queued by Claude Code until the turn ends, so it ends no run. The
  plan had expected it to.
- Observation: an interactive session with `--plugin-dir` writes `tsconfig.json` and `.claude-plugin/types/` into the plugin, which breaks
  the seal of an app it is in. Claude Code documents that for this flag. From a marketplace it wrote nothing in a session without a
  turn; an interactive one is Track 5's acceptance, which connects the app.
- Observation: trying the queue's lock again and again kept runs out while another process read the status in a loop
  (`a_held_slot_is_readable_at_every_moment` failed). The wait is the system's own again, in a thread that is given up on after five seconds.
- Observation: `claude plugin test` takes every test below its folder, so the plugin at the root is now tested from a copy.
- Ruling: the bound of four runs, and one report of a journal that cannot be written, are of each process that starts runs and of
  each run — a server no longer sees its runs' reports — cost if wrong: five lines in a log where there was one.
- Ruling: `validate` prints `asks`, the policy keys that wait for a word, on the command line and not in the MCP tool — only what can ask has a
  use for it — cost if wrong: one more field in a tool's answer.
- Ruling: the approval makes the comparison count as one the user asked for, so `src/verify.rs` did not change — other plans hold that file —
  cost if wrong: none.
- Ruling: a `container` killed at its deadline by the app (`ContainerProgram.ask`) is left to Track 5, which works on the app's side —
  Swift's `Process` has no process group — cost if wrong: a stray process until it ends by itself.
- Deferred minor: the pane still offers "Open in app" for `/Applications` alone, although the plugin knows its own bundle.
- Reviewed: `e350e45..aaa8832`, security, on the strongest model: no blocker, three major, two minor, one note. All stand and are mended:
  - the plugin started `container` by its name, which a relative folder of the `PATH` could answer with a file of the project: the program
    now says where `container` is, and only a whole path is started;
  - a container whose stop failed was forgotten with its stage: its name stays as an empty folder until a later run has seen it end, and
    the verdict says so on the refused path too;
  - the question about the network did not say whose packages: it names the folder, cleaned as all text of runs is;
  - each reader that gave up on the queue's lock left a thread: one at most now waits on for nobody;
  - a signal ignored from the start, as `nohup` sets it, was taken all the same: `SIGHUP` and `SIGINT` stay ignored;
  - a process asked before it read its spec writes nothing: the reference page says it.
- Deferred minor: `stop` prints `ok` also when the container could not be seen to end; the verdict says it.
- Ruling, of the coordination: the `PATH` is not asked for `container` at all, and the two places its installers use are — `npm run` puts
  a project's folder of programs first in it, with a whole path, which passing over relative folders did not cover — cost if wrong: whoever has
  `container` elsewhere is told the two places.
- Observation: gate on 2026-12-26, after the review: `cargo test --workspace` with no failure, every integration suite but
  `container_service` with no failure but the test that watches the whole disk, which passed alone; 41 tests of the app's plugin and 34 of the
  one at the root, from a copy; clippy with nothing to say; the built app's executable has no entry for a stand-in of `container`.
- Observation: the pane did not look at the folder of the waiting runs, whose files change alone: `tools` names it now.
- Ruling: when the work of Plans 009 and 010 came in, `--entry` and `--network-approved` left `run`, and the hidden command `tool <name>` took their
  place: a tool's arguments go in on standard input as they came. The module and the MCP server share it, for the comparison and the declarations
  too — a declaration has text that a model chooses, which as an argument can keep the process from starting — cost if wrong: the module's
  calls are written again.
