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
| Status | In Progress |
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

- [x] Item 1, with its tests
- [x] Item 2, with Rust tests of the lenient reading
- [x] Item 3
- [x] Item 4 and the acceptance above

## Surprises & Discoveries

- Ruling: `data_dir()` joins the functions the plan lists — `AGENTS.md` allows one resolver of that directory,
  and without this the app would hold a second — cost if wrong: one function.
- Ruling: `read_policy` returns an invalid policy with its refusal instead of only refusing — an editor that
  cannot open a broken policy cannot mend it — cost if wrong: one field.
- Ruling: the fields the app shows cross one by one beside the raw `data` — otherwise Swift would parse the
  journal, which the plan forbids — cost if wrong: fields to remove.
- Ruling: `write_policy` also refuses text over the 1 MiB limit — `read_policy` would refuse the file it left —
  cost if wrong: one condition.
- Ruling: `write_policy` refuses a path that is not absolute — the directory of a bare name is the empty path,
  which `check_private` passes as "does not exist" — cost if wrong: one condition.
- Ruling: `write_policy` resolves links on the way to the directory before it judges it, as `status::read` does,
  and refuses a link as the file itself, whatever its name — otherwise a linked data directory would be read
  and not written — cost if wrong: one call.
- Ruling: `replace_private` in `data` does the write, through the descriptor of the directory it judged;
  `rename` and `unlink` moved from `journal` and `queue` to `dirs`, so there is one of each — a path judged and
  then opened again could be another directory — cost if wrong: two functions to move back.
- Ruling: `read_policy` refuses a file that is not UTF-8 instead of returning it with a refusal — the text
  cannot cross as it is, and a lossy copy would be saved over it — cost if wrong: one branch.
- Ruling: the generator is a binary behind the crate's feature `bindgen` — the library the app links then never
  compiles it — cost if wrong: one feature.
- Ruling: `cargo-platform`, which only the generator uses, is locked at 0.3.1 — the newest needs Rust 1.91 and
  the workspace promises 1.89 — cost if wrong: one `cargo update`.
- Ruling: the thrown error is the enum `CoreError` with the one case `Refused`, and `PolicyText.refusal` is a
  record of the same two fields — UniFFI has no error that is a record, and a value the app reads is plainer
  without a case to match — cost if wrong: a name and one type.
- Ruling: one item of `argv` that is not text makes the whole `argv` absent, and one member of `enforced` that is
  not text goes alone — a command short of an item is another command — cost if wrong: one line each.
- Ruling: `bindgen`, a build dependency of the binary, stays on `syn` 3.0.10 in `Cargo.lock`; relocking
  `cargo-platform` had moved it to 2.0.119, and the line was put back by hand, which `--locked` accepts — this
  task has no reason to change what the binary is built with — cost if wrong: one line of the lock.
- Observation: a `policy.json` that is a link or that others can write is refused by `write_policy` with key
  `setup`, which is `check_private`'s, and by `read_policy` with key `policy`.
- Observation: `scripts/check.sh` reads the SPDX header of tracked `.rs` and `.c` files only (`.vibe-ops/ops.json`), so
  it said nothing of this task's new files before they were staged, and never does of `.swift` and `.sh`.
- Observation: a journal with lines and no `journal.lock` is read as empty (`journal::recent`), so a fixture
  written by hand needs that file.
- Observation: UniFFI is under MPL-2.0; its runtime is linked into the app and part of its text is in the
  generated Swift, so the app's notices have to name it.
- Measured: `target/` is 6.6 GB at the end, 5.8 GB of it `target/debug`; the disk's free space went from 22 GB to
  15 GB during the task. `cargo test --workspace` went from 313 tests to 328; the Swift package has 7.
- Reviewed: 5c4835b..fb19f00, architecture lens, security lens on the policy write. No blocker and no major.
  161 of 161 answers of the v0.2.0 binary and of this one were the same.
- Ruling: every function of the binding refuses a path that is not absolute — an empty data directory skipped
  the ownership check and read a policy from the working directory — cost if wrong: one function.
- Ruling: `never_stored` carries the sizes of a `--secure` run, and `clipped` says that the command may be cut —
  without them the app had to parse the raw data, or showed a cut command as the whole one — cost if wrong:
  one field.
- Deferred minor: a process killed between the new policy file and its rename leaves `.policy.json.<pid>.<nanos>`,
  mode 0600, that nothing removes.
- Deferred minor: no workflow builds the XCFramework or runs the Swift tests; the plan that releases the app adds
  it.
- Observation: the container tests of the final tree passed but for
  `container_a_deleted_but_open_file_still_counts_against_the_disk_limit`, which samples the whole disk (the
  idle run had lost 218 MiB too). Alone it passed.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
