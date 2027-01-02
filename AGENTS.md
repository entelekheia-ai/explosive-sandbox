# AGENTS.md — explosive-sandbox

One Rust binary that serves a CLI and an MCP server: it runs a command in a disposable sandbox under a
memory ceiling and returns a typed verdict of how the run ended. macOS only for now; the backend trait is
shaped for Linux and Windows later.

## Source of truth

| What | Where |
|---|---|
| Why it exists, the approaches considered, the measured platform facts | [`docs/explanation/sandbox-verdict-design.md`](docs/explanation/sandbox-verdict-design.md), and the decisions since in [Plan-001](./project/plans/shipped/001-sandbox-verdict-milestone-1.md) |
| The run spec and the verdict | the Rust types in `crates/core/src/spec.rs` and `verdict.rs` — the published JSON Schema is generated from them, never hand-edited |
| The journal of ended runs: what is written, where, rotation and reading back | `crates/core/src/journal.rs`; the line's format is `JournalEntry` in `crates/core/src/state.rs`, and that of the answers of `verify` kept beside it is `Verification` |
| What a run started from: the hashes of its files, the commit and what differs from it | `src/stage/tree.rs`, `src/stage/source.rs` (the project's folder, opened once for all that is read of it), `src/repo.rs`, `src/packages.rs` and `src/compose.rs`, compared with a commit in `src/verify.rs` and with the signatures of who published a package in `src/signed.rs`, the one place that uses the network; the fields are `FilesRead` and `FilesChanged` in `crates/core/src/state.rs`, and why is [ADR-0002](project/adr/0002-the-commit-and-what-differs-from-it.md), with [ADR-0007](project/adr/0007-one-scale-of-what-vouches-for-a-package.md) on what vouches for a package and [ADR-0005](project/adr/0005-what-is-tested-and-what-tests-it.md) on test files |
| What is particular to a package manager: where its packages are, what it makes of an archive, who can be asked about them | one adapter for each, in `src/packages/` (`npm.rs` for npm and pnpm, `cargo.rs` for vendored crates, `swift.rs` for SwiftPM), what a build of it does not need and the stage leaves out (`left_out.rs`), listed in `ALL` in `src/packages.rs`. An adapter says what to compare and opens nothing: `src/packages/compare.rs` and `src/signed.rs` alone make an answer. The battery in `src/packages/tests/battery.rs` runs on every one |
| The status document: the queue and the last runs as one view, and what of an entry it leaves out | `crates/core/src/status.rs` |
| What a repository says of a run that passed, and the full record behind it | the form is `Declaration` in `crates/core/src/certificate.rs`; `src/certificate.rs` writes and checks; why is [ADR-0006](project/adr/0006-a-declaration-of-a-passed-run.md) |
| One run by its name, with its command and what it printed, which the status leaves out | `crates/core/src/run_data.rs`; what of it says what ran, and why it can have no answer of `verify`, `crates/core/src/what_ran.rs` |
| What is portable and what is macOS's | `crates/core` builds with no Darwin-only API and names no backend; stages, launchers, the runs of `container`, `setup`, the CLI and the MCP server are in `src/` |
| The product's one executable: the command line is the library's `command()` in `src/lib.rs`, and the app's executable is it too when started as `explosive-sandbox` | `src/lib.rs`, `crates/ffi/src/command.rs`, `Main` in `apps/macos/App/ExplosiveSandboxApp.swift`; what else is in the bundle, `scripts/fill-bundle.sh` |
| How the launchers' containers are named and emptied before a run, whoever called the command | `identifier` in `src/backend/native/launchers.rs`, with the same name made by `scripts/sign-launcher.sh`; `clean_containers` in `src/backend/native.rs`, and for launchers of a team the hidden command `empty-containers` in `src/backend/native/emptying.rs`; why is [ADR-0008](project/adr/0008-containers-by-signer-emptied-by-the-app-itself.md) |
| Where the stage of an ended run goes, and who deletes it after the answer | `src/stage/trash.rs`; `src/request.rs` starts the hidden command `empty-trash`. Nothing reads from `work/trash/`, and no path in it is given to a run |
| One run as it is asked for, from its spec to every answer about it; what a tool of a model may ask | `src/request.rs`, and `answer` in `src/mcp.rs`, which the command `tool` and the MCP server share |
| How many runs are at work at once, and what each uses | the rule is `crates/core/src/admission.rs`, applied in `crates/core/src/queue.rs`; `src/machine.rs` reads the machine; the samples are in `usage/` of the data directory |
| What waits for a person's word before a model's call goes on, how the yes reaches the command, and which folder may be admitted for good | `src/consent.rs`; the texts of the questions, approved by the maintainer, in the plugin's `hooks/tools.ts` |
| What of an ended run a tool may read, and by whom | `src/output.rs` |
| How a run is asked to end, and by whom; the proof that a pid is a run's | `Stop` and `Caller` in `crates/core/src/backend.rs`, `src/process.rs`, `src/stop.rs`, `signal_owner` in `crates/core/src/queue.rs`; why each run is a process is [ADR-0003](project/adr/0003-a-process-for-each-run-and-none-at-rest.md) |
| The Claude Code plugin that the app carries: its tools and what it asks the person | `apps/macos/marketplace/explosive-sandbox/hooks/`; the tools' names, descriptions and schemas come from `src/mcp.rs`, printed by `explosive-sandbox tools` |
| Where `container` is started from, that its signature is valid, and whether it is Apple's | `crates/core/src/program.rs` |
| What the macOS app calls of the core, and the shape it gets it in | `crates/ffi/src/`, the one crate that knows UniFFI; the Swift source and the XCFramework under `crates/ffi/swift/generated/` are built from it, never edited or committed |
| What the macOS app knows and decides: reading the state, untrusted text, its link, the notice, Orchard, the connection to Claude Code (`Connector.swift` has the steps, `ClaudeCode.swift` what `claude` answers), stopping a run (`StopModel.swift`) the permissions (`PolicyDraft.swift`), and what ran, checking it and its certificate (`WhatRan.swift`, `VerifyModel.swift`, `CertificateModel.swift`) | the library `SandboxKit` of the Swift package `apps/macos/SandboxKit`; its library `SandboxUI` draws, and the app target in `apps/macos/App` only wires |
| Decisions | [`project/adr/`](project/adr/) |
| Work in flight | [`project/plans/`](project/plans/) and [`project/tasks/`](project/tasks/) |

## Invariants — break one and the product lies

- **A verdict never claims more than the backend enforced.** Every run copies its backend's
  capabilities into `enforced`; a soft memory ceiling is reported as `soft`, an uncontained process tree
  as `best-effort`. A test that asserts a verdict also asserts `enforced`.
- **Refuse, never fall back.** A backend whose probe fails returns `refused` with the reason. No code
  path may run a command with less isolation than the spec asked for.
- **The original project is never writable by what runs.** The host writes in it only what a certificate asks for, once the run is over: a new declaration in
  `.explosive-sandbox/journal/` and, with the first, `.explosive-sandbox/README.md`, following no link and replacing nothing (`src/certificate.rs`). Every backend runs on an APFS clone with the policy's
  `masks` removed (the container backend mounts the clone); no exception or mount points at the
  original path, and the host never follows a path inside a run directory. On `macos-native` an app the
  project ships can still be started through LaunchServices outside App Sandbox and reach the original,
  which is why that backend reports `filesystem` and `network` as `best-effort`; hostile code goes to
  `apple-container`.
  A stage is built only through `Stage::create_masked` or `Stage::create_masked_on_image` (container,
  the latter when its disk is `hard`) or `NativeBackend::stage_under` (native): `Stage::create`
  removes no masks and exists for tests, so a new entry point that calls it lets a masked file into the
  run.
- **Policy is the user's.** Caller input — CLI flag, spec file, MCP argument — can only tighten the
  policy file's limits; a looser request is `refused` naming the policy key. A person's yes in the plugin's own question is no caller input: it opens one resolved folder for one run, and only the
  hidden commands take it. No tool has an argument that says yes, or writes the policy.
- **What a native launcher lets its command write in is in its signature.** The app's launchers are signed with the app, for the usual data directory of
  whichever home, and run from inside it (`src/backend/native/launchers.rs`); a link that leads there, or any other data directory, gets copies that
  `setup` signs on the machine, and a copy made from another version is refused. A launcher without an embedded `Info.plist` dies at start
  with exit 133.
- **`container` is started from two fixed places and never by its name** (`crates/core/src/program.rs`): the `PATH` can start
  with a folder of the project, as under `npm run`, and what is found there would run on the host.
- **Timeouts are enforced by the host**, never trusted to the guest.
- **The plugin at the repository's root is a notice**, which the public marketplace serves from the default branch: no program, no tool, and the two options of
  0.2.0, whose values Claude Code shows only while a manifest declares them. `Cargo.toml` (`[workspace.package]`, the one version of every crate), that manifest, the
  app's plugin and the app carry one version, and the tag `v<version>` must match them all or the release fails.
- **The data directory has one resolver, `data::data_dir`.** `--data <dir>` (global flag) sets
  `EXPLOSIVE_SANDBOX_DATA` for the process; add no other way to find it. It must be absolute: a relative
  path is refused so a planted policy in the working directory is never read.

## Commands

- `cargo test` — unit tests of the binary and of `crates/core`; needs nothing installed. `cargo test
  --workspace` adds those of `crates/ffi`.
- `cargo check -p explosive-sandbox-core --target aarch64-unknown-linux-gnu` — that the core is still
  portable; needs the target from `rustup target add`.
- `cargo test --features integration` adds the tests that build and sign real launchers (needs a C
  compiler and `codesign`) or start containers (needs Apple `container` running with `alpine` pulled, and
  `debian:trixie-slim` for the one test of an image whose `sh` is dash, which skips itself without it);
  plain `cargo test` skips them. Native runs share one lock per user, so two native suites serialise.
  `tests/container_service.rs` runs `container system stop`, which ends every container on the machine:
  check `container list` and ask the user before running it, or name the other targets
  (`--lib`, `--test <name>`) to leave it out. The tests that say "free space fell" sample
  the whole disk. They wait for the other container tests, and still fail when another program writes: run one alone before believing it.
- `claude plugin test apps/macos/marketplace/explosive-sandbox` — the tests of the hooks module of the app's plugin: its tools, its
  questions and the `/explosive-sandbox-status` pane. The notice at the root is tested from a copy, since the command also takes every test below the folder:
  `t=$(mktemp -d) && git archive HEAD .claude-plugin hooks README.md | tar -xC "$t" && claude plugin test "$t"`.
- `scripts/package-app.sh app|image|feed <out>` makes the released app, its disk image and the feed of updates; ad hoc without `SIGN_IDENTITY`. `.github/workflows/release.yml` runs it on a `v*` tag and makes a draft: its `sign` job waits for the approval of the `release` environment, and the maintainer publishes the draft once its image is tried.
- `scripts/notices.py` prints the licences of what is linked into the app, and fails for a crate that has no text: put it in `scripts/licences/`.
- `scripts/build-xcframework.sh`, then `swift test --package-path crates/ffi/swift` — the binding as Swift
  calls it; needs Xcode and the Rust target `aarch64-apple-darwin`. Run the script
  again after any change to `src`, `crates/core` or `crates/ffi`: the Swift tests run over what it last built.
- After that script and `cargo build`, `swift test --package-path apps/macos/SandboxKit`: the tests over the
  binary skip themselves without it, and the one over a real panel while the screen is off or locked.
  `SANDBOX_SHOTS=<dir>` makes it write each view there as an image. Then `xcodebuild -project apps/macos/ExplosiveSandbox.xcodeproj -scheme
  ExplosiveSandbox -destination 'generic/platform=macOS' -derivedDataPath apps/macos/build -packageAuthorizationProvider netrc build`: always with
  that `-derivedDataPath`, and with `netrc`, or Xcode asks the user's keychain for github.com. An uncommitted `apps/macos/Local.xcconfig` sets one's own identifier and team.
- `SANDBOX_TEST_CLAUDE=<folder>` before `swift test --package-path apps/macos/SandboxKit --filter ConnectAcceptance` connects the Release app over the real
  `claude`, with a configuration of its own in that folder; needs that build and the tag `v0.2.0`.
- `scripts/prove-signed-app.sh <app>` is the proof of native runs over an app signed with a Developer ID, before each tag: it uses the usual data directory, so it is the maintainer's to run.
- `ES_LAUNCHERS_AS_IN_THE_APP=1 cargo test --features integration --lib backend::native` runs the native acceptance with launchers signed as the app's.
- `EXPLOSIVE_SANDBOX_TEST_IDENTITY=<identity>` before the native tests signs their launchers with it, in debug builds only, and `EXPLOSIVE_SANDBOX_TEST_PROGRAM` is then a copy of
  `target/debug/explosive-sandbox`, or the app's executable, signed with the same identity. **Ad hoc tests prove nothing of a release**: macOS treats the containers of a team otherwise, so
  both forms run before a tag.
- `EXPLOSIVE_SANDBOX_TEST_BIN=<app>/Contents/MacOS/explosive-sandbox` before `cargo test --test <name>` runs that suite
  over the command in the app.
- `EXPLOSIVE_SANDBOX_TEST_MACHINE=<file>`, with four numbers, is a made-up machine for the rule of admission, in debug builds only: the tests over the binary give one with room, so what else the Mac does decides nothing.
- `./scripts/check.sh` — the governance gate; needs the `vibe-ops` CLI on `PATH`.

## Agent config layout

Rules live in [`.agents/rules/`](.agents/rules/) and reach Claude Code through relative symlinks in
`.claude/rules/`; never put a real file in `.claude/rules/`.

## License rules

- New `.md` documents need **no license header** — the root [`LICENSE`](LICENSE) covers the repository.
- Non-code example/fixture files need no header either.
- Source files (`*.rs *.c`) carry a one-line SPDX header at the top:

  ```text
  // SPDX-License-Identifier: Apache-2.0
  ```

  `./scripts/check.sh` refuses a source file without it. Swift files carry it too, and nothing checks them.

## Keeping this file current

1. When you list the repository, compare it with this file.
2. Update it when a backend is added, a module under `src/` or `crates/` becomes authoritative for something, an
   invariant above stops being true, a cargo feature gates a new class of test, or a rule or skill is
   added under `.agents/`.
3. Edit the one affected line, and mention the edit in the task that caused it.
