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
the URL scheme `explosive-sandbox` declared. The bundle identifier is `ai.entelekheia.explosive-sandbox`,
which an uncommitted `Local.xcconfig` can override, with the team; no team or person is named. For Part A the menu holds plain text: the counts and the names, enough to prove the wiring.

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

A pure function of the last runs read, those of the read before, and the threshold. The new runs are the ones the
journal has before the first that was already seen; the first read gives no notice, nor does a run that ended while
the notice was off. It is off, and 60 seconds, by default.
The text is the project's name, the verdict and the duration, each through `plain`. Posting it is Part B.

### A6. Orchard — P0

Offered only when the backend is `apple-container`, the entry has a `containerName`, macOS reports an application
for the scheme, and `container list` names it as running. Asked again at the click, which gives the address or
"the container is gone". The `container` program is looked for as the binary looks for it, by absolute path in the
end, since an app has no shell's `PATH`; the call has a deadline. Tests replace the program and the lookup.

### B1. The views — P0

The plan's "What the menu holds", "What the window holds" and "The timeline" are the maintainer's choice; the order
of the parts is theirs and stays. System controls, fonts and materials; light and dark; macOS 13.

- **Where they live**: a second library of the package, `SandboxUI`, each view fed by values, so that a test draws
  it to an image with no window. The app target keeps the scenes, the link, the notice's delivery and the wiring.
- **Timeline rows** are a pure function in `SandboxKit` of the entries, now and the range. An ended run goes from its
  end minus its duration to its end, a live one from `startedAt`, or `heldSince`, to now; one that never ran is a mark at
  its end. Runs that overlap have rows of their own, six at most, and what is past that is drawn in the last.
  An entry with no end is not drawn. With the menu open a read asks for 100 runs, so that 30 minutes are there.
- **The menu**: a card for each holder, the first with the burst of `hooks/pane.tsx`; how long it has run, the time it
  has left as text and as a bar, "Open in Orchard" by A6; the slots; who waits, longest first; "History"; "Last runs",
  four; "Open history", "Settings" and "Quit". States other than `current` say what is wrong and show no list. The
  icon in the bar is the burst as a template image, and says whether something runs.
- **The window**: as the plan says. "Showing the last 250 runs" stays at the foot. A run chosen that is no longer in
  the list stays shown.
- **A run's view** reads `run` off the main thread when a run is chosen, and again when the state changes while it is
  live. Loading, not found, refused and found are different states; a run that was live and is in neither place is
  asked for again for two seconds before it is said to be gone. It shows the command, a cut one marked; duration, peaks,
  exit code or signal, wait; the refusal or interruption with its reason; `enforced`, whole; the output, each text not
  whole marked; the changed files; for a `--secure` run the sizes and that the text was never stored. A megabyte of
  output scrolls: it goes through `visible` into a text view with no link detection and no rich text.
- **The link** comes in through the application, not a scene, so that a refused one opens no window.
- **The notice** is posted by A5's rule; a click opens the run. Settings turn it on, which is when macOS is asked, and
  set the threshold; when macOS says no, the setting says so. What was seen is kept only in memory: A5's first
  read already leaves old runs out.
- **Acknowledgements**, in the settings: UniFFI, MPL-2.0.
- Colour never stands alone: a word is beside it. Bars and rows have accessibility labels, and the list works by keyboard.

### B2. The pane — P1

`hooks/pane.tsx` offers "Open in app" beside "Open in Orchard", for a live or an ended run of either backend, when
the app is in `/Applications`, found as Orchard is found. The address is made only from a name of a run's form.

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
- [x] The maintainer's choice, in the plan's Decision Log
- [x] B1 and B2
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
- Ruling: with nothing open a read asks for 100 runs, as with the menu open — with the 10 it asked for at first, a
  long run was not told of when ten more ended right after it — cost if wrong: one number.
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
- Ruling: a run gives a notice when it took strictly longer than the threshold; the runs seen are known by their
  identifier — cost if wrong: one comparison.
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
- Observation: `onAppear` and `onDisappear` of the menu do follow it opening and closing on macOS 27.3. A test app
  opened and closed its own menu six times through the status item's session: each came once, in order, and the
  window's `didChangeOcclusionState` with them. The content is made once and stays in the hidden window.
- Ruling: what is open is still told from the window, seen or not, and not from `onAppear` — one mechanism serves the
  menu and the history on every macOS from 13, a covered window stops its reads too, and a test proves it on a real
  panel, where the other was seen on one system — cost if wrong: one view.
- Observation: `Entry.id` holds the moment of the run (`when=`), so two runs of one project have two identifiers and
  the notice's list of runs told is right.
- Observation: a repeating SwiftUI animation goes on in a menu that is closed, at 1.5% of a processor, although its
  value was set back without one. The burst that glows is now a view of its own, gone with the menu: the app then
  takes 0.01 s of processor in ten seconds with a slot held, as before the menu was first opened.
- Observation: the system's monospaced font has no `⟨` nor `␛`, and a line of a megabyte with a font to find for each
  took over a minute to lay out. Output is drawn in Menlo, with TextKit 1 and layout by parts: the forms of a megabyte
  tested, one line of hidden characters or of marks among them, are drawn in 0.7 s at most, and their end at once.
- Ruling: the windows are AppKit's, made by the application's delegate, and the menu is the only scene — a scene is
  opened from a view, which a link or a notice may come before, and may open for a link that is refused — cost if
  wrong: one file.
- Ruling: a window that is open and covered still reads 250 runs when something changes, and not by the clock — with
  10 its list would be made again each time it is seen — cost if wrong: one method.
- Ruling: a run's view has four parts to choose from, details, output, errors and files, and keeps the one chosen from
  run to run — each text then has all the room and scrolls alone — cost if wrong: one view.
- Ruling: the runs that wait stand in the window's list, between those that run and those that ended — the plan names
  two groups, and nowhere else in the window would they be — cost if wrong: one section.
- Ruling: a run refused, or whose duration is not known, is a mark on the timeline — neither has a start to draw from
  — cost if wrong: one condition.
- Ruling: a line under the timeline says each colour in words, and each bar says its run when pointed at — cost if
  wrong: one view.
- Ruling: a change of the threshold counts as the notice being turned on again — a lower one would tell at once of
  runs that ended before — cost if wrong: one line.
- Ruling: the threshold is one of seven, from 10 seconds to 30 minutes, and not typed — cost if wrong: one control.
- Ruling: a run not found is said at once when nothing showed it live, and after two seconds when the queue had it —
  cost if wrong: one condition.
- Ruling: the command is shown as a shell would take it, each item that needs them in quotes — joined by spaces alone,
  two commands could look the same — cost if wrong: one function.
- Ruling: "the container is gone" stands under the cards until the menu closes, and not in the run's card — the card
  can go in the same second — cost if wrong: one line.
- Observation: the plan's Track 3 says that an unknown name in a link changes nothing, and this dossier that it is said
  not to be found. The window says so.
- Observation: a SwiftUI view gives its accessibility tree only to an assistive program, so no test reads the labels.
- Observation: the static library also holds the crates of the core, whose licences ask for notices of their own when
  the app is released. The settings name UniFFI only.
- Measured: the app itself was driven from inside, by a library loaded into a debug build, over a data directory of its
  own, with the screen locked; the library told the windows that they are seen, which macOS did not. The menu showed a slot of `queue-hold` with its time growing. With two
  `apple-container` runs, "Open in Orchard" on each gave the address of its own container, which was caught and not
  opened; with the VM of one stopped and its slot still held, the click gave no address and "the container is gone".
- Measured: four malformed links opened no window, in an app that runs and in one the link starts; an unknown name
  opened the window on "Run not found".
- Measured: a run with nine seconds was recorded as timed out 0.26 s after `startedAt` plus `timeoutMs`, where the time
  left reaches zero.
- Observation: macOS does not say that a window is seen while the screen is locked, so the test over a real panel skips
  itself then, as it did here. The same sequence was seen on the screen earlier, in the test app.
- Observation: nobody has seen a notice. macOS asks a person before the first one, so only the rule, the settings and
  what is handed over are tested.
- Observation: `README.md` tells of the pane's button for Orchard and not yet of the one for the app.
- Measured: with 260 runs refused in the last minutes, one run at work and an optimised build, the open menu takes 5% of
  a processor and the open window 4 to 6%. The timeline is drawn again only when it moves by a 720th of its range.
- Ruling: the icon in the menu bar has a third form, a broken outline, for a queue that cannot be read — the outline of
  "nothing runs" would claim what nobody knows — cost if wrong: one condition.
- Ruling: the menu closes when it opens a window — its button does not close it, and it would stand before the window —
  cost if wrong: one line.
- Ruling: with the notice on and macOS never asked, as after its record of the app is lost, the settings ask again —
  no notice would come and nothing would say so — cost if wrong: one line.
- Ruling: the pane offers "Open in app" where it is drawn as an app's, as it does Orchard's, and not in the terminal —
  cost if wrong: one place.
- The menu's reads went from 10 runs to 100, as B1 says, and the test that expected 10 with it. `AGENTS.md` names the
  library `SandboxUI`, the test that needs a screen and the variable that writes the images.
- Ruling: a time that counts is shown to the second under an hour, `1 min 24 s`, and one that ended as the pane shows
  it — the maintainer chose the drawing that had it so — cost if wrong: one function.
- Ruling: a window with no run has neither list nor timeline, only a message, but beside a run a link chose; and the
  window's timeline is titled "History" as the menu's — both as in the drawing the maintainer chose — cost if wrong:
  one condition and one word.
- Reviewed: `ffbf538..2d83648`, adversarial, with the security lens: no BLOCKER, 1 MAJOR, 5 MINOR, 4 NOTE, all ten
  fixed. The fixes themselves were not reviewed again.
- Ruling: a run whose read takes over 4 seconds, or a live one while the queue does not answer, is shown as one that
  cannot be read now — with the queue's lock held, one that had ended was shown as running, its time growing — cost
  if wrong: one state.
- Ruling: which runs are new is told from the journal's order and not from the clock — a clock set back silenced the
  notice until it caught up — cost if wrong: one function.
- Ruling: a notice that is due while macOS asks the person waits for the answer — that macOS drops an earlier one was
  not verified — cost if wrong: one list.
- Ruling: the core's `RunData` says whether the run is live, because an entry whose data was left out for its size has
  neither a verdict nor an end and was shown as waiting — cost if wrong: one field of the binding, not yet released.
- Decision of the maintainer, 2026-12-23: the settings say when the app has an icon in the Dock — never, while a
  window is open, always — and it is while a window is open until chosen. A minimized window is open.
- Ruling: a click on the Dock's icon with no window open shows the history — cost if wrong: one function.
- Ruling: closing the history window lets go of the window and of the run it showed, which kept up to 284 MB; the next
  one opens with no run chosen — cost if wrong: one function. That the memory comes back was not measured.
- Observation: macOS says that a window can be seen through the app's events. The test over a real panel only ran the
  run loop, and failed the first time the screen was on; it handles events now, and passes.
  > Promoted to learning on 2026-12-23
- Observation: the app has the icon that was already in `assets/icon`, compiled from there by the project; Part A had
  left it out.
- Found by the maintainer, 2026-12-23: a slot that is only reserved was shown as running. A slot now is `running` when
  its entry has the start of its command, `preparing` when it has only its timeout, and `holding a slot` when it has
  neither, which is also all that a run of version 0.2 says — cost if wrong: one function.
- Found by the maintainer, 2026-12-23: the window did not offer "Open in Orchard", which only the menu had. Both now
  do, by the same rule. Orchard 2.8.0 has a link of its own and no way for another app to add one to it.
- The maintainer used the app and accepted it on the screen, 2026-12-23, before the fixes below.
- Reviewed: `2d83648..8ba90c5`, adversarial, with the security lens: no BLOCKER, no MAJOR, 3 MINOR, 5 NOTE. Seven are
  fixed: among them, each closed window kept the run it had shown, and a run that holds a slot was shown as waiting
  when its data was left out, so the core's `RunData` says which it is. These fixes were not reviewed again.
- Deferred minor: a slot's start is written only when the queue is free within 250 ms, and not tried again, so a run
  at work can stay `preparing`. The fix belongs to the core's queue.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
