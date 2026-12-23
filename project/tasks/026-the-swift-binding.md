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

# Task: The Swift binding — the core, called from the app

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-005](../plans/005-the-app-and-the-store-spike.md), Track 2 |

---

## Context

`crates/core` holds the portable code. The app reaches it through UniFFI, packaged as an XCFramework. The
binding is the contract the app of Tracks 3 and 4 is written against, so its shape is decided here. Read in the
plan "The core and the binding", and the last three paragraphs of it first: Swift never parses the journal, a
verdict it does not know is shown by its name, and a missing peak is never zero.

The spike in `spikes/app-store/` built a UniFFI library before (`rust/`, `build.sh`): UniFFI 0.33.0, a
bindgen binary in the crate, and no `MACOSX_DEPLOYMENT_TARGET`, which stops rustc from loading proc macros.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | What the core lacks for the app | S |
| 2 | P0 | `crates/ffi` | M |
| 3 | P0 | The XCFramework script and the Swift package | M |
| 4 | P0 | Readers and docs | S |

### 1. What the core lacks — P0

- `context::container_name(local_name) -> String`, the VM's name, `es-` and the local name; the binary's
  backend uses it wherever it builds that name outside tests.
- In `document`, `check_policy(text) -> Result<Policy, Refusal>`: serde first, so a repeated key is refused;
  then the schema's errors by path, as `validate_text` reports a spec's; then `Policy::validate`.
- In `document`, `read_policy(path) -> Result<PolicyText, Refusal>`: the text, and the refusal
  `check_policy` gives when it is not valid, so an editor can show a broken policy and mend it. Read with
  `data::read_private`, 1 MiB at most (the limit `setup` has; one constant for both).
- In `document`, `write_policy(path, text) -> Result<(), Refusal>`: `check_policy` before anything is touched;
  the parent directory passes `data::check_private`; the text goes to a new file of mode 0600 in that
  directory, created without following a link, is synced, and is renamed over `path`. A refusal or a failure
  leaves the old file byte for byte and no temporary file behind.

### 2. `crates/ffi` — P0

Package `explosive-sandbox-ffi`, versions from the workspace, a member but not a default member. UniFFI
proc macros, no UDL. Functions, all blocking, and nothing more:

| Function | Returns |
|---|---|
| `data_dir()` | the default data directory's path, from `data::data_dir`, the one resolver |
| `status(data_dir, recent)` | `Status` |
| `validate(spec, policy_path)` | the resolved run as JSON text |
| `read_policy(path)` | `PolicyText` |
| `write_policy(path, text)` | nothing |

One error, `Refused { key: optional, reason }`. `Status` has `format_version`, `taken_at`, the budget, and
`holders`, `waiters` and `recent` as lists of `Entry`. An `Entry` has `project`, `elapsed_ms`, `clipped`,
`omitted` and the `id` as the core gives them, `data_json` (the raw `data`), and what the app shows, read
leniently from that raw `data`, each optional: `local_name`, `backend`, `container_name` (only for
`apple-container`), `entry`, `unnamed`, `ceiling_mib`, `held_since`, `ended_at`, `argv`, `verdict`,
`interruption`, `refusal_key`, `refusal_reason`, `exit_code`, `signal`, `peak_mib`, `disk_peak_mib`,
`duration_ms`, `queued_ms`, and `enforced` as a list of name and value. Names of verdicts, backends and
enforcement cross as text, never as an enum: the enum would be closed on the Swift side. A field of another
type than expected is absent; it never drops the entry nor fails the call.

### 3. The script and the Swift package — P0

`scripts/build-xcframework.sh` builds the static library for `aarch64-apple-darwin` and
`x86_64-apple-darwin` in the workspace's `target/`, joins them with `lipo`, generates the Swift source, and
runs `xcodebuild -create-xcframework`. Output, git-ignored: `crates/ffi/swift/generated/`. `crates/ffi/swift/`
is a Swift package, macOS 13, with the library `ExplosiveSandboxCore` over that output, and its tests.

The tests make a data directory of their own and cover: a journal with a verdict no build knows, an
`interrupted` run with null peaks and a known one — all three lines arrive, the unknown verdict by its name,
the peaks as nil; a held slot and its container name; `validate` accepting and refusing; a policy written,
read back, and an invalid one refused with the old file untouched; a data directory others can write, refused.

### 4. Readers and docs — P0

`release.yml` runs `cargo test --workspace --locked`; `cargo build --release` there still builds the binary
without UniFFI. `AGENTS.md`: the binding's place in the source-of-truth table, and the script with `swift
test` under Commands.

## Acceptance

- `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets --features integration -- -D
  warnings`, `cargo fmt --all --check`, `cargo check -p explosive-sandbox-core --target
  aarch64-unknown-linux-gnu`.
- `scripts/build-xcframework.sh`, then `swift test --package-path crates/ffi/swift`; `lipo -archs` names both.
- `git diff 67aba01 -- tests/` is empty. `./scripts/check.sh` prints 0 failed.

## Limits

- One build directory, `target/`; the disk is nearly full. Delete Swift's `.build` at the end.
- `tests/container_service.rs` with `--features integration` stops every container on the machine: never run
  it. No integration suite is needed for this task.
- Files: `crates/`, `scripts/build-xcframework.sh`, `Cargo.toml`, `Cargo.lock`, `.gitignore`, `AGENTS.md`,
  `release.yml`'s test step, this dossier, and in `src/` only what item 1 names.

## Implementation order

- [ ] Item 1, with its tests
- [ ] Item 2, with Rust tests of the lenient reading
- [ ] Item 3
- [ ] Item 4 and the acceptance above

## Surprises & Discoveries

- Ruling: `data_dir()` joins the functions the plan lists — `AGENTS.md` allows one resolver of that directory,
  and without this the app would hold a second — cost if wrong: one function.
- Ruling: `read_policy` returns an invalid policy with its refusal instead of only refusing — an editor that
  cannot open a broken policy cannot mend it — cost if wrong: one field.
- Ruling: the fields the app shows cross one by one beside the raw `data` — otherwise Swift would parse the
  journal, which the plan forbids — cost if wrong: fields to remove.
