---
vibe-ops-template: plan@3
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# Plan-005: The app — a portable core behind UniFFI and a menu-bar app, distributed with a Developer ID

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-17 |
| Author | Danilo Borges |
| Depends on | [Plan-003](./shipped/003-the-run-state-format.md), [Plan-004](./shipped/004-the-status-command-and-the-pane.md) |

---

## Summary

The product is turning around. It began as a Claude Code plugin that downloads a binary; it becomes a
macOS app that carries the binary and the plugin, shows the sandbox's queue and history, and does what
today needs a terminal — here, editing the policy and starting Apple's container system. As much of the
Rust as possible goes into a library bridged to Swift, so that the same bridge can serve Windows and
Linux later. The app is a Developer ID download: it runs without App Sandbox and uses the `container`
the developer already has. A spike settled that, and also found that the native launchers can be signed
before they reach the user. That, setup in the app and stopping a run moved to Plan-007.

## Goals

1. The distribution channel is chosen from a spike's evidence: what an app can and cannot do inside App
   Sandbox.
2. A portable `core` crate holds the spec, policy, verdict, queue, journal and status code, builds with
   no Darwin-only API, and is what the binary and the binding both use.
3. Swift reaches the core through UniFFI: an XCFramework built from the repository answers `status`,
   validates a spec and reads and writes the policy.
4. A SwiftUI app with a menu-bar extra shows the holders, the waiters and the recent runs, and opens a
   window with the history.
5. In the app, the user edits the policy with validation, and starts the container system with a click,
   without a terminal. Setup in the app moved to Plan-007.
6. *Moved to Plan-007:* with the default data directory, the native launchers arrive signed and `setup` signs
   nothing on the user's machine; the isolation they give is the one they give today.
7. The app says how much time a run has left, shows what a finished run printed, and tells the user when a
   long run ends while its window is closed.
8. *Moved to Plan-007:* the user stops one run, of either backend, and its verdict says it was interrupted; the
   app shows the memory a run is using while it works.
9. A link opens the app on one run, and can do nothing else.

## Scope

### In scope

- The spike, in a throwaway project under `spikes/app-store/`, and its result recorded in this plan.
- The cargo workspace split: `core`, the `explosive-sandbox` binary, and an `ffi` crate for UniFFI.
- The build of the XCFramework.
- The app under `apps/macos/`: the menu-bar extra, the history window, a run's own view, the notice at the
  end of a long run, the policy editor, and starting the container system.
- What the app needs from a run: its timeout and start in the queue entry, and one journal entry read by name.
- The app's link in the plugin's pane, beside the one for Orchard.

### Out of scope

- What moved to Plan-007, which makes the app required and has it carry the binary and the plugin: setup in the
  app, the launchers signed in advance, stopping a run, and its memory while it works. Their design stays
  below, for that plan to take or change.
- Any sandbox backend beyond the two the binary has. The app uses the `container` installation the
  developer already has.
- The Mac App Store.
- Notarising, packaging and releasing the app, which follow once it exists.
- The app installing the Claude Code plugin it carries (see Open questions).
- Acting on a run from the plugin's pane or from an MCP tool. Plan-004's pane only shows, and stays so.
- Raising a run's ceiling or timeout while it works.
- Windows and Linux builds. The core is shaped so they can come; none is built here.
- Launch at login. `SMAppService` offers it from macOS 13; it is a later step.

## Design

### The channel, and what the spike asked

The sandbox spawns the `container` CLI (`src/setup.rs`, lines 130 and 175; `src/backend/container.rs`,
lines 376 and 1020), `/usr/bin/hdiutil` (`src/stage/image.rs`, line 77) and signed launchers
(`src/backend/native.rs`), and writes under the user's `Library`. The spike in `spikes/app-store/` put a
minimal app inside App Sandbox and tried each of those needs; its results are in the Decision Log. The
app cannot start `container` from there, so it ships with a Developer ID and without App Sandbox. The
spike's code is not built on; its findings are.

### The launchers, signed in advance

A launcher is signed at `setup` today because its read-write exception carries the absolute path of the
work root (`entitlements`, `src/backend/native.rs`). Plan-003 makes the data directory one fixed path
under the home directory, and macOS accepts an exception written relative to it
(`com.apple.security.temporary-exception.files.home-relative-path.read-write`), so one signature serves
every Mac. The read-only exception is a constant already, `/opt/homebrew/`.

The release signs the three launchers with the Developer ID that signs the binary, and `setup` copies
them without signing. A data directory given with `--data` or `EXPLOSIVE_SANDBOX_DATA` is a path the
release cannot know: there `setup` signs on the machine, as today. The probe that refuses a launcher
whose signature or App Sandbox entitlement is missing stays, and also refuses a launcher signed in
advance when the data directory is not the default one, since its exception would name another place.

The spike compared the two signatures ad-hoc. A Developer ID signature with the hardened runtime, and
its notarisation, are for Track 5 to verify before the invariant in `AGENTS.md` changes.

### The core and the binding

The repository is a cargo workspace whose root is the binary's package. The modules divide by what they need
from the system:

| Where | Modules |
|---|---|
| `crates/core`, no OS API | `spec`, `verdict`, `policy`, `state`, `capture`, `document`, `backend` (the `Backend` trait) |
| `crates/core`, POSIX only | `dirs`, `context`, `project_name`, `data`, `queue`, `journal`, `status`, `drive` |
| The binary, `src/` | `stage`, `stage/image`, `backend/container`, `backend/native`, `backend/openfiles`, `setup`, `run`, the CLI and the MCP server |

`drive` takes a run from its queue slot to its verdict over any backend, and the trait names the backend's
own stage type, so the core knows no Darwin stage; `run` is what is left, the choice of backend and the
sweep of dead runs. `document` holds the schemas and the check of a spec's text against them. The core's
package is `explosive-sandbox-core`: one named `core` would shadow Rust's own. `crates/ffi` depends on the
core and is the only crate that knows UniFFI.

The binding carries what the app needs and nothing more: `status(data_dir, recent)`, `validate(spec,
policy_path)`, `read_policy(path)`, `write_policy(path, text)`, and `data_dir()`, so that the app has no
resolver of its own. Every path must be absolute. Track 6 adds one more, `run(data_dir, local_name)`, described below. The status crosses as UniFFI records, with each
entry's `data` as JSON text, since Plan-004 passes it on raw, and beside it, read leniently, every field the
app shows. The spec and the policy cross as JSON text that the core validates
against their schemas: their Rust types use a generic `Bound<T>` (`crates/core/src/policy.rs`), `PathBuf`
fields and a custom deserializer (`crates/core/src/spec.rs`), which UniFFI does not map, and the schema
already is the published contract. `write_policy` refuses text that does not validate and writes
atomically; the policy is the user's, and the app is one of the user's ways to edit it.

**A verdict the app does not know is shown by its name.** The command line and the app are updated apart,
so the app can read a journal a newer binary wrote, and a new verdict value does not raise
`formatVersion`. Swift never parses the journal: the core does, through the tolerant reader Plan-003
builds. Its `journal::recent` returns each line as a `StoredEntry` whose `data` stays raw JSON, so an
unknown verdict or field fails nothing. This plan adds no reader of its own; the binding carries the
verdict as text and not as a UniFFI enum, which would be closed on the Swift side. The peaks cross as optional
values: a run whose verdict is `interrupted` — one that started and was stopped from outside, which
Plan-003 adds — may have none, and the app shows them as not measured, never as zero.

The XCFramework is built by a script under `scripts/` that runs `cargo build` for `aarch64-apple-darwin`
and `x86_64-apple-darwin`, joins them with `lipo`, generates the Swift bindings with UniFFI's bindgen,
and packages them with `xcodebuild -create-xcframework`. Today's release builds the host architecture
only (`.github/workflows/release.yml`, line 23); the app needs both.

### The app

The app is SwiftUI, in `apps/macos/`, buildable with `xcodebuild` from the command line. Xcode 27.2
and Swift 6.4.2 are what this machine has; the deployment target is no lower than macOS 13, where
`MenuBarExtra` begins.

- **The menu-bar extra**, in its window style, shows the budget, the holders with their elapsed time, the
  waiters, and the last runs with their verdict, from `status`. It refreshes when a file under `queue/` or
  `journal/` changes, watched with FSEvents because both are written in place, which a dispatch source on the
  directory does not see, and every two seconds while open as a floor, since a held slot's elapsed time changes without any file changing.
- **What the menu holds, from the top:** the run at work in a card with the icon's burst, how long it has run and
  has left; the slots as bars, with the memory held; who waits; a timeline of the last 30 minutes; the last runs. The
  timeline and the list are absent while no run has ended. A click on a run, in either, opens the window on it.
- **What the window holds, from the top:** the list, running and then ended, beside the run chosen in it; the
  timeline of 30 minutes, 2 hours or 24 hours; the line that states the limit. The list and the timeline share
  one selection.
- **The timeline** draws a run from its start to its end, or to now, in its verdict's colour, and puts runs that
  overlap in rows of their own. A row is not a slot: the journal does not record which slot a run held.
- **Open in Orchard**, on a holder in the menu-bar extra, opens `orchard://container/<name>`. Orchard, a
  graphical client for `container`, declares that link and reads the name from its path. Tested on
  2026-12-22 with Orchard 2.8.0 and a live VM, it selected the right container among twelve. The name is the VM's, `es-` followed by the run's local name (`src/backend/container.rs`), and the core builds it, so the app holds no copy of the rule. The action shows only when all
  three hold: the backend is `apple-container`, macOS reports an application for the `orchard` scheme,
  and `container` lists that name as running. A held slot alone is not enough, since the slot is taken
  before the VM starts and released after it stops. The app asks `container` again at the click, and
  opens nothing if the VM is gone, saying so: given the name of a VM that ended, Orchard reports no error
  and selects another container, with that container's actions within reach. A VM that ends between that
  check and Orchard's own reading can still land there; the check narrows the gap and does not close it.
  Known limitation: every link opens one more Orchard window, which is Orchard's own behaviour.
- **The history window** lists the journal's runs with their verdict, `enforced`, durations and
  command line, newest first: the last 250, and the window says that this is its limit. A command the status cut (`clipped`) is shown as incomplete, and a run recorded
  with `--secure` shows the sizes it kept.
- **A run's own view** opens from any list or from a link, and shows what the run printed, the files it
  changed, and for a live run its remaining time.
- **The notice of a long run** comes from the menu-bar process, which outlives the window. It watches the
  journal and posts a macOS notification for a run that ended after the app started and lasted longer than
  a threshold, whatever its verdict. The threshold is 60 seconds, changed in the app's settings, and the
  notice is off until the user turns it on. The text is the project's name, the verdict and the duration, never
  output, the command or a reason, since it can appear on a locked screen. Clicking it opens the run's
  view. macOS asks the user for permission when the notice is turned on, and without it the menu bar still shows the run.
- **The app's link** is `explosive-sandbox://run/<localName>`. Any program and any web page can open it, so
  it is untrusted: the app accepts only a name of the form a run is given (`RunContext::mint`,
  `crates/core/src/context.rs`: `r`, the pid, a counter and a compact time), refuses a link with a query or a further path, and
  only shows that run's view. A name that neither the queue nor the journal has shows "not found". No link
  stops, starts or changes anything. The plugin's pane offers it beside "Open in Orchard"
  (`hooks/pane.tsx`), where the app is installed, for a run of either backend, alive or ended.
- **Setup** (moved to Plan-007) runs the binary the app carries with `setup` and shows each step's result as the CLI reports
  it, refusals included.
- **The policy editor** needs no `queue.maxConcurrent`: Plan-007 replaces it by admission on free memory. It reads `policy.json` through the binding, shows the keys as a form, and saves only
  what `write_policy` accepts. It reads the file again before it saves, and asks when the text is not the one
  it opened: `write_policy` replaces whatever is there.
- **Calls to the core** block, and `status` waits for the queue's lock with no limit, so none runs on the main
  thread. UniFFI is under MPL-2.0, and the app's notices name it.
- **Starting the container system** takes one click, which runs
  `container system start`; letting the first start download the kernel is a separate, explicit choice,
  as it is in the mod.

### What the app needs from a run

**Time left.** A queue entry says when the slot was taken and not when the command began. The two differ:
the slot is held while the stage is built, and a native run also waits there for the per-user lock, while
the timeout counts only from the moment the command may run (`watch`, `src/backend/container.rs`;
`wait_watching`, `src/backend/native.rs`). So `QueueData` (`crates/core/src/state.rs`) gains two optional fields:
`timeoutMs`, written when the run enters the queue, and `startedAt`, written when the command starts. The
time left is `startedAt` plus `timeoutMs`; with no `startedAt` the run is being prepared, and with no
`timeoutMs` an older binary wrote the entry and nothing is shown. Both are additions, which the format
allows without raising `formatVersion`. The held slot is rewritten for `startedAt` under `queue.lock`, the
lock every reader of the slots takes, so no reader finds it half written and counts it as the whole budget.

**The command of a live run.** `QueueData` also gains `argv`, so that the confirmation to stop a run can show
it. A command is text its caller wrote and can hold a secret. So it is absent when the run asked for
`--secure`, in any of the ways it can be asked; it is cut to 8 KiB, with `argvCut` saying so; the file is mode
0600 in a directory of mode 0700, as the queue already requires; and it goes when the entry goes: a slot's file
is emptied when the run lets go of it, and one a killed process left is emptied by the next run that takes a
slot, as its waiting file is removed. The status document leaves both fields out of the holders and waiters, so the `status` command, the MCP
tool and the pane show what they showed. The app reads the command of one run, through `run`.

**What a run printed.** The status leaves that text out on purpose, and the journal has it. The core gains
a read of one run by its local name, from the queue while it lives and from either journal file once it ended,
and the binding's `run` returns it with each text cut to 1 MiB and marked when cut. The app draws it as plain text:
no links made of it, no markup, control characters shown and not obeyed. A run recorded with `--secure`
shows the sizes in `omitted` and says the text was never stored; a run rotated out of the journal says so.

**Stopping a run.** The process that owns the run ends it, and nobody else. `explosive-sandbox stop
<localName>` leaves a request in the data directory, and the owner, which already looks at its run on every
turn of `watch` and `wait_watching`, sees the request, ends the workload the way it ends one that timed out,
and reports an `interruption` that says the user asked. The alternatives were rejected:

| Who ends it | Why not |
|---|---|
| A signal to the `pid` in the queue entry | one MCP server is the owner of up to four runs, so the signal would end the other three and the server; a pid is also reused |
| The app or the command, through `container stop` | covers one backend, and is what `interrupted` was made to survive, not a way to ask |
| The command, sweeping the native launchers' containers | those containers are per profile, not per run, so it could not prove whose processes it ends |
| **A request the owner reads** | **works for both backends, and the owner needs no proof: it acts only on its own run's name** |

The proof that the target is ours is therefore the data directory itself: private to the user, outside every
directory a workload can write, and read by the owner only for its own `localName`. The command accepts only
a name of the form above that a live queue entry carries, and creates the request without following a link.
It then waits for the entry to leave the queue, and if it does not within a bounded time — an owner of an
older version never looks — says the run did not answer and exits with an error, never claiming it stopped.
A run that ended by itself first keeps its own verdict. A run still waiting or being prepared leaves through
the checks `drive` already makes for a cancelled call (`src/run.rs`) and is `refused`, since it
never ran. The app runs the binary it carries, after a confirmation that shows the project and
the command, or, for a run whose entry has none, the project, the backend and the start.

**Memory while it works.** The number has to be the one the verdict will be judged by.

| Source | `apple-container` | `macos-native` | Verdict |
|---|---|---|---|
| The owner publishes a sample | `memory.current` of the `work` cgroup, the one whose `memory.peak` the verdict reports; one `container exec` a sample | the sum of footprints it already takes every 50 ms to enforce the ceiling | **chosen** |
| `container stats` | one call from the reader, no change in the run; whether it counts the supervisor and the headroom beside the workload is not known | nothing: there is no VM | rejected |
| The host's view of the VM process | memory the guest once touched, not what it uses now | nothing | rejected |

The owner writes the sample to a file of its own beside the queue, by rename, every two seconds, and removes
it at the end; the status carries it as an optional field with the moment it was taken. A sample older than
ten seconds is not shown. For `macos-native` the ceiling is `soft`, so the number can pass it for a moment,
and the app says so instead of drawing a hard limit. What one `container exec` every two seconds costs the
run is not measured yet; Track 7 measures it first, and if it is not negligible the interval grows.

### The data directory

The data directory is the CLI's, `~/Library/Application Support/explosive-sandbox`, which Plan-003 made
the only one.

## Tracks

Tracks 1, 2, 3, 4 and 6 are done. Tracks 5 and 7 are cut: they moved to Plan-007. The numbers
are the order of writing, not of work.

- [x] **Track 1 — The spike.** A minimal app in `spikes/app-store/` answered what App Sandbox allows, and
      the maintainer ruled on the channel; both are in the Decision Log.
- [x] **Track 2 — The core and the binding.** (the core (closed dossier — `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/025-the-core-crate.md`),
      the binding (closed dossier — `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/026-the-swift-binding.md`)) Splits the package into the three crates, moves the
      portable code into `core` with no behaviour change, adds the `ffi` crate and the XCFramework
      script. At the end, `cargo test` passes for the workspace; `core` uses no Darwin-only symbol, checked
      by `cargo check -p explosive-sandbox-core --target aarch64-unknown-linux-gnu`; the binary's integration tests pass
      unchanged; and a Swift test package calls `status` and `validate` through the XCFramework, over a
      journal that holds a verdict this build does not know and an `interrupted` run with null peaks: all
      of its lines arrive, the unknown verdict by its name and the peaks as absent. An
      architecture review on the strongest model reads it before it merges.
- [x] **Track 3 — The app.** (dossier (closed dossier — `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/028-the-app.md`)) Adds the app under `apps/macos/` with the menu-bar extra and the history
      window over the binding. At the end, `xcodebuild` builds it; with `explosive-sandbox queue-hold`
      holding a slot, the menu-bar extra shows the holder within two seconds and its elapsed time grows;
      a finished run appears in the recent list and in the history window. With Orchard installed and two
      `apple-container` runs alive, "Open in Orchard" on each selects that run's container and not the
      other's; when a run's VM ends while its action is still on screen, a click opens no link and says the
      container is gone; the action is absent for a `macos-native` run, for a slot held by `queue-hold`, once the
      VM is gone, and on a machine without Orchard. A verdict the app does not know appears by its name
      with a neutral mark, never as a success, and absent peaks read as not measured. A run's view shows its
      output as plain text, with an escape sequence and a link in it left inert, and its time left agrees
      with the moment it is timed out. Until the notice is turned on
      no run gives one; then, with the window closed, a run over the threshold gives one
      notification without output in it, a shorter one gives none, and starting the app gives none for old
      runs. `explosive-sandbox://run/<name>` opens that run from the plugin's pane; a malformed name
      and one followed by a query or a path change nothing, and an unknown one says that the run was not found.
- [x] **Track 4 — The policy and the container system in the app.** (dossier (closed dossier — `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/029-the-policy-editor.md`)) Adds the policy editor and the start of the
      container system. At the end, an edit of the policy that validates is saved and an invalid one is refused
      with the core's message, the file as it was; an edit made elsewhere meanwhile is not overwritten without
      asking; the editor keeps what it does not show, and needs no `queue.maxConcurrent` to be there; and with
      the container system stopped, one click starts it and `container system status` reports it running. Setup in the app was cut from this track: it moved to Plan-007.
- [x] ~~**Track 5 — Launchers signed in advance.**~~ *Cut on 2026-12-23: moved to Plan-007, which has the app carry
      the binary and so decides who signs and copies the launchers.* The release signs the launchers with the home-relative
      exception; `setup` copies them for the default data directory and signs only for a custom one. At
      the end, the native integration tests pass on both kinds of launcher; a launcher signed in advance
      is refused, naming `setup`, under a custom data directory; a notarised release build runs a native
      command after `setup` without `codesign` having been called to sign; and `AGENTS.md` states the
      new invariant. A security review on the strongest model reads it before it merges.
- [x] **Track 6 — A run's data.** (dossier (closed dossier — `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/027-a-runs-data.md`)) Adds `timeoutMs`, `startedAt` and `argv` to the queue entry, the read of one run, and
      the binding's `run`. At the end, the queue entry's schema and its fixtures carry the fields; an entry without them, as
      written before this track, is still read and still counts its own ceiling; a native run held behind
      the per-user lock has no `startedAt` until it starts; a snapshot taken in a loop while slots are
      rewritten never finds an unreadable one; and `run` returns an entry from either journal file, cut and
      marked at 1 MiB, one stored with `--secure`, and nothing for a name that is not there. The command of a live
      run is in its entry and nowhere in the status document, is absent with `--secure`, and is gone from the
      disk once the run ends. The binding's `status` gives 250 runs; the command and the MCP tool still give 100
      at most and 20 by default. A security review on the strongest model reads it before it merges.
- [x] ~~**Track 7 — Stopping a run, and its memory while it works.**~~ *Cut on 2026-12-23: moved to Plan-007, since how
      a run is stopped follows from which process owns it, which that plan changes.* Measures what sampling costs, then adds
      the `stop` command, the request the owner reads, the published sample, and both in the app. At the end,
      on each backend a stopped run ends as `interrupted` with the user named as the cause, its other
      processes gone and the output it had; of four runs of one MCP server, stopping one leaves three
      working; a request for a run that ends first changes nothing; a name with a path in it, a link planted
      where the request goes, and a workload that tries to write a request all fail; an owner that does not
      answer makes the command fail; and the last sample of a steady run is within 10% of its peak. A
      security review on the strongest model reads it before it merges.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file
      itself is kept. Stays unchecked until the plan is actually closed; a track list that is otherwise
      complete but has this box open is not finished.

## Success criteria

- The channel ruling is in the Decision Log, with the spike's evidence.
- `cargo test --workspace` passes, and `cargo check -p explosive-sandbox-core --target aarch64-unknown-linux-gnu`
  succeeds.
- The XCFramework script produces a universal framework, and the Swift test package's tests pass with
  `swift test`.
- `xcodebuild -project apps/macos/ExplosiveSandbox.xcodeproj -scheme ExplosiveSandbox build` succeeds,
  and the menu-bar extra shows a slot held by `explosive-sandbox queue-hold`.
- From the app alone, after the CLI's `setup`: a policy edit, the container system started, and a run made
  through the CLI shown in the history window.
- A run of each backend, started through the plugin, is seen in the app with its time left, and read afterwards
  in its own view.
- `./scripts/check.sh; echo $?` prints `0`.

---

## Decision Log

- Decision: the product becomes app-first. A macOS app carries the binary and the plugin; as much of the
  Rust as possible is a library bound to Swift with UniFFI, and the rest is Swift.
  Rationale: the maintainer's direction, so that the same bridge can serve Windows and Linux later, with
  the platform layer either kept in Rust or rewritten natively per platform.
  Date / Author: 2026-12-10 / Danilo Borges

- Decision: the Mac App Store question is answered by a spike before any channel is chosen; the
  maintainer rules on the channels from its results.
  Rationale: App Sandbox may rule out the native backend and spawning the `container` CLI, and nothing
  found in Apple's documentation settles it.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the app manages the `container` installation the developer already has.
  Rationale: the maintainer's ruling. Developers keep one engine, with the images they already pulled.
  Date / Author: 2026-12-22 / Danilo Borges

- Spike results, on macOS 27.3 with `container` 1.7.1, from `spikes/app-store/`.
  - Inside App Sandbox an app cannot start `container`. `codesign` runs, but the app cannot start a file
    it signed there.
  - It can be a client of a local service over loopback TCP, not over a Unix socket in `/tmp`.
  - It can keep reading the data directory after the user chooses the folder once.
  - A Rust library bound with UniFFI 0.33.0 builds universal and runs in the app. Setting
    `MACOSX_DEPLOYMENT_TARGET=13.0` breaks the Rust build, because rustc then cannot load the proc macros.
  Date / Author: 2026-12-22 / Danilo Borges

- Spike finding: the native launchers can be signed before they reach the user. Signed with a path
  relative to the home directory, a launcher isolated exactly as one signed at `setup` with the absolute
  path (`spikes/app-store/presigned/run.sh`). A data directory chosen with `--data` would still need
  signing on the machine.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: the app is distributed with a Developer ID, and not through the Mac App Store.
  Rationale: the maintainer's ruling after the spike. The app exists to work with the `container` the
  developer installed, and App Sandbox, which the store requires, does not let it.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: the release signs the native launchers; `setup` signs only for a custom data directory. This
  replaces the repository's invariant that launchers are signed only at `setup`, which `AGENTS.md` keeps
  stating until Track 5 lands.
  Rationale: the maintainer's ruling. A machine path was the only reason to sign on the machine, and the
  home-relative exception removes it for the one directory almost every user has.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: the spec and the policy cross the binding as JSON text validated by the core; the status
  crosses as UniFFI records.
  Rationale: the spec's and the policy's Rust types use a generic bound, `PathBuf` fields and a custom
  deserializer that UniFFI does not map, and their JSON Schema is already the contract every other reader
  uses. The status is a flat view made for readers.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the plan is run with `/orchestration:run-plan`, and its pre-flight reads this entry. Track 1
  is done. Track 2 is `lead`: it restructures the package across every module, needs its own micro
  design and red tests, and its architecture review on the strongest model is reserved to the main loop.
  Track 3 is `lead`, depends on Track 2: it creates the app project, the build of the framework into it
  and the views. Track 4 is `implementer`, depends on Track 3. Track 5 is `implementer`, depends on Track
  6, runs beside Track 3, and its security review is reserved to the main loop. Track 6 is `implementer`,
  depends on Track 2, and Track 3 depends on it. Track 7 is `lead`, depends on Tracks 4 and 5: it changes how
  both backends end a run and needs its own red tests, and its security review is reserved to the main loop.
  Rationale: the maintainer chose to drive the plan with that skill and left the split to this analysis.
  Tracks 2 and 3 each span several files and subsystems; Track 4 is one change in an app that exists.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: coordinator ruling 1, revertible by the maintainer. The merge order is the network-label fix,
  Plan-003, Plan-004, and only then this plan's Track 2 and Plan-006; a run whose base moved merges the
  main branch before its own merge.
  Rationale: Track 2 moves every file under `src/`, so it starts once the plans that write there are in.
  Date / Author: 2026-12-22 / the coordinating session

- Decision: coordinator ruling 2, revertible by the maintainer. While Plan-003 runs, work on this plan
  edits neither `src/` nor Plan-003; a change its format needs goes to that run as a note.
  Rationale: one writer per file while two plans are open.
  Date / Author: 2026-12-22 / the coordinating session

- Decision: coordinator ruling 3, revertible by the maintainer. Track 3 adds a link that opens a run's
  container in Orchard, shown only while an `apple-container` VM is alive and Orchard is installed; it
  is not part of Plan-003.
  Rationale: the link needs only the container's name, which Plan-003's format already gives, and it is
  worth something only where runs are shown.
  Date / Author: 2026-12-22 / the coordinating session

- Decision: the app shows a verdict it does not know by its name, and accepts absent peaks.
  Rationale: Plan-003 gains the verdict `interrupted`, approved by the maintainer and relayed by the
  coordinating session, without raising `formatVersion`. An app that fails to read a journal over one
  new word would lose the whole history at the first update of the command line.
  Date / Author: 2026-12-22 / the coordinating session

- Decision: coordinator ruling 5, revertible by the maintainer. The tolerant journal reader belongs to
  Plan-003's Track 3; this plan only carries its values across the binding, the verdict as text.
  Rationale: the command line, the status command and the app then share one reader.
  Date / Author: 2026-12-22 / the coordinating session

- Decision: five things from the pane's list go into the app: the time left, what a run printed, stopping a
  run, a notice at the end of a long one, and its memory while it works. The app also opens on one run
  through a link.
  Rationale: the maintainer's ruling on 2026-12-22, as reported by the session that runs Plan-004. The pane
  stays a view; what acts or needs room belongs to the app.
  Date / Author: 2026-12-22 / Danilo Borges, relayed by the coordinating session

- Decision: the process that owns a run stops it, on a request left in the data directory, and publishes the
  run's memory; no other process ends or measures a run.
  Rationale: the owner alone can prove which processes are the run's, and one owner can hold four runs. The
  tables under Design hold the alternatives.
  Date / Author: 2026-12-22 / the session writing this plan, revertible by the maintainer

- Decision: the queue entry gains `startedAt` beside the timeout.
  Rationale: counted from the moment the slot was taken, the time left would be short by the whole stage
  build, and for a native run by its wait for another one.
  Date / Author: 2026-12-22 / the session writing this plan, revertible by the maintainer

- Decision: with the notice on, every run over 60 seconds gives one, whatever its verdict; the threshold is
  in the app's settings, and the notice is off until the user turns it on.
  Rationale: the maintainer's ruling, over a notice only for runs that did not end `ok`, and over a choice
  between the two in the settings.
  Date / Author: 2026-12-22 / Danilo Borges, relayed by the coordinating session

- Decision: the app and the command line stop a run; the plugin's pane and the MCP tools do not.
  Rationale: the maintainer's ruling. Through a tool, the agent of one session could stop another session's
  run.
  Date / Author: 2026-12-22 / Danilo Borges, relayed by the coordinating session

- Decision: the workspace's root stays the binary's package, the core is `explosive-sandbox-core`, and Track 2
  was done by the main loop and an `implementer`, not a `lead`.
  Rationale: `tests/`, the launchers and the release keep their paths; a crate named `core` shadows Rust's
  own; and the survey had settled the design, with the existing tests as the split's acceptance. The
  architecture review stayed: no blocker and no major, 161 of 161 answers the same as v0.2.0's.
  Date / Author: 2026-12-23 / the session running this plan, revertible by the maintainer

- Decision: a queue entry holds the run's command, except with `--secure`, and the confirmation to stop a run
  shows it; without one it shows the project, the backend and the start.
  Rationale: the maintainer's ruling; a person stops the right run by reading what it runs.
  Date / Author: 2026-12-23 / Danilo Borges, relayed by the coordinating session

- Decision: the history window shows the last 250 runs for now, and says so. The core's `status::read` takes up
  to 250, and the `status` command and the MCP tool keep their limit of 100 and their default of 20.
  Rationale: the maintainer's ruling on the number, with paging left for later. One read with two limits needs
  no second reader of the journal; an entry is at most 8 KiB of data, so 250 are about 2 MiB at worst, inside
  one process, while the tool's answer goes into a conversation.
  Date / Author: 2026-12-23 / Danilo Borges, relayed by the coordinating session; the mechanism is this
  session's

- Decision: coordinator ruling 11, revertible by the maintainer. Track 6 first; then Tracks 3 and 4 beside
  Plan-006; Tracks 5 and 7 after Plan-006.
  Rationale: Tracks 5, 6 and 7 and Plan-006 all write in `src/backend/`.
  Date / Author: 2026-12-23 / the coordinating session

- Decision: the menu follows the plugin's pane, with a timeline and then the last runs below what is live; the
  window has the list beside the chosen run, and the timeline under both, above the line with the limit.
  Rationale: the maintainer's choice, over a table with an inspector and over a timeline of slots, after seeing
  the three drawn with the same data.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: the app's bundle identifier is `ai.entelekheia.explosive-sandbox`. The launchers keep theirs, under
  `local.explosive-sandbox` (ADR-0001), and the link keeps its scheme, `explosive-sandbox`.
  Rationale: the maintainer's choice, made before the first release because macOS keeps an app's preferences and
  its permission for notices under its identifier: a later change would lose both for every user.
  Date / Author: 2026-12-23 / Danilo Borges, relayed by the coordinating session

- Decision: coordinator ruling 21, revertible by the maintainer. The app becomes required and carries the binary
  and the plugin, which Plan-007 designs. Setup in the app and Tracks 5 and 7 move there; Track 4 keeps the policy
  editor and the start of the container system. Goals 5, 6 and 8, the scope and the success criteria follow.
  Rationale: who carries the binary decides who signs the launchers and which process owns a run, so building
  those two here would build them twice.
  Date / Author: 2026-12-23 / the coordinating session

- Decision: the start of the container system asks no question; the download of the kernel stays a choice of its own,
  off, beside the button.
  Rationale: the maintainer tried it on the screen, and a second click for a button that says what it does was one too
  many. The plugin's mod still asks, since there the start is offered in the middle of another task.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: a save of the policy that allows more than the file does lists what, and asks first.
  Rationale: a higher limit holds for every agent on the machine.
  Date / Author: 2026-12-23 / Danilo Borges

## Outcomes & Retrospective

The app exists, over a core that Swift and the command line share. It shows the queue and the last runs, opens a run, tells
when a long one ends, and edits the policy. It does not carry the binary or the plugin yet. The maintainer decided on
2026-12-23 that it must, and that it becomes required; Plan-007 designs that, and took Tracks 5 and 7 with it.

Against the goals:

1. **The channel.** Decided from the spike: a Developer ID, outside the Mac App Store.
2. **The core.** `crates/core` builds for Linux with no Darwin API, and both the binary and the binding use it. When it was
   split, 161 of 161 answers were those of version 0.2.0.
3. **The binding.** Met.
4. **The menu and the history.** Met. The maintainer used both on the screen and accepted them on 2026-12-25.
5. **Setup, policy and the container system without a terminal.** Two of three. The policy is edited with its validation, and a
   change that allows more is asked about first. The container system starts with one click, with no question, which is the
   maintainer's choice and not what the goal says. Setup went to Plan-007, because it needs the binary inside the app.
6. **Launchers signed in advance.** Cut to Plan-007.
7. **Time left, output, notices.** Met for runs of this version. A run of 0.2.0 records neither its timeout nor its start.
8. **Stopping a run, and its memory while it works.** Cut to Plan-007.
9. **The link.** Met: it opens a run and refuses anything else.

**The success criteria.** Met: the channel, the workspace's tests, the core for Linux, the XCFramework, the build of the app
with the slot of a `queue-hold` in its menu, and `./scripts/check.sh`. Met in another way: the container system was stopped
and started by the function behind the button and not by a click on the real one. Not met as written: a run of each backend
started *through the plugin* and seen with its time left, since the installed plugin is still 0.2.0. Runs of
`apple-container` made with this version's command line were seen so; none of `macos-native` was.

What the app left for later is listed in Plan-007, under "Carried from the plans before".

---

## Related

- [Plan-003](./shipped/003-the-run-state-format.md) — the state the app reads.
- [Plan-004](./shipped/004-the-status-command-and-the-pane.md) — the status document the binding returns.

- Task dossiers closed and removed per the task lifecycle (`Planned → In Progress → Done → file removed, git history is the archive`):
  - `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/025-the-core-crate.md`
  - `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/026-the-swift-binding.md`
  - `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/027-a-runs-data.md`
  - `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/028-the-app.md`
  - `git show b51a59dd0ae6197c3d0c769a9a7934b2e5aa9460:project/tasks/029-the-policy-editor.md`
