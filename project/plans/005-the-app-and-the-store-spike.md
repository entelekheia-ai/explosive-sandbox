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

# Plan-005: The app — a portable core behind UniFFI, a menu-bar app, and the spike that decides the store

| Field | Value |
|---|---|
| Status | Backlog |
| Created | 2026-12-17 |
| Author | Danilo Borges |
| Depends on | [Plan-003](./003-the-run-state-format.md), [Plan-004](./004-the-status-command-and-the-pane.md) |

---

## Summary

The product is turning around. It began as a Claude Code plugin that downloads a binary; it becomes a
macOS app that carries the binary and the plugin, shows the sandbox's queue and history, and does what
today needs a terminal — setup, editing the policy, starting Apple's container system. The maintainer
wants it on the Mac App Store, and wants as much of the Rust as possible in a library bridged to Swift,
so that the same bridge can serve Windows and Linux later. The store is not a given: it requires App
Sandbox, a self-contained bundle and no code that installs or changes the app, and the sandbox runs
today by spawning Apple's `container` CLI and by signing launchers on the user's machine. This plan
answers that question with a spike, in parallel builds the portable core and its Swift binding, and
then builds the app that both possible channels share. Which channels ship is decided by the
maintainer once the spike reports.

## Goals

1. A spike answers four questions with evidence, each yes or no: can a sandboxed app spawn the
   `container` CLI and `codesign`; can it act as a client of an `explosive-sandbox` service that runs
   outside it on the same machine; does an archive carrying a Rust static library bound with UniFFI
   pass App Store Connect validation; and can it read the CLI's data directory through a folder the user
   grants. The maintainer then rules on the distribution channels.
2. A portable `core` crate holds the spec, policy, verdict, queue, journal and status code, builds with
   no Darwin-only API, and is what the binary and the binding both use.
3. Swift reaches the core through UniFFI: an XCFramework built from the repository answers `status`,
   validates a spec and reads and writes the policy.
4. A SwiftUI app with a menu-bar extra shows the holders, the waiters and the recent runs, and opens a
   window with the history.
5. In the app, the user runs setup, edits the policy with validation, and starts the container system
   after a confirmation, without a terminal.

## Scope

### In scope

- The spike, in a throwaway project under `spikes/app-store/`, and its result recorded in this plan.
- The cargo workspace split: `core`, the `explosive-sandbox` binary, and an `ffi` crate for UniFFI.
- The build of the XCFramework.
- The app under `apps/macos/`: the menu-bar extra, the history window, setup, the policy editor, and
  starting the container system.

### Out of scope

- Any sandbox backend beyond the two the binary has. The app uses the `container` installation the
  developer already has.
- Signing, notarising, packaging and releasing the app, and choosing between a Developer ID download and
  the Mac App Store. Both wait for the maintainer's ruling on the spike.
- The app installing the Claude Code plugin it carries (see Open questions).
- Windows and Linux builds. The core is shaped so they can come; none is built here.
- Launch at login. `SMAppService` offers it from macOS 13, and the store requires consent for it; it is
  a later step.

## Design

### What the store asks, and what the sandbox does today

The App Review Guidelines, read on 2026-12-09 at developer.apple.com/app-store/review/guidelines,
require of a Mac App Store app (2.4.5) that it be sandboxed, packaged as one self-contained bundle,
installs nothing in shared locations, downloads or installs no standalone code, and updates only through
the store; and of every app (2.5.2) that it not download, install or execute code that adds or changes
its features. Measured against that, today's sandbox does four things a store build cannot plainly do:

- it spawns the `container` CLI (`src/setup.rs`, lines 130 and 175; `src/backend/container.rs`, lines
  376 and 1020) and `/usr/bin/hdiutil` (`src/stage/image.rs`, line 77);
- it signs launchers at `setup` with entitlements that carry the user's own paths
  (`src/backend/native.rs`, lines 137 and 169-190), and runs them;
- it writes outside any app container — two files under `~/Library/Caches` (`src/backend/native.rs`,
  lines 53 and 56) and the launchers' own containers under `~/Library/Containers`;
- it is fetched by a shell shim that downloads and executes a release tarball.

Apple documents embedding a command-line tool in a sandboxed app, which covers a Rust binary built
outside Xcode, and a sandboxed app's children inherit its sandbox. Whether that sandbox still lets the
child reach the container system's service, or run `codesign`, is not documented anywhere the survey
found. Rust in a store app
is a static library like any other; no rule names a language.

### The spike

```mermaid
flowchart TD
    S["Spike app: App Sandbox on"] --> Q1{"Spawns container CLI and codesign?"}
    S --> Q2{"Reaches an explosive-sandbox service outside the app?"}
    S --> Q3{"Archive with a UniFFI static library passes App Store Connect validation?"}
    S --> Q4{"Reads the CLI data directory through a user-granted folder?"}
    Q1 & Q2 & Q3 & Q4 --> R["Results and evidence into this plan's Decision Log"]
    R --> M{"Maintainer rules on channels"}
    M --> D["Developer ID build: today's backends, bundled binary"]
    M --> A["Mac App Store build"]
```

The spike is a minimal app in `spikes/app-store/`, signed with the maintainer's Apple Developer account
and App Sandbox on. Each question gets the smallest experiment that answers it: a `Process` that runs
`container system status` and `/usr/bin/codesign --version` and records exit codes and errors; a
connection from the sandboxed app to a stand-in service outside it, over loopback TCP and over a Unix
socket; a one-function Rust library bound with UniFFI 0.33.0, built into an XCFramework, archived and
put through validation in App Store Connect without being submitted; and an `NSOpenPanel` grant on the
data directory, kept as a security-scoped bookmark, that then reads `queue/` and `journal/`. A question
answered no is a result, not a failure. The spike's code is not built on; its findings are.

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
- **The history window** lists the journal's runs with their verdict, `enforced`, durations and
  command line, newest first.
- **Setup** runs the binary the app carries with `setup` and shows each step's result as the CLI reports
  it, refusals included. It exists only in a build without App Sandbox until the spike says otherwise.
- **The policy editor** reads `policy.json` through the binding, shows the keys as a form, and saves only
  what `write_policy` accepts.
- **Starting the container system** asks first, as the plugin's mod does, then runs
  `container system start`; letting the first start download the kernel is a separate, explicit choice,
  as it is in the mod.

The data directory is the CLI's, `~/Library/Application Support/explosive-sandbox`, which Plan-003 made
the only one. A sandboxed build reaches it only through the user's grant, which the spike's fourth
question tests.

## Tracks

Tracks 1 and 2 start together. Track 3 needs Track 2's binding; Track 4 extends Track 3's app.

- [ ] **Track 1 — The spike.** Builds the spike app in `spikes/app-store/`, signed with the maintainer's
      account — the team id and the provisioning profile come from a local `.xcconfig` that git
      ignores, as `release.yml` takes `TEAM_ID` from a CI variable — and runs the four experiments. At
      the end, each question has a yes or a no in this plan's Decision Log with its evidence — the command and its output, the validation result —
      and the maintainer has ruled on the channels, recorded there too.
- [ ] **Track 2 — The core and the binding.** Splits the package into the three crates, moves the
      portable code into `core` with no behaviour change, adds the `ffi` crate and the XCFramework
      script. At the end, `cargo test` passes for the workspace; `core` uses no Darwin-only symbol, checked
      by `cargo check -p core --target aarch64-unknown-linux-gnu`; the binary's integration tests pass
      unchanged; and a Swift test package calls `status` and `validate` through the XCFramework. An
      architecture review on the strongest model reads it before it merges.
- [ ] **Track 3 — The app.** Adds the app under `apps/macos/` with the menu-bar extra and the history
      window over the binding. At the end, `xcodebuild` builds it; with `explosive-sandbox queue-hold`
      holding a slot, the menu-bar extra shows the holder within two seconds and its elapsed time grows;
      a finished run appears in the recent list and in the history window.
- [ ] **Track 4 — Setup, policy and the container system in the app.** Adds the three actions. At the
      end, on a machine with no data directory, the app's setup leaves the same files the CLI's `setup`
      leaves; a policy edit that validates is saved and an invalid one is refused
      with the schema's message; and with the container system stopped, confirming the prompt starts it
      and `container system status` reports it running.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file
      itself is kept. Stays unchecked until the plan is actually closed; a track list that is otherwise
      complete but has this box open is not finished.

## Success criteria

- Every question of the spike has a recorded yes or no with evidence, and the channel ruling is in the
  Decision Log.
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
  Rationale: the store's sandbox may rule out the native backend and spawning the `container` CLI, and
  nothing found in Apple's documentation settles it. The maintainer has an Apple Developer account, so the
  spike can carry validation in App Store Connect rather than stop at a local signature.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the app manages the `container` installation the developer already has.
  Rationale: the maintainer's ruling. Developers keep one engine, with the images they already pulled.
  Date / Author: 2026-12-22 / Danilo Borges

- Spike results, on macOS 27.3 with `container` 1.7.1, from `spikes/app-store/`.
  - Question 1: **no** for `container`; `codesign` runs, but the app cannot start the file it signed.
  - Question 2: **yes** over loopback TCP, **no** over a Unix socket in `/tmp`. Such a service needs
    authentication, since every local process reaches a loopback port.
  - Question 3: **open.** The universal archive with the UniFFI library builds and is signed for the
    store; validation waits for an app record. Setting `MACOSX_DEPLOYMENT_TARGET=13.0` breaks the Rust
    build, because rustc then cannot load the proc macros.
  - Question 4: **yes**, and the grant survives a restart of the app through a bookmark.
  Date / Author: 2026-12-22 / Danilo Borges

- Spike finding: the native launchers can be signed before they reach the user. Signed with a path
  relative to the home directory, a launcher isolated exactly as one signed at `setup` with the absolute
  path (`spikes/app-store/presigned/run.sh`). A data directory chosen with `--data` would still need
  signing on the machine. Adopting it changes the repository's invariant that launchers are signed only
  at `setup`, and is the maintainer's to rule.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: the spec and the policy cross the binding as JSON text validated by the core; the status
  crosses as UniFFI records.
  Rationale: the spec's and the policy's Rust types use a generic bound, `PathBuf` fields and a custom
  deserializer that UniFFI does not map, and their JSON Schema is already the contract every other reader
  uses. The status is a flat view made for readers.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the plan is run with `/orchestration:run-plan`, and its pre-flight reads this entry. Track 1
  is `main loop`: it uses the maintainer's account, and each result changes the plan. Track 2 is
  `lead`: it restructures the package across every module, needs its own micro design and red tests,
  and its architecture review on the strongest model is reserved to the main loop. Track 3 is `lead`,
  depends on Track 2: it creates the app project, the build of the framework into it and the views.
  Track 4 is `implementer`, depends on Track 3. Tracks 1 and 2 run at once.
  Rationale: the maintainer chose to drive the plan with that skill and left the split to this analysis.
  Tracks 2 and 3 each span several files and subsystems; Track 4 is one change in an app that exists.
  Date / Author: 2026-12-17 / Danilo Borges

## Outcomes & Retrospective

*Not started.*

---

## Open questions

- Where the app installing the plugin it carries lands — a track here once Track 3 exists, or with the
  release in the plan that follows the channel ruling. Claude Code adds a marketplace from a local
  directory (`claude plugin marketplace add <path>`) and installs from it, which is the likely route; a
  sandboxed build would need the user's grant on Claude Code's own directory.
- The app's deployment target, macOS 13 or later.

## Related

- [Plan-003](./003-the-run-state-format.md) — the state the app reads.
- [Plan-004](./004-the-status-command-and-the-pane.md) — the status document the binding returns.
