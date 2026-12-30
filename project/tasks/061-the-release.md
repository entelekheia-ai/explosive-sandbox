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

# Task: The release of the app

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 7 |

---

## Context

The track is "The release" in the plan. Its design is in "Packaging and updating" and "Who has a version before the app", and its acceptance is the
track's own text. It settles the plan's "Carried" items for Track 7.

**Everything that is public or signs as the maintainer is theirs**: the signature with the Developer ID, the notarisation, the key of the updates, the tag,
the release and the push. This track makes all of it ready, tried with ad hoc signatures and a feed on this machine, and stops there.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | Proof that a launcher inside a signed bundle, with the exception relative to the home, isolates as the copied one does | M |
| 2 | P0 | The launchers: signed as the bundle is, run from it for the default data directory, compared by hash for another | L |
| 3 | P0 | One version, in `Cargo.toml`, the plugin's manifest and the app | S |
| 4 | P0 | Sparkle, its feed, and an update while a run works, over a feed on this machine | L |
| 5 | P0 | The disk image, and the script that makes, signs and checks the whole | M |
| 6 | P0 | The release workflow: the Swift tests, the app, the image, the feed | M |
| 7 | P0 | The notice in the place of the plugin at the repository's root; the shim, its pins, `install.sh` and their tests removed | M |
| 8 | P0 | The notices of the crates and libraries in the app, and no path of the machine that built it | S |
| 9 | P0 | The age of a version, in the status, the pane and the command | S |
| 10 | P0 | `README.md` with the picture, `AGENTS.md`, the release's notes | M |
| 11 | P0 | The security review on the strongest model | M |
| 12 | P0 | What the maintainer does, step by step, with what each step should show | S |

## Decided for it

- **The order** is that of the table: the first proof decides item 2, and the plan has the other way if it fails.
- **The version is 0.3.0**, the first after the published one, unless the maintainer says another.
- **The work of the plan on package managers comes in before item 3**, so that one tree is reviewed and released.
- **Nothing here runs with the maintainer's identity.** A script takes the identity as an argument, and without one signs ad hoc. No secret is read, asked for
  or written.

## Implementation order

- [x] P0 — items 1 and 2
- [x] P0 — items 3 to 6
- [x] P0 — items 7 to 10
- [x] P0 — items 11 and 12, of which what is the maintainer's to do is left

## Surprises & Discoveries

- Observation: a launcher inside a signed bundle (`Contents/Helpers/launchers`), signed ad hoc with the hardened runtime and with its exception relative to the
  home, was compared with the copied one of today over fifteen attempts: writing in and out of the work folder, reading outside it, the home, another's
  preferences and the app's own files, the network, a signal to another process. The answers were the same in all, and the bundle was still sealed. A launcher reads
  the folder it is in, wherever that is, so it stays in one that has nothing else. A signature with the Developer ID was not tried: it is the maintainer's.
- Observation: the 41 tests of the native acceptance pass with launchers signed as the app's, relative to the home and with the hardened runtime, as with
  those that `setup` signs. With another folder in that exception they fail.
- Ruling: a data directory that a link leads to, or that is not the usual one of the account's home, gets signed copies — the exception holds for the real
  path alone — cost if wrong: one more `setup` for a user who moved their data by a link.
- Ruling: the build asks the command itself what to sign each launcher with (`launcher-entitlements`) — one place says what a launcher may do — cost if wrong:
  none seen.
- Ruling: the day of the build comes from the release, by `EXPLOSIVE_SANDBOX_BUILT`, and a build of one's own has none — a build made twice from one commit is then
  the same — cost if wrong: such a build never says its age.
- Observation: 183 crates are linked into the app, none under the GPL; `scripts/notices.py` gathers their texts, 390 KB of them, and fails for a crate that has none.
  The app had 382 paths of the machine that built it, all from Rust; it has none since the build renames them.
- Ruling: Sparkle is in the app and not linked with it, and is loaded by name when the app opens — the command is the same executable, and would have loaded it at each start and not
  started without it — cost if wrong: a name of Sparkle's that changes is found by the trial of an update, not by the compiler.
- Ruling: the app looks for updates only when the build was given their public key; a build of one's own has none — cost if wrong: whoever builds it looks for new versions by hand.
- Observation: a whole update was tried on this Mac with a throwaway key, a feed on it and a copy of another identifier: the old app took the signed feed and the image by itself, and the new one was in
  its place a second after the old one ended, still sealed. A container run that was at work meanwhile ended `ok` with all its output, and the next run was the new version's. A
  feed with one word changed, and an image with one bit changed, were not installed.
- Observation: the app is 16 MB, its image 10.7, and the command starts in 5.4 ms, as before Sparkle.
- Observation: `xcodebuild` asks the keychain for a password of github.com to fetch Sparkle's public archive, and waits for the user: `-packageAuthorizationProvider netrc` keeps it from asking.
- Ruling: the release is made as a draft, by two jobs: the one that compiles has no secret, and the one that signs runs nothing of what was built — the feed answers with a version only
  once its release is published, so the maintainer can try the notarized image first — cost if wrong: one more click.
- Ruling: the workflow runs the Swift tests of the binding and of SandboxKit, and not those that draw windows, which run before the tag — a runner's screen was not tried — cost if
  wrong: a view that broke between the gate and the tag.
- Observation: with a private key that is not the app's, `generate_appcast` warns, exits 0 and leaves the image unsigned in the feed. The step `feed` refuses that.
- Deferred minor: the workflow itself has not run; its scripts passed shellcheck, and its steps `build`, `sign`, `image` and `feed` ran on this Mac, ad hoc. The label `xcode-27`
  and its Xcode 27.3 are from the runner's published list.
- Reviewed: f233b5c..db8b00e for the release, and 42df948..db8b00e as a whole for the core and for the app with its plugin, by three reviewers on the strongest model. Every
  finding that stood was fixed in one commit, with a test but for the one about an app moved while a run waits; the two spots of the packages that only their author had read are right.
- Ruling: the plugin starts the container system through the app's own command, with no time limit, and no longer by the path of `container` — the command finds it, checks it and cleans its
  environment in one place, and a slow download of the kernel is not cut after ten minutes — cost if wrong: a start that hangs waits until the call is cancelled.
- Ruling: a yes to the network about a folder counts only for a run of that very folder — cost if wrong: a run compared from a clone stays offline when a model asks.
- Observation: on macOS the end of a nameless pipe can be inherited by a program that another thread starts at that moment, so a test that closes it is not sure that it is closed. Two tests
  failed for that under load, and use a named pipe now.
- Deferred minor: "Open in app" in the pane opens the app in `/Applications` alone.
- Deferred minor: the tag of a release is checked to be on the default branch only by the workflow that the tag brings; the approval of the `release` environment is the gate.
- Observation: on 2026-12-28 the maintainer used the installed app in real sessions of Claude Code, answered its questions, and had a certificate saved by a model on their yes. After that `codesign
  --verify --deep --strict` still accepts the app.
- Observation: on 2026-12-28 and 29 these passed on the installed build or on this machine: `tests/container_service.rs`; stopping a run from the app, which came back as `interrupted`, "the user stopped
  it"; and the questions about a folder, the network and a certificate, in a real session. The key of the updates is made and stored in the repository's settings.
- Observation: on 2026-12-29 the maintainer quit the app with changes that were not saved, and saved a certificate with "Save as…" through the system's panel. Both passed.
- Left: the workflow on GitHub, the Developer ID and the notarisation, and a clean account.
- Reviewed: 855b70f..3e0302b, security, two changes to what "Always allow" covers and to which folder a run is read from: no blocker, no major. What stood is mended in the commit after it.
