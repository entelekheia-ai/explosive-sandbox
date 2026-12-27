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
| Status | In Progress |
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

- [ ] P0 — items 1 to 5
- [ ] P0 — items 6 to 8
- [ ] P1 — item 9
- [ ] P0 — item 10

## Surprises & Discoveries

- *(none yet)*
