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

# Task: Native runs with the released signature

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-30 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 7 |

---

## Context

The first build of 0.3.0 with the maintainer's Developer ID, a draft that was never published, did not do a native run after the first one: every gate
until then had signed ad hoc, and macOS treats the container of a launcher that has a team otherwise. It opens it to a program of the same team and to no
other, by the program that answers for the process, which is the one that started it. The principle for the repair is the maintainer's: the app manages itself
whole, and nothing depends on who called the command.

Acceptance, signed with the Developer ID and called from a process of another app: ten native runs in a row are `ok`; a hostile run leaves nothing to the one
after it; a Mac with the containers of 0.2.0 or of a local build goes on with no refusal; and macOS asks nothing during a run.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | Measure the three ways: from inside the launcher, copies signed on the machine, a process that answers for itself | M |
| 2 | P0 | The one that holds, with tests that sign as the maintainer does | L |
| 3 | P0 | Identifiers of the launchers by who signs them, in the code and in the scripts that sign the app | M |
| 4 | P0 | An interrupted call is not told as an app that is gone | S |
| 5 | P0 | Where else a team changes what macOS does | S |
| 6 | P0 | The proof with the real signature before a tag, in the steps of the release | S |

## Decided for it

- The Developer ID signs builds of test on this machine alone: nothing is notarised, published or sent.
- What macOS keeps for the draft's launchers is not touched.

## Implementation order

- [x] P0 — items 1 to 3
- [x] P0 — items 4 to 6

## Surprises & Discoveries

- Observation: a container is named by the identifier in the signature, not by the one in the embedded `Info.plist`; a launcher with none embedded still dies as it starts.
- Observation: a process started with `responsibility_spawnattrs_setdisclaim` answers for itself. Signed by the team of the launchers it opens their containers at once and with no
  question, whoever started it; the same program signed ad hoc, or started without that, is denied. It works with `POSIX_SPAWN_SETEXEC` too, so the process keeps its place, its pipes and its lock.
- Observation: emptying from inside the launcher is not enough. A container can be left in a state in which macOS ends every program that starts in it, before any code of ours, and only a process
  outside the sandbox puts it right.
- Observation: `acl_set_link_np` reads before it writes, and fails on an entry whose ACL denies that. One `setattrlistat` of flags and ACL together does not read.
- Observation: a check that takes "cannot be read" for "is not there" passes over what it should remove. The emptying tells the two apart now, in the container and in the native root.
- Observation: with the Developer ID, the 46 tests of the native backend pass from a shell that another app started, with copied launchers, with launchers signed as the app's, and with the
  emptying done by the executable of a signed, hardened build of the app. One container was the one that macOS had refused to start in. With a program that fails in place of the
  emptying, the run is refused.
- Ruling: the container is emptied whole and its folders are made again, in place of keeping by name what macOS put there — a name is no proof of what is under it, and no launcher needs the
  links into the user's folders — cost if wrong: a tool that expects one of those links does not find it.
- Ruling: all three containers of a team are emptied before each run, as before — cost if wrong: some milliseconds.
- Ruling: launchers that `setup` signs on the machine keep the old identifiers, since they are signed as those of 0.2.0 were — cost if wrong: another data directory is refused on a Mac where
  a team's build used the old identifiers, which no published build did.
- Observation: of the other places where a team could matter, the launchers write in the data directory as before, the watch and the sweep see processes of every signer, an update keeps the team and so
  the containers, and the command itself still answers as whoever started it.
- Reviewed: fcb12da..515db35, security, on the strongest model: no blocker. What stood is mended in the commit after it, with tests, and the native suite passed again signed with the Developer ID.
- Observation: a container with 100,000 files is emptied in 4 s, of the 60 it has.
- Reviewed: fcb12da..9383a8c, security, a second reading: two findings that hold a release, each reproduced with signed launchers, and mended with a test that failed before.
- Observation: the emptying covers the container and the launcher's own entry in each of the three temporary folders that macOS keeps for the user. The entry has the launcher's identifier for name, so no
  other program's file is touched, which the test checks with a file beside it. What is mounted in any of them is unmounted and never entered.
- Ruling: the process that empties says a fixed word when it is done, and its exit code alone is no proof — cost if wrong: none seen; it told of the tests being run without their signed program.
- Deferred minor: the emptying for launchers signed ad hoc and that of the native root run in the command itself, with no limit of time. They have the same guards, and 100,000 files take 4 s.
- Deferred minor: a mounted volume whose server no longer answers can hold the emptying past its time. The run is then refused after about a minute, with what to look for, but the next one waits for the lock.
- Deferred minor: that the emptying holds the native lock keeps the runs of this program away, and is no proof against another program of the same user that means to run beside it.
- Left: the same proof over the installed app and the usual data directory, which is the maintainer's; it is a step before the tag now.

## Closure

- [ ] Closed through `/close-task`
