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

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-26 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 1 |

---

## Context

The track, as the plan has it: the binary's library, the two modes, the release profile, the bundle's layout, the
core's one search for `container`, a smaller icon catalogue. At the end, the command inside the bundle passes the
binary's integration tests; it starts within 5 ms of the plain binary; a run whose reader closed its pipe still
cleans up; the app opens as before; the bundle is for Apple silicon only; and its size is recorded.

It owns `Cargo.toml`, `src/main.rs`, `src/lib.rs`, `crates/core/src/program.rs`, `crates/ffi/`,
`scripts/build-xcframework.sh`, `apps/macos/`, `assets/icon/` and, for the search alone, `src/setup.rs` and
`src/backend/container.rs`. It writes nothing in `src/stage.rs`, `src/compose.rs`, `src/verify.rs` or
`src/packages.rs`, which other plans hold.

Gate: `cargo test --workspace`; `cargo test --features integration` but for `tests/container_service.rs`;
`swift test` in `crates/ffi/swift` and `apps/macos/SandboxKit`; `xcodebuild` as `AGENTS.md` has it;
`./scripts/check.sh`. One build directory, `target/`, with `CARGO_INCREMENTAL=0`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The package gains a library that is the command line; `src/main.rs` only calls it | S |
| 2 | P0 | One search for `container` in the core, used by the binary and by the app | S |
| 3 | P0 | The command in the static library, and the app's entry that picks the mode by its name | M |
| 4 | P0 | The bundle: the link, the launchers, which `setup` finds; Apple silicon only | M |
| 5 | P0 | The release profile | S |
| 6 | P1 | The icon's catalogue | S |
| 7 | P0 | The integration tests over the command in the bundle | S |

## Implementation order

- [x] P0 — items 1, 2 and 5, with the Rust tests
- [x] P0 — item 3
- [x] P0 — items 4 and 7
- [x] P1 — item 6 (measured; nothing changed, see below)

## Surprises & Discoveries

- Ruling: who does each track was not decided again with the routing skill — the maintainer had ruled it in the
  plan's Decision Log — cost if wrong: none, the ruling stands until changed.
- Observation: of the catalogue's 5.6 MB, 3.1 are the icon drawn flat for systems before macOS 26, at 256 to 1024
  pixels (`assetutil --info`). The layers are the other 2.3.
- Observation: the released bundle is 12 MB, of which the executable 6.4 and the catalogue 5.6
  (`du -sh`, `ls -l`). The plan had estimated 9 for the executable. Sparkle comes with Track 7.
- Observation: the app started and never looked at has a footprint of 17 MB (`footprint`, six seconds after its start, over an
  empty data directory). The 46 MB of the plan are of an app whose menu or windows had been opened. For Track 6.
- Observation: the flat drawings are in the catalogue for a deployment target of macOS 26 as for 13, 5,639,352 bytes both
  (`actool`, Xcode 27.3), also with `--standalone-icon-behavior none`. The claim that a later target drops them was not tried before
  it was given to the maintainer. The catalogue stays as it is.
- Ruling: the search for `container` moved out of Swift, with its test — two searches could find two programs — cost if wrong: a
  change of the search needs the framework built again.
- Ruling: when `container` is nowhere, the command fails with the fixed path and is not looked up by its name — a relative
  directory in `PATH` would answer with a file of the working directory — cost if wrong: none seen.
- Ruling: the bundle's launchers are signed ad hoc when the app is built, and `setup` signs its copy as before — a bundle holds
  no unsigned code; Track 7 has the release's signature — cost if wrong: none, the copy is what runs.
- Ruling: `Contents/Resources/marketplace` is left to Track 2, which writes the plugin that goes there.
- Observation: called by its full path, `container` showed that path as its name, and the test that kills one client by its
  command line no longer found it. The command keeps `container` as its first argument.
- Observation: the command in the app starts in 5.2 to 5.7 ms and the plain binary in 2.9 to 3.2, thirty starts each, on a
  busy machine. The plain one is a debug build, which starts no slower.
- Observation: gate on 2026-12-26: `cargo test --workspace` and `--features integration --lib` with no failure (264 and 192),
  every integration suite but `container_service` over the app's own command, 109 and 12 Swift tests. The test that watches the whole disk
  failed once beside other builds and passed alone.
