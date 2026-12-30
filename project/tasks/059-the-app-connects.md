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

# Task: The app sets the machine up and connects to Claude Code

| Field | Value |
|---|---|
| Status | Done |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 5 |

---

## Context

The track is "The app, setup and Claude Code" in the plan. Its design is in "Connecting to Claude Code", "Who has a version before the app",
"Asking the person" and "What the sandbox uses", and its acceptance is the track's own text. It settles the plan's "Carried" items for Track 5.

It writes the app (`apps/macos/App`, `apps/macos/SandboxKit`), and the pane of the app's plugin; of the binary, only what the app needs and has not. It
is done in two parts, one after the other: first the connection, then what is shown of use and permissions.

Gate: that of [Track 4](./058-admission-and-usage.md).

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | One way to start a program that leaves nothing behind when its time ends | S |
| 2 | P0 | Claude Code asked and told through its own command: the marketplace, the plugin, its options | L |
| 3 | P0 | The steps of Connect, each read back, and the window that shows them | L |
| 4 | P0 | Setup, the link for the terminal, other harnesses, the repair of a moved app | M |
| 5 | P0 | The migration from 0.2.0, over real plugins in a configuration of its own | M |
| 6 | P0 | What the sandbox uses, in the menu and in the plugin's pane | M |
| 7 | P0 | Stop a run | S |
| 8 | P0 | The two permissions, with three choices each, and a warning for a session that cannot read them | M |
| 9 | P1 | What Plan-005 left: unsaved edits on quitting, the leftover temporary policy, the two missing tests | S |
| 10 | P0 | The acceptance, and a review with Track 6's | M |

## Decided for it

**Where `claude` is.** `~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin` and `~/.claude/local`, in that order, or the file the user chose, which is kept.
Never the `PATH`. It is started with no shell, from the home folder, with a time limit, and every answer is its `--json`. An answer that cannot be read
is a failure of that step, said with what `claude` printed, and never taken for a yes.

**Nothing is done before the click.** The window lists the steps as they will be done for this machine, with what was found: an old plugin and its
options, rules that name old tools, sessions of the old version at work. A step that needs nothing says so. After the click each step is done, read back
and marked; the first that fails stops the rest, says why, and leaves what came before. Doing it again goes on from what is there.

**The order protects the options.** Read the old options; add the marketplace; install the new plugin with them; read them back; compare; and only when
they are equal uninstall the old one. `secure` counts most: an option that cannot be read, or that comes back other than it was, stops there.

**The app edits no file of Claude Code.** Rules that name old tools are read from the user's `settings.json` alone, listed with the new name beside each,
`deny` first, and never changed.

**The link `~/.local/bin/explosive-sandbox`** is made when nothing is there, or when what is there is a link to this command in an app. Anything else is left as it
is and said.

**The place of the app.** From a disk image, a read-only volume or the temporary place of a quarantined app, Connect is refused with the words to move it.
At each start the registered folder is compared with the app's own, by asking `claude` only when the app's place is not the one kept from the last
time, so an ordinary start runs nothing.

**A session of 0.2.0** is a process of the user whose executable is under `release/` of the data directory. Saving a key that it cannot read says how many there
are and what happens to their runs, in the question that the save asks anyway.

**Permissions** are "Ask me", "Always allow" and "Never" for each of `verifyNetwork` and `containerService`, in the settings' own part and not among the limits. "Always
allow" is looser, so it is listed and confirmed as any looser policy. The Start button works whatever the choice: a click is the user's word.

**What is shown of use** comes from the status document and from nowhere else. The app starts no program at intervals.

**Tests** use a stand-in for `claude` that keeps its state in a folder, and once, for the acceptance, the real one with a `CLAUDE_CONFIG_DIR` of its own. The
user's own configuration is never touched.

## Implementation order

- [x] P0 — items 1 to 5
- [x] P0 — items 6 to 8
- [x] P1 — item 9
- [x] P0 — item 10: the acceptance over the real `claude` passed, the review was done and what it found is fixed, and a real session on 2026-12-28 left the seal whole

## Surprises & Discoveries

Items 1 to 5:

- Ruling: an option is read only when it is in exactly one of `configured` and `unconfigured` and its value is one it can have. One that the manifest does not declare is in neither. For a
  stored value that it does not take, as `secure: true` in place of `"true"`, `claude plugin configure --json` of 2.1.358 exits with 0, prints the default under
  `inputs` and names the option in both lists. Cost if wrong: Connect stops where it could go on, and the user sets the option again.
- Ruling: `secure` ends up on when the old plugin or the one already there has it on. A second try, or an option set by hand between two tries, never turns it
  off. Cost if wrong: someone who turned it off in the new plugin and still has the old one turns it off once more.
- Ruling: an old `container_service` that is not set counts as `refuse`, its default, so a policy with `start` becomes `refuse`: until now both had to say
  `start`. Cost if wrong: the user allows it again in the settings.
- Ruling: Connect refuses a bundle that `codesign --verify --deep --strict` does not accept, or that does not meet the requirement of the
  process that is open. "The tools in Claude Code" of the plan asks for it, this dossier did not. A build has no team, so the open app is what the
  bundle is compared with, and not a fixed team. Cost if wrong: a bundle replaced and opened again by someone with another certificate is not told apart.
- Ruling: the order is marketplace, policy, plugin, old plugin, setup, link. The policy comes before the plugin, so that no session has the new plugin
  under a policy looser than what held; setup is where the plan has it. Cost if wrong: a failing setup is seen with the plugin already there, and its runs are refused naming `setup` until it is done.
- Ruling: what `setup` says of the container system and its images is no failure of Connect. It is shown, with the Start button when the system is
  stopped, and "Check again"; a start asks again by itself. Lines are told apart by their first word. Cost if wrong: a new kind of line of `setup` counts as a failure, which is the safe side.
- Ruling: setup is done again when the launchers in the app are not those of the last setup, by a hash kept in the preferences. So who is connected changes
  nothing, and an update signs its own. Cost if wrong: one more click after an update.
- Ruling: at the click everything is looked at again, and when it is not what was listed, nothing is done and the new steps are shown. Cost if wrong: a second click.
- Ruling: an old plugin of a project is named and stays, since it can be removed only in that folder. When it is the only one, Connect stops: its options cannot be
  read from outside, and it says that `secure` is not taken over. Cost if wrong: that user runs two commands and may set one option.
- Ruling: with no `claude` at hand the two commands are for a terminal, not for a session as the plan has it. They were tried with a path that has a space, and in a
  session they could not be. Cost if wrong: two lines of text.
- Ruling: the line for the `PATH` is always shown, as "if a terminal does not find it". An app does not see the terminal's `PATH`, and asking the user's shell
  runs their profile. Cost if wrong: a line some do not need.
- Ruling: `claude` is started with a `PATH` made of its own folder and the usual ones, since an app from the Dock has none of the user's and one kind of
  installation needs `node`. Cost if wrong: that installation says it finds no `node`.
- Ruling: the menu offers to connect until the window was opened once; after that it is in the settings. Cost if wrong: who closed the window has to find it there.
- Ruling: when the registered folder is another copy of the app that is still there, the menu says so and does not call it moved. Cost if wrong: words.
- Ruling: a program is started with `posix_spawn` in a group of its own, and not with `Process`. It is collected only after the group was ended, so the number is
  nobody else's. Cost if wrong: a child that leaves the group is not ended, as with any such limit.
- Observation: `SecStaticCodeCheckValidity` with the flags for nested code and strict validation accepts a bundle with Finder information or a resource fork,
  which `codesign --verify --deep --strict` refuses. So `codesign` itself is asked.
- Observation: `claude plugin configure <plugin>` prints only which options are set; the values are in its `--json`.
- Observation: `claude plugin install` exits with 0 and `outcome: ok` when it does not take the options, with `configApplied: false`.
- Observation: after a move, `plugin configure` says that the plugin is not installed, while `plugin list` has it with `errors`. Its options come back with the
  marketplace. `marketplace remove` would delete them, so Connect never calls it.
- Observation: `uninstall --scope user` leaves the options in `settings.json` while the plugin is still installed for a project.
- Observation: today's policy editor writes no key or value that 0.2.0 cannot read (its keys, in `PolicyDraft.swift`, are all in `Policy` of
  `src/policy.rs` at the tag `v0.2.0`, and it writes `start` or `refuse`), so the warning of item 8 has nothing to warn of before the permissions are there.
- Observation: the acceptance of items 1 to 5 is `ConnectAcceptanceTests`, with `SANDBOX_TEST_CLAUDE=<folder>` over the Release app of `apps/macos/build` and the
  real `claude`. Not tried: a click in the window of the app that runs, and the signature after an interactive session.

Items 6 to 9:

- Ruling: a sample of use is read with the state, every two seconds while the menu or a window can be seen, by the clock that was there. `usage/` is not watched, so with
  nothing open a sample causes no read. Measured in a debug build with the menu open, one container at work and 60 ended runs: 1.3 to 1.5% of a core. Cost if wrong: a number up to
  four seconds old.
- Ruling: whether the container system runs is asked when the menu or a window comes into sight and when the app comes to the front, and no longer every ten seconds, since the app starts no program at
  intervals. Cost if wrong: a system started elsewhere is seen at the next look.
- Ruling: "Open in Orchard" is offered for a run whose command works in a container, and `container list` is asked at the click alone, as the plan has it. Cost if wrong: a click that says the
  container is gone.
- Ruling: the burst's glow is Core Animation's. As SwiftUI's it took 95% of a core in the measurement, whose display was asleep, so its cost on a lit one is less and not known. It was there before
  this track; the limit is on the menu as a whole. Cost if wrong: a view of forty lines.
- Ruling: what is reserved counts 128 MiB for each holder not known to be native, as `claim` of the core does, and none for a slot that cannot be read, which counts as the whole budget already. The pane does the
  same. Cost if wrong: 128 MiB in a line of text.
- Ruling: pressure `warning` is said as "high". Cost if wrong: a word.
- Ruling: the question before stopping stands in the menu itself, since a dialog closes the menu. For a run that waits or is prepared it says that the run is recorded as refused, which is what
  happens. Cost if wrong: words.
- Ruling: the app gives `stop` 45 s, more than its own 30, and says when it does not know the outcome. Cost if wrong: fifteen seconds.
- Ruling: "Ask me" takes the key `verifyNetwork` out also when the file had it: `ask` is what applies without it, and 0.2.0 reads no value of it. For `containerService` it writes `refuse` where the file
  had the key. A file that says `ask` and is not edited stays. Cost if wrong: a key the user wrote is gone, with the same meaning.
- Ruling: open sessions are asked about only when the save is what locks them out, and one more or one less between the question and the yes is no other question. Cost if wrong: one warning too few.
- Ruling: the pane leaves the line on the Mac out once it is ten seconds old, which happens only with no run: asking again would start a process at rest. Cost if wrong: an idle pane does not say
  how many runs would fit.
- Ruling: both parts of the policy's settings edit one draft, with one question and one memory of what is typed and not added, and Save in either saves all. Cost if wrong: an edit in the other part is saved with it, and is listed when it allows more.
- Ruling: quitting asks when there are edits, with "Cancel" as the answer to Return. A word typed for a list and not added is no edit, and is not asked about. Cost if wrong: one word is typed again.
- Ruling: the leftover temporary policy is removed in `SandboxKit`, before a save, and not in the core. Cost if wrong: one that the command line leaves stays until the app saves.
- Observation: a key taken out of a draft read back as the value it had, from the policy the core had made of the opened file. "Automatic" would have shown the old number. Found by its test and mended in
  the draft.
- Observation: `CFFIXED_USER_HOME` moves the home and not the preferences, so a trial of the app needs another bundle identifier.
- Observation: the Release app was started as a copy with another identifier, a home, a data directory and a Claude configuration of its own. It started no program, wrote nothing in that configuration, showed its
  window when opened again, and ended on `SIGTERM`. Nothing was clicked: the screen was locked, and the tools had no permission for accessibility.

A security review of the track was done, and all it asked for is in. Its rulings:

- Ruling: when the plugin's step fails, a plugin that was not there before is uninstalled, and one that was gets its `secure` back and is turned off again if it was. Each is read back, and the window says first what
  there is now, then why the step failed. Cost if wrong: one more click to install it.
- Ruling: what the bundle on the disk has to be is read from the process that is open. An app signed ad hoc asks for its own build alone, so a developer quits the open one after building again. It says that
  the two are one build, and nothing of who made it: that comes with the release's certificate. Cost if wrong: Connect is refused until the app is opened again.
- Ruling: `claude`, `setup` and `stop` get a list of variables, which `docs/reference/connecting.md` names, with `HOME` from the user's account and a fixed `PATH`. What a company's network needs stays. `container` and
  `codesign` do not change by it: the first has the rule it had, the second gets none. Cost if wrong: a variable that someone needs is added to the list.
- Ruling: a configuration folder that is not an absolute path stops Connect. Cost if wrong: that user sets it right.
- Ruling: "not finished" is a preference of its own, set at the first step and taken back at the last. A step that failed counts too. Cost if wrong: an offer in the menu until the window finds everything done.
- Ruling: leaving "Never" for the container system is listed as allowing more, and "Always allow" says in the list that no question follows. Cost if wrong: one question more at a save.
- Ruling: a matcher made only of names is read both as a list and as a pattern, since which it is for Claude Code was not proven, and it is listed when either way loses a tool. One that is no valid pattern is listed when
  it holds `mcp__` or `sandbox`: Claude Code has words for such a matcher, and what it does then was not proven. Cost if wrong: a rule listed that needs no change.
- Ruling: rules of `permissions` with `*` are read the same way. Cost if wrong: as above.
- Ruling: every path that someone else chose stands on a line of its own, in quotes: the project's, the registered folder and what the link leads to. Cost if wrong: a longer window.
- Observation: Claude Code 2.1.358 gives `readFromFolder` for the plugin of a marketplace in a folder, turned on or off, and leaves it out when it does not load. An answer without it is not taken for "loads from this app".
