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

# Task: The app — the menu-bar extra, the history and a run's own view

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-005](../plans/005-the-app-and-the-store-spike.md), Track 3 |

---

## Context

The first version of the app: it shows the queue, the history and one run. Read "The app" and "What a run printed"
in the plan. The data comes from the Swift package `crates/ffi/swift`, whose generated half
`scripts/build-xcframework.sh` writes; the functions are in `crates/ffi/src/`. What the plugin's pane does with
untrusted text, durations and verdict marks is in `hooks/pane.tsx`, and the app does the same.

The work has two parts. Part A shows nothing and starts now. Part B, the views, starts when the maintainer has
chosen one of the drawn directions.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| A1 | P0 | The project under `apps/macos/`, and the package with the logic | M |
| A2 | P0 | Reading the state: watcher, refresh, one read at a time | M |
| A3 | P0 | Text, durations, marks and time left | S |
| A4 | P0 | The app's link | S |
| A5 | P0 | The rule of the notice | S |
| A6 | P0 | When "Open in Orchard" is offered | S |
| B1 | P0 | The menu-bar extra, the history window, a run's view, settings | L |
| B2 | P1 | The link in the plugin's pane | S |

### A1. The project — P0

`apps/macos/` holds an Xcode project with one app target, and a local Swift package, `SandboxKit`, with everything
that can be tested without a window. The app target is thin: scenes and views. `xcodebuild` builds it from the
command line with no signing identity, ad hoc. macOS 13, universal. It is a menu-bar app (`LSUIElement`), with
the URL scheme `explosive-sandbox` declared. The bundle identifier in the repository is a placeholder,
`local.explosive-sandbox`, that an uncommitted `Local.xcconfig` overrides, with the team; no team or person is
named. For Part A the menu holds plain text: the counts and the names, enough to prove the wiring.

### A2. Reading the state — P0

One type owns the state. Calls to the core run off the main thread, one at a time; a change during a read causes
one more read, never a line of them. It reads the last 10 runs while the menu alone is open and 250 while the
history window is. FSEvents watches `queue/` and `journal/`, which may not exist yet, and never what a run writes
elsewhere in the data directory. A read must cause no event of its own. While something is open it also reads
every two seconds; with nothing open, only on events. A refusal is a state with its key and reason, not an
empty list, and the last good state is not shown as if it were current.

### A3. Text — P0

- `plain`: one line, as `plain` in `hooks/pane.tsx`, with its limits.
- `visible`: many lines, for output. Newlines and tabs stay; every other control, bidirectional or invisible
  character becomes something seen. Nothing in it is ever parsed as markup or a link. Linear in its input,
  measured on 1 MiB.
- Durations, the run's name with its unnamed forms, and the class of a verdict: `ok`, warning, error, or neutral
  for one the app does not know, by the pane's lists. An absent peak is "not measured", never zero.
- Time left: `startedAt` plus `timeoutMs` minus now, never negative; "preparing" with a timeout and no start; nothing
  with no timeout.

### A4. The link — P0

`explosive-sandbox://run/<localName>` gives a run's name or nothing. Refused: another scheme or host, a user, a
port, a query, a fragment, an empty or second path component, a percent escape. The form of the name has one
owner, the core: the binding gains `is_run_name(name) -> bool` over `context::is_local_name`.

### A5. The notice — P0

A pure function of the last runs read, the moment it counts from, the threshold and the runs already told. That
moment is the later of the app's start and the notice being turned on. It is off, and 60 seconds, by default.
The text is the project's name, the verdict and the duration, each through `plain`. Posting it is Part B.

### A6. Orchard — P0

Offered only when the backend is `apple-container`, the entry has a `containerName`, macOS reports an application
for the scheme, and `container list` names it as running. Asked again at the click, which gives the address or
"the container is gone". The `container` program is looked for as the binary looks for it, by absolute path in the
end, since an app has no shell's `PATH`; the call has a deadline. Tests replace the program and the lookup.

## Acceptance

- `scripts/build-xcframework.sh`, `swift test` of both packages, and `xcodebuild` of the app all pass; the Rust
  gate of dossier 026 passes with `is_run_name` in it.
- Against the binary built here and a data directory of its own: with `queue-hold` holding a slot the state shows the
  holder within two seconds; a run that ends shows in the last runs; a data directory with no `queue/` or
  `journal/` shows them once they appear; with nothing changing and nothing open, no read happens in ten seconds.
- Class tests: links; hostile text; verdicts, known and not; runs around the notice's threshold and moment.
- Part B, and the rest of the plan's acceptance for Track 3, after the choice.

## Limits

- One DerivedData, `apps/macos/build`, git-ignored and deleted at the end; never the default one, where another
  project's tests run. One Rust `target/`. The disk has about 30 GB free.
- Another session may write in `src/backend/`, `src/stage.rs` and `journal.rs`: touch none of them.
- `tests/container_service.rs` with `--features integration` stops every container on the machine: never run it.
- Not here: stopping a run, live memory, setup, the policy, starting the container system.
- Swift files open with the SPDX line, which `scripts/check.sh` does not check for them.

## Implementation order

- [x] A1 to A6
- [ ] The maintainer's choice, in the plan's Decision Log
- [ ] B1 and B2
- [ ] The acceptance above, and a review

## Surprises & Discoveries

- Observation: a slot and the journal are written in place, so a dispatch source on the directory, which the plan
  named, would not fire for them.
- Ruling: a link with a query or a further path is refused, not trimmed — the plan's design said one and its
  acceptance the other — cost if wrong: one condition.
- Ruling: the logic is a Swift package and the app target only draws — `swift test` runs it with no signing and no
  window — cost if wrong: one folder moved.
- Observation: FSEvents tells of `queue/` and `journal/` made after the watch began, the data directory's own
  creation included, and of a file made in them. It never tells of a path with a link in it, as every one under
  `/var` has, so the watcher resolves the part that exists. A directory made and left empty is not told of.
- Observation: a file written in place is told of when it is closed, not at each write. A slot stays open while its
  run works, so `startedAt` reaches the app with the next event or, with something open, within two seconds.
- Observation: a read writes one thing, `queue.lock` when a queue has none (`queue::snapshot`). The watcher ignores
  what its own process writes (`IgnoreSelf`), so no read hears of itself; 20 of 20 writes of another process made
  beside such a write were still told of. A test that writes from its own process is therefore not heard.
- Observation: the test that writes elsewhere cause no read first waited for an event of a bare `mkdir queue`, which
  never comes; its set-up now also makes a file there. What it asserts did not change.
- Observation: a review of the draft found that the end of a read's patience, waiting for a busy main thread behind
  the answer, put "does not answer" over that answer. A test failed on it, and the wait now asks if it was
  cancelled.
- Observation: "a run that ends shows" is tested with a run the policy refuses, which needs no backend and is
  recorded as any other. One real `apple-container` run was also seen to end in the last runs.
- Ruling: with nothing open a read asks for 10 runs — the notice needs the last runs, and the dossier says a number
  only for the menu and the history — cost if wrong: one number.
- Ruling: a read that takes over 4 seconds makes the state "does not answer" — the journal's own wait is 2 seconds
  and then says why — until then, and for the 2 seconds between reads, the last state stands — cost if wrong: one
  number. Measured: 250 runs of a journal at its cap, two files of 64 MiB, are read in 130 to 154 ms.
- Ruling: `dataDir()` is called on the main thread — it reads the environment and nothing else, and the comments of
  the binding now say so — cost if wrong: one call moved.
- Ruling: the class of a verdict is told from its text as written, where the pane tells it after `plain` — `ok`
  with an invisible character would be a success — cost if wrong: one line.
- Ruling: in `visible` a control character is its picture (`␛`), any other hidden one `⟨U+202E⟩`, and a letter's
  marks after the second are written out, not dropped. A carriage return, the joiner of an emoji and its variation
  selector are among those shown; spaces wider than one, as the ideographic one, stay — cost if wrong: one
  condition.
- Ruling: `timeLeft` gives nothing for a run with no `heldSince` — a run that waits has a timeout and no start, and
  is not being prepared — cost if wrong: one condition.
- Ruling: the time left is never more than the timeout, and a start that is no moment gives nothing — cost if
  wrong: one condition.
- Ruling: a link is compared by its bytes, so a scheme in capitals is refused — cost if wrong: one comparison.
- Ruling: a run gives a notice when it took strictly longer than the threshold and ended strictly after the moment;
  the runs told are known by their identifier — cost if wrong: two comparisons.
- Ruling: a click in Orchard's action has a third answer, `unavailable`, when `container` fails or does not answer
  in 5 seconds — "gone" would claim what nobody knows — cost if wrong: one case.
- Ruling: `localName` must have a run's form before its container goes into Orchard's address, as in the pane —
  cost if wrong: one condition.
- Ruling: `container` is looked for in the absolute directories of `PATH`, then as `/usr/local/bin/container` and
  `/opt/homebrew/bin/container` — the binary relies on `PATH` alone — cost if wrong: one list.
- Ruling: the app's version is 0.0.0 until the plan that releases it — the version has three copies that must
  match, and a fourth nobody checks would drift — cost if wrong: one setting.
- Measured: `visible` over 1 MiB takes 17 ms of plain text and 119 ms of combining marks, in a debug build, and four
  times less over a quarter. A first form over a view of the string took 20 seconds: it copied at each addition.
- Measured: `plain` gives what the pane's gives for every code point and for 200,000 random texts, but for 13,007
  code points that the newer Unicode of the Node used assigns and Swift's does not: the app shows a space there.
- Measured: with a real `apple-container` run, "Open in Orchard" was offered once the VM ran, gave the address of
  that run's container, and answered "gone" after it ended. No link was opened.
- Observation: nobody has seen the menu. That `onAppear` and `onDisappear` of its content follow the opening and the
  closing is not verified, and a click could not be made from code; without the second the app would read every
  two seconds for ever. Part B checks it.
- Observation: the app has no way to quit yet, since Part A's menu is only text.
- Observation: a build registers the app with LaunchServices as the owner of `explosive-sandbox`; it stays so until
  the build is deleted or `lsregister -u` is run on it.
- Observation: the built app holds paths of the machine that built it, from the Rust library and Swift. The plan that
  releases the app has to deal with them.
