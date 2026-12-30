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

# ADR-0008: Containers by signer, emptied by the app itself

| Field | Value |
|---|---|
| Status | Proposed |
| Date | 2026-12-30 |
| Deciders | Danilo Borges |
| Supersedes | [ADR-0001](0001-launcher-bundle-ids-under-local-explosive-sandbox.md), once accepted |

---

## Context

macOS names an App Sandbox container by the identifier in the signature of the program that made it, and ties it to who signed that program. When another signer's
program claims the container, macOS asks the person. The container of a program that has a team opens only to programs of that team, and macOS judges by the
program that answers for a process, which is normally the app that started it: a terminal, Claude, or anything else.

A native run starts in a container that has to be empty of what the run before left. ADR-0001 gave the launchers one set of identifiers for every signer, and the
command emptied their containers directly. Both hold for launchers signed ad hoc, and neither for those of the released app.

## Decision

We will name a launcher `local.explosive-sandbox.<team>.<profile>` when who signs it has a team, and keep `local.explosive-sandbox.<profile>` for one signed ad hoc.

Before a run with launchers of a team, the command starts itself once more, as the hidden command `empty-containers`, in a process that answers for itself. That process
empties the three containers of the team and the launchers' own entries in the user's temporary folders, unmounts what is mounted there, makes the containers' folders again and ends. It takes the native lock from the command that started it, names no path it was given, runs nothing of
the user's, and has a time of its own, outside the run's. When it does not end well the run is `refused`.

The prefix stays, and so do the names of the lock and of the other files kept under it.

## Options considered

- **Option A — the launcher empties its own container, from inside the sandbox** — needs no other process; rejected because a container can be left so that macOS lets no program
  start in it, and nothing inside can then repair it.
- **Option B — launchers signed ad hoc on each machine, for the released app too** — keeps what worked; rejected because the first native run would need `codesign` on
  the machine, the app's own signature would cover none of what isolates a run, and containers of a team would still need an owner.
- **Option C (chosen) — a process of the app that answers for itself** — works whoever called, starts for some milliseconds and leaves nothing at rest, as
  [ADR-0003](0003-a-process-for-each-run-and-none-at-rest.md) asks.
- **Option D — a helper registered with the system** — answers for the app as well; rejected because it stays registered, and asks the person for a permission.

## Consequences

- A Mac that ran a version signed ad hoc keeps its old containers, which nothing uses any more unless a data directory of one's own has launchers signed on the machine.
- The call that makes a process answer for itself, `responsibility_spawnattrs_setdisclaim`, is not documented by Apple. It is looked up when it is needed: without it the containers do not open,
  and a run is refused, never done over what another left.
- The sweep and the watch of a run match every identifier of this form, of any team, so a run of another copy of the app is found.
- Tests that sign ad hoc prove nothing of this. The native tests can sign with an identity, and the release has a step that does.
- A change of team is a change of identifiers: the old containers stay behind, as ADR-0001 says of a rename.

## Related

- [Plan-007](../plans/007-the-app-is-the-package.md), Track 7.
