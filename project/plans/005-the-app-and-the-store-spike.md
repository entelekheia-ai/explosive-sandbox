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
| Depends on | [Plan-003](./shipped/003-the-run-state-format.md), [Plan-004](./004-the-status-command-and-the-pane.md) |

---

## Summary

The product is turning around. It began as a Claude Code plugin that downloads a binary; it becomes a
macOS app that carries the binary and the plugin, shows the sandbox's queue and history, and does what
today needs a terminal — setup, editing the policy, starting Apple's container system. As much of the
Rust as possible goes into a library bridged to Swift, so that the same bridge can serve Windows and
Linux later. The app is a Developer ID download: it runs without App Sandbox and uses the `container`
the developer already has. A spike settled that, and also found that the native launchers can be signed
before they reach the user, which this plan adopts.

## Goals

1. The distribution channel is chosen from a spike's evidence: what an app can and cannot do inside App
   Sandbox.
2. A portable `core` crate holds the spec, policy, verdict, queue, journal and status code, builds with
   no Darwin-only API, and is what the binary and the binding both use.
3. Swift reaches the core through UniFFI: an XCFramework built from the repository answers `status`,
   validates a spec and reads and writes the policy.
4. A SwiftUI app with a menu-bar extra shows the holders, the waiters and the recent runs, and opens a
   window with the history.
5. In the app, the user runs setup, edits the policy with validation, and starts the container system
   after a confirmation, without a terminal.
6. With the default data directory, the native launchers arrive signed and `setup` signs nothing on the
   user's machine; the isolation they give is the one they give today.

## Scope

### In scope

- The spike, in a throwaway project under `spikes/app-store/`, and its result recorded in this plan.
- The cargo workspace split: `core`, the `explosive-sandbox` binary, and an `ffi` crate for UniFFI.
- The build of the XCFramework.
- The native launchers signed by the release, with `setup` signing only for a custom data directory.
- The app under `apps/macos/`: the menu-bar extra, the history window, setup, the policy editor, and
  starting the container system.

### Out of scope

- Any sandbox backend beyond the two the binary has. The app uses the `container` installation the
  developer already has.
- The Mac App Store.
- Notarising, packaging and releasing the app, which follow once it exists.
- The app installing the Claude Code plugin it carries (see Open questions).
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

The repository is one package today: one binary, no `lib.rs`, no workspace (`Cargo.toml`). The modules
divide by what they need from the system:

| Tier | Modules |
|---|---|
| No OS API | `spec`, `verdict`, `policy`, `capture`, `backend/mod` (the `Backend` trait) |
| POSIX only | `data`, `queue`, and Plan-003's `journal` and Plan-004's `status` |
| Darwin only | `stage`, `stage/image`, `backend/native`, `backend/openfiles`, `setup` |
| Mixed | `backend/container` (its argument builder is pure, its runner is not), `run` (the orchestration is portable, the backend wiring and the image sweep are not) |

The workspace becomes three crates. `crates/core` takes the first two tiers, the portable half of `run`,
and `validate_text`, `schema_of` and `schema_errors`, which live in `src/main.rs` (lines 105-175) and
which `run` and `mcp` already call. The binary keeps the Darwin tier, the CLI and the MCP server, and
depends on `core`. `crates/ffi` depends on `core` and is the only crate that knows UniFFI.

The binding carries what the app needs and nothing more: `status(data_dir, recent)`, `validate(spec,
policy_path)`, `read_policy(path)` and `write_policy(path, text)`. The status crosses as UniFFI records,
because Plan-004 made it a flat view. The spec and the policy cross as JSON text that the core validates
against their schemas: their Rust types use a generic `Bound<T>` (`src/policy.rs`, line 45), `PathBuf`
fields and a custom deserializer (`src/spec.rs`, line 133), which UniFFI does not map, and the schema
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
  waiters, and the last runs with their verdict, from `status`. It refreshes when the `queue/` or
  `journal/` directory changes, watched with a dispatch source, and every two seconds while open as a
  floor, since a held slot's elapsed time changes without any file changing.
- **Open in Orchard**, on a holder in the menu-bar extra, opens `orchard://container/<name>`. Orchard, a
  graphical client for `container`, declares that link and reads the name from its path. Tested on
  2026-12-22 with Orchard 2.8.0 and a live VM, it selected the right container among twelve. The name is the VM's, `es-` followed by the run's local name (`src/backend/container.rs`, line
  996), and the core builds it, so the app holds no copy of the rule. The action shows only when all
  three hold: the backend is `apple-container`, macOS reports an application for the `orchard` scheme,
  and `container` lists that name as running. A held slot alone is not enough, since the slot is taken
  before the VM starts and released after it stops. The app asks `container` again at the click, and
  opens nothing if the VM is gone, saying so: given the name of a VM that ended, Orchard reports no error
  and selects another container, with that container's actions within reach. A VM that ends between that
  check and Orchard's own reading can still land there; the check narrows the gap and does not close it.
  Known limitation: every link opens one more Orchard window, which is Orchard's own behaviour.
- **The history window** lists the journal's runs with their verdict, `enforced`, durations and
  command line, newest first.
- **Setup** runs the binary the app carries with `setup` and shows each step's result as the CLI reports
  it, refusals included.
- **The policy editor** reads `policy.json` through the binding, shows the keys as a form, and saves only
  what `write_policy` accepts.
- **Starting the container system** asks first, as the plugin's mod does, then runs
  `container system start`; letting the first start download the kernel is a separate, explicit choice,
  as it is in the mod.

The data directory is the CLI's, `~/Library/Application Support/explosive-sandbox`, which Plan-003 made
the only one.

## Tracks

Track 1 is done. Track 3 needs Track 2's binding; Track 4 extends Track 3's app. Track 5 needs Track 2's
layout, and nothing from the app.

- [x] **Track 1 — The spike.** A minimal app in `spikes/app-store/` answered what App Sandbox allows, and
      the maintainer ruled on the channel; both are in the Decision Log.
- [ ] **Track 2 — The core and the binding.** Splits the package into the three crates, moves the
      portable code into `core` with no behaviour change, adds the `ffi` crate and the XCFramework
      script. At the end, `cargo test` passes for the workspace; `core` uses no Darwin-only symbol, checked
      by `cargo check -p core --target aarch64-unknown-linux-gnu`; the binary's integration tests pass
      unchanged; and a Swift test package calls `status` and `validate` through the XCFramework, over a
      journal that holds a verdict this build does not know and an `interrupted` run with null peaks: all
      of its lines arrive, the unknown verdict by its name and the peaks as absent. An
      architecture review on the strongest model reads it before it merges.
- [ ] **Track 3 — The app.** Adds the app under `apps/macos/` with the menu-bar extra and the history
      window over the binding. At the end, `xcodebuild` builds it; with `explosive-sandbox queue-hold`
      holding a slot, the menu-bar extra shows the holder within two seconds and its elapsed time grows;
      a finished run appears in the recent list and in the history window. With Orchard installed and two
      `apple-container` runs alive, "Open in Orchard" on each selects that run's container and not the
      other's; when a run's VM ends while its action is still on screen, a click opens no link and says the
      container is gone; the action is absent for a `macos-native` run, for a slot held by `queue-hold`, once the
      VM is gone, and on a machine without Orchard. A verdict the app does not know appears by its name
      with a neutral mark, never as a success, and absent peaks read as not measured.
- [ ] **Track 4 — Setup, policy and the container system in the app.** Adds the three actions. At the
      end, on a machine with no data directory, the app's setup leaves the same files the CLI's `setup`
      leaves; a policy edit that validates is saved and an invalid one is refused
      with the schema's message; and with the container system stopped, confirming the prompt starts it
      and `container system status` reports it running.
- [ ] **Track 5 — Launchers signed in advance.** The release signs the launchers with the home-relative
      exception; `setup` copies them for the default data directory and signs only for a custom one. At
      the end, the native integration tests pass on both kinds of launcher; a launcher signed in advance
      is refused, naming `setup`, under a custom data directory; a notarised release build runs a native
      command after `setup` without `codesign` having been called to sign; and `AGENTS.md` states the
      new invariant. A security review on the strongest model reads it before it merges.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file
      itself is kept. Stays unchecked until the plan is actually closed; a track list that is otherwise
      complete but has this box open is not finished.

## Success criteria

- The channel ruling is in the Decision Log, with the spike's evidence.
- On a Mac with the default data directory, `codesign -dv` on an installed launcher names the release's
  team, and a native run reports the same `enforced` as before.
- `cargo test --workspace` passes, and `cargo check -p core --target aarch64-unknown-linux-gnu`
  succeeds.
- The XCFramework script produces a universal framework, and the Swift test package's tests pass with
  `swift test`.
- `xcodebuild -project apps/macos/ExplosiveSandbox.xcodeproj -scheme ExplosiveSandbox build` succeeds,
  and the menu-bar extra shows a slot held by `explosive-sandbox queue-hold`.
- From the app alone, on a fresh account: setup, a policy edit, the container system started, and a run
  made through the CLI shown in the history window.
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
  2, runs beside Track 3, and its security review is reserved to the main loop.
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

## Outcomes & Retrospective

*Not started.*

---

## Open questions

- Where the app installing the plugin it carries lands — a track here once Track 3 exists, or with the
  release in the plan that follows the channel ruling. Claude Code adds a marketplace from a local
  directory (`claude plugin marketplace add <path>`) and installs from it, which is the likely route.
- The app's deployment target, macOS 13 or later.

## Related

- [Plan-003](./shipped/003-the-run-state-format.md) — the state the app reads.
- [Plan-004](./004-the-status-command-and-the-pane.md) — the status document the binding returns.
