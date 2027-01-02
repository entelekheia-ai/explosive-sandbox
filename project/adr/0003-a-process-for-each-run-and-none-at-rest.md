---
vibe-ops-template: adr@2
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# ADR-0003: A process for each run, and none at rest

| Field | Value |
|---|---|
| Status | Accepted |
| Date | 2026-12-26 |
| Deciders | Danilo Borges |

---

## Context

Up to version 0.2.0 every session of Claude Code kept an MCP server of the product running, 2.2 MB and 14 threads each, and
one server owned up to four runs. A server that died took its runs with it and left no line in the journal. A call that was
cancelled after its command had started went on to its end, because nothing could end one run of several in one process.

The product became one app that holds the command line and the Claude Code plugin. The app can be closed while runs
work, and an update can replace it while they do. Something has to own each run, and something has to vouch for the program that
is started: until then a shell shim compared a checksum and a signature at each download.

## Decision

We will give each run a process of its own, the command line's `run`, and keep no process between runs.

- **Who starts it.** In Claude Code the plugin's hooks module, which runs inside Claude Code. For any other harness the MCP server, which
  lives as long as its session and starts the same process. In a terminal, the person.
- **Who ends it.** The process itself, when it is asked: by `SIGTERM`, `SIGINT` or `SIGHUP` from whoever started it, by
  `SIGUSR1` from `stop`, or because the process that started it is gone. It ends the workload as a timeout does, records the
  run as `interrupted`, or `refused` when its command had not started, and exits. Nobody else ends a run, and nothing kills its process.
- **How it is known.** `stop` signals a pid only while the lock on the run's slot or waiting file is held and the pid's start time equals
  the one in the entry. An entry without that field is of a version whose process owns several runs, and is not signalled.
- **Which program.** The module starts `Contents/MacOS/explosive-sandbox` of the bundle it is itself in, found from its own folder, and
  nothing from the `PATH`, a setting or the environment.
- **What vouches for it.** The bundle's signature, which covers the module and the executable alike: macOS checks it at the first
  start, the updater at each update, and the app before it connects itself to Claude Code. The module checks nothing, since
  who can replace the executable can replace the module.

## Options considered

- **Option A — one server for each session, as before** — nothing to build; an idle process for each session, and runs that share a
  fate.
- **Option B — one service for all, in the app or beside it** — nothing in the sessions; runs need the app or an agent of launchd, a
  port or a socket needs a secret, and one failure touches every run.
- **Option C — a small process for each session that forwards** — half the memory of A, for a process that does nothing.
- **Option D (chosen) — a process for each run, none at rest** — each run has its own fate, and at rest there is nothing to
  measure; each call pays the start of a process, some 5 ms.

## Consequences

- An interrupted call ends its run, on both backends, with the output it had and a line in the journal.
- The bound on runs of one session, and the question to the person, live in whatever starts the process: twice, in the hooks module and in
  the MCP server.
- A process that is killed outright still leaves its sandbox to the next run's sweep, and no line. Only the kernel can
  see that end.
- The command line is an interface between two versions: a session that loaded the module before an update starts the new program with the
  old arguments. An argument the module passes is not removed in the release after it was last used.
- Where Claude Code loads no hooks modules there are no tools until the MCP server is registered by hand.
- The names of the tools changed, so rules written for the old ones no longer apply.

## Related

- [Plan-007](../plans/shipped/007-the-app-is-the-package.md), Track 2 — the design and the measurements.
