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

# Task: What ran, in the app, and the app's memory

| Field | Value |
|---|---|
| Status | Done |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 6 |

---

## Context

The track is "The certificate, and the app's memory" in the plan. Its design is in "The certificate" and at the end of "What the sandbox uses", and its
acceptance is the track's own text. It settles the plan's "Carried" item for Track 6, on characters that reverse the direction of text.

It writes `crates/ffi/src/`, the app (`apps/macos/SandboxKit`, `apps/macos/App`) and `docs/reference/`. In the core only what the binding cannot take
from what is there.

Gate: that of [Track 4](./058-admission-and-usage.md).

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The binding gives what ran, the answers kept for it, and which one stands | M |
| 2 | P0 | "What ran" in a run's view, and the result alone in the lists | L |
| 3 | P0 | Verify and Verify again, the notice before the first use, offline | M |
| 4 | P0 | What a run that has no answer, or can have none, says | S |
| 5 | P0 | What the app's memory holds, and the least that brings it near 25 MB with no window open | M |
| 6 | P0 | The acceptance over real runs | M |
| 7 | P0 | A review of Tracks 5 and 6, with the security lens | M |
| 8 | P0 | The certificate of a run, saved from its view: in the repository, or in a folder that the person picks | M |

## Decided for it

**What the app shows is the core's word.** Which answer stands is `Verification::standing`, and why a run can have none is told by the core too. The app
makes no judgement of its own: `verified` is on the screen only when a kept answer that stands says it.

**The words.** What happened and what ran are two parts. Before an answer, "not checked yet", with no colour. After one, `result` in the words of
`docs/reference/verify.md`, its reasons first with their count and places, then one line for each package manager with what vouches for how many: `signed`,
`published`, `git-commit`, `locked`, `none`, `contradicted`. A manager, a step, a result or a reason that the app does not know is shown by its name with a neutral mark. So a
package manager that a later version adds needs no change here.

**What it lets through is said beside "verified"**, not under it: excepted files, test files, packages outside the lockfile, no registry asked and why. A
declaration of the run, when the record of one is there, is a line with its date and the file. The app saves one too, by item 8: decided by the maintainer on
2026-12-27, relayed by the coordinating session, in place of "the app writes none".

**Saving a certificate** (the same decision). A button in the run's view opens two choices: "Save in the repository", at the root of the run's repository, and
"Save as…", a folder picked in the system's panel. In both the folders are the same: `.explosive-sandbox/journal/<day>-<commit>-<record>.json`, and the README in
`.explosive-sandbox/` when there is none.

- The app writes no file. It starts `explosive-sandbox certificate save --run <name> --repo <project> --about=<text> --reading=<text> [--to <folder>]` through
  `Program`, with `--offline` when the person chose to stay offline. The answer is `{"certificate": {"file", "page"?}}` or `{"certificate": {"none"}}`, with exit
  code 0 or 4. `--to` is added to the command elsewhere, and is tested here over a stand-in until then.
- It asks for `about` (one line, 200 characters at most) and `reading` (one line, 1000 at most) and says that both are public. Neither is filled in or suggested.
- The button is active only when the run ended with exit code 0, a kept answer that stands says `verified` about its own commit, the run is not `secure` and it has
  a project. Else it says why. A refusal of the command is shown, as untrusted text.
- Then it shows the file, with "Show in Finder". It makes no commit, and says that adding the file to the repository is the person's.

**Verify** starts `explosive-sandbox verify` over the run's own commit and folder through `Program`, one at a time for a run, with a way to stop it. It uses the
network by a person's click, unless the policy says never. Before the first time, and until the person answered once, it says what is sent and where, with
the choice to stay offline; the choice is kept, can be changed beside the button, and is not the policy's.

**Untrusted text**: names, paths, the summary and refusals go through `Exact` or `Shown`, as everywhere in the app.

**Memory** is `phys_footprint` of the Release app: started and never looked at; after the menu was opened and closed; after the history window was opened on a
run with 1 MB of output and closed. The aim is 25 MB in each. What it is made of is found with `footprint`, `vmmap` and `heap` before anything is changed, and a
change that gains less than 1 MB is not made.

## Implementation order

- [x] P0 — items 1 to 4
- [x] P0 — item 8
- [x] P0 — item 5: found and measured, the aim not met by code
- [x] P0 — item 6
- [x] P0 — item 7: the review of Tracks 5 and 6 was done and what it found is fixed. Cut from here: "Save as…" to its end in the system's panel, which cannot be driven from outside, goes to Track 7

## Surprises & Discoveries

- Observation: the brief says that `run_data::read` gives "the reasons it can have none". It gave the answer and a count only: those reasons are in
  `src/verify.rs`, private and closed to this track. The commit of a run was not in what it gave either: it is the first member of `sets.over`, which the status view
  takes out, and `files.git` is the hash of the `.git` folder.
- Ruling: `crates/core/src/what_ran.rs` reads both from the journal's line, in the order `verify` looks — the app may judge nothing itself — cost if wrong: two lists of
  reasons to keep the same. One that this one lacks is still said by `verify` when it is asked.
- Ruling: the binding cuts an answer, not the app: 20 reasons, 10 places, 8 managers, 8 words, each with how many are left out, and `contradicted` first — a line of the
  journal has no bound of its own — cost if wrong: a reason past the twentieth is only counted.
- Ruling: a result that this version does not know is said as "no answer", with "a word that this one does not know", and not by its name — the core reads any other word as `none`
  (`VerifyResult` in `state.rs`) and the word is lost there — cost if wrong: one word less on the screen. A reason, a step and a manager are shown by
  their names.
- Ruling: `answers(data, id)` in the core and the binding gives the answers alone, and the app asks it each time the state is read while a run that ended is shown — the
  status has only a word, for 250 runs, and nothing of an answer about another commit; reading the run again would read its megabytes — cost if wrong: one more read of
  `verifications.jsonl` each two seconds while the window is seen.
- Ruling: "What ran" stands above "What happened" in the details, which was "Run" — what happened is in the header already, and below the facts of the run the answer would be out
  of sight — cost if wrong: the order of two sections.
- Ruling: a run nobody checked has nothing in the lists — "not checked yet" on each line says nothing — cost if wrong: a word to add.
- Ruling: `unconfirmed` and "no answer" have the neutral mark, `differs` the red one — nothing is known against the first two — cost if wrong: a colour.
- Ruling: with no choice made and under the policy's "never", the app passes `--offline` itself, so the answer says "as was chosen" and not "by the policy" — else a policy changed between its read
  and the command would ask the network before the notice — cost if wrong: the reason in that one case.
- Ruling: the choice is `verifyNetworkChoice` in the app's preferences. A word there that is not known is no choice, and the notice comes again.
- Ruling: "Stop" and quitting the app kill the check. A certificate being saved is left to end when the app quits — cut in the middle it would leave a record with no
  file — cost if wrong: a process that outlives the app for the length of a save.
- Ruling: the two texts are checked by the core's own `Request::check`, through the binding, before the buttons work — one rule and not two.
- Ruling: `Program.ask` takes a `Stopper` — it had no way to be ended early — it kills the process group while its number cannot be another's.
- Observation: a saved certificate asks `verify` again when the kept answer does not count the packages of the run, so it gets `--offline` as a check does: also when no choice was made.
- Observation: a test of this track built its input with `vec![value; n]` of a JSON value that held a megabyte, and took some 120 GB of memory in 30 s before the code under test began. It was
  killed from outside. A clone of a value clones its texts. The input is now one more than each bound: 1.9 MB for that test, 7.4 MB for the suite.
- Observation: over real runs in containers, in a data directory and projects made for it, the Release app under another identifier said for each kind: `verified`, `verified` with a test file, `verified` with three npm packages
  signed (asked after the notice), `differs`, `unconfirmed`, checked only against another commit, no repository, inline files, secure, refused, not checked. An answer made by the
  command in a terminal was on the screen within 2 s with no click.
- Observation: `certificate save` over the real command: in the repository, the same run again (a second file), in another folder, in a link (the path that comes back is
  where it leads), in a folder that is not there (refused, with the reason shown), and of a run that `differs` (refused). The system's panel was opened and not proven to
  the end: driven from outside it did not take the folder.
- Observation: the app's memory, `footprint` of the Release build under another identifier, before this track and after it, and after it with `MallocSpaceEfficient=1` in its environment:

  | MB | Before | After | With the variable |
  |---|---|---|---|
  | Started and never looked at | 24, 23 | 24, 23 | 15 |
  | The menu opened and closed | 38, 37 | 35, 41 | 23 |
  | The window too, on a run with 1 MB of output, and closed | 63, 60 | 67, 60 | 34 |
  | The window five times | 60, 50 | 54, 62 | 34 |
  | Only the window, in a new process | 54, 55 | 55, 53 | 29 |

- Observation: what it is made of, by `vmmap -summary` and `heap`. After the window, 51 MB of 63 are the allocator's: 19 in use and 32 in pages that hold little and are not given back.
  The other 12 are the data of the system's libraries, tables of pages and layers. Of what is in use, 7 MB are there when the app starts and 8 more come with the first window: metadata of Swift, tables of
  Objective-C, SwiftUI, symbols and formats of numbers. Of the app's own objects less than 50 KB are left once the window is closed, and the run and its text are gone. `malloc_zone_pressure_relief` gave back 0
  bytes, and left the footprint as it was.
- Ruling: no code was changed for the memory — nothing of the app's own is worth 1 MB, and what is left is the allocator's — cost if wrong: the aim is met by none of the states after a window.
- Observation: `MallocSpaceEfficient=1` takes 9 to 31 MB off. As `LSEnvironment` in the app's `Info.plist` it reaches the app that `open` starts, with the hardened runtime too: 14 MB at rest.
  It is a variable of Apple's allocator that `man malloc` does not list, the app's commands inherit it, and `apps/macos/Info.plist` is not in this track's files. It is left for the coordinating session.
- Ruling: what a record or an answer of a later form leaves unknown is said, "what differs from it is not known", and its words of what vouches are not shown — silence would read as all being well.
- Ruling: `RunModel` holds back an answer about a run that is no longer chosen by comparing the identifier, with no test — the reads and the questions go through one queue, so no
  fault planted there could be seen — cost if wrong: a guard that never works.
- Observation: a file of answers that cannot be read when a run is first shown reads "not checked yet", since `run_data::read` takes it for none, as it did before. The next answer that can be read mends it.
- Ruling: the app sets `MallocSpaceEfficient=1` for itself, in `LSEnvironment` — nearly all it holds beyond its start is nearly empty pages of the allocator,
  and no code of ours holds them; the programs it starts get a short list of variables, without this one — cost if wrong: the app uses what it used before.
- Ruling: `EXPLOSIVE_SANDBOX_CONTAINER_SERVICE` goes to the app's command beside the two variables of `secure` — it too can only tighten, and no command the app starts today uses it but to say so — cost if
  wrong: a value that is not known is refused, as in a terminal.
- Ruling: a refusal of the command is searched for the folders the app gave it, those above them and what a certificate adds to them; the longest that is there is taken out and stands below, in quotes — the
  command gives one sentence and no field for the path — cost if wrong: another path stays in the sentence, which then is cut in its middle and keeps its end.
- Ruling: a save or a check that ended with no answer is "not known", with a state of its own; the form keeps what was typed — cost if wrong: one more look in a folder.
- Ruling: the states of a check and of a save are kept by the run's identifier, as the command is given it.
- Observation: the notice of who is asked names the git hosts since the packages of SwiftPM came in. A choice made before that stands: no version of the app with the choice was released.
- Ruling: the folders that were left out of a run (`unneeded`) are said beside the word of the answer and in a line of their own — the kept answer does not count them, so they are read from the run's record —
  cost if wrong: a word too many beside "verified".
- Ruling: `swift` is a manager that the app knows, so it has no neutral mark — `verify` of this version speaks of it.
- Ruling: with the usual data folder the setup is done when the policy is there, whatever version of the app did it — the launchers are the app's own, and `setup` signs none — cost if wrong: Connect offers no
  setup where one is missing, and a run says so.
- Observation: over the real `claude`, 0.2.0 with `secure` on and `container_service` at `refuse`, updated to the notice at the root of this repository, gave both to Connect: the plugin of the app has
  `secure` on, the policy went from `start` to `refuse`, and the notice was removed.
- Observation: `scripts/fill-bundle.sh` runs the app's executable before Xcode signs it, and Xcode links it with no signature (`-no_adhoc_codesign`), so macOS kills it: a build that links anew fails
  with "Killed: 9". Signed by hand once (`codesign -f -s -`), the same build passes. The script is not of this track.
