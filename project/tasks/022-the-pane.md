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

# Task: The pane — the queue and the last runs beside the chat

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-004](../plans/004-the-status-command-and-the-pane.md), Track 3 |

---

## Context

Track 3 of Plan-004 shows the status document in Claude Code. At the end, in a desktop and a CLI session with
the plugin enabled, `/sandbox-status` opens the pane; a run that waits behind a held slot appears under the
waiters, then under the holders within two polls, and then as the newest of the last runs.

Files owned: `hooks/pane.tsx`, `hooks/pane.test.tsx`, `hooks/register.ts`, `scripts/package-plugin.sh`, and
the lines about the pane in `README.md` and `AGENTS.md`.

Gate: `claude plugin test .`, `claude plugin validate .`, `./scripts/check.sh`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The three open facts of the mod API | S |
| 2 | P0 | The command, the drawing and the poll | M |
| 3 | P0 | The live acceptance | S |

### 1. The three open facts of the mod API — P0

**What:** the server's name, what closing raises, what a reload does.
**Change:** the answers are in the plan's Design.

### 2. The command, the drawing and the poll — P0

**What:** `hooks/pane.tsx`.
**Change:** as in the plan's Design.

### 3. The live acceptance — P0

**What:** the script below, in a CLI session and in the desktop app.

Build the plugin tree with the new binary, and give the test a data directory of its own:

1. `scripts/package-plugin.sh target/plugin`, a folder git ignores.
2. `export EXPLOSIVE_SANDBOX_DATA="$HOME/sandbox-pane-test"`, then `target/plugin/bin/explosive-sandbox setup`.
3. `claude --plugin-dir target/plugin`, in the shell that has the variable. For the desktop app, set
   `CLAUDE_CODE_PLUGIN_DIRS` to the absolute path of `target/plugin` and `EXPLOSIVE_SANDBOX_DATA`, both in the
   `env` of the user's `settings.json`, and take them out after the test.

Then, in the session:

1. `/sandbox-status`. The pane opens and says that nothing runs or waits.
2. In another shell with the same variable, hold the only slot for a minute:
   `target/plugin/bin/explosive-sandbox queue-hold --dir "$EXPLOSIVE_SANDBOX_DATA/queue" --budget-mib 4096
   --max-concurrent 1 --ceiling-mib 512 --hold-ms 60000`. Within four seconds it is under Running, as
   "(unreadable spec)": the holder has no spec.
3. Ask Claude: "use sandbox_run to run `sleep 10` with one inline file". It appears under Waiting, then under
   Running when the minute ends, then first under Last runs as `ok`.
4. Close the pane with its mark. `/sandbox-status` opens it again.

## Implementation order

- [x] P0 — the three open facts
- [x] P0 — the command, the drawing and the poll
- [x] P0 — the live acceptance: seen in a CLI session at aa7ede2, with the run sent by Claude through `sandbox_run`,
      and by the maintainer in the desktop app on 2026-12-22

## Surprises & Discoveries

- Observation: a call through `$.mcp.call` runs the user's `PreToolUse` and `PostToolUse` hooks, and one of them
  can replace the answer: with 32 KB of status the pane got text that was no document and used the command.
  So the binary is asked first: the plan's Decision Log, coordinator ruling 7.
- Observation: a hooks module may pass `$` only to functions declared at the top of a file, so the poll's
  state is the module's own and not a closure of `register`.
- Observation: the test kit cannot raise `ui.close`. The tests cover the other way out, a poll that finds no
  pane; the close event was seen to stop the poll in a live session.
- Observation: `scripts/package-plugin.sh` copies the hooks files by name. Without `pane.tsx` in it the released
  module would not load, and the container question would be lost with it.
- Ruling: every text of another run is drawn on one line of at most 60 characters without control, bidirectional
  or invisible characters, and commands are not drawn — the pane shows runs of any project — cost if wrong: a
  person reads the journal to tell two runs of one project apart.
- Ruling: a binary that does not answer within ten seconds is tried again after thirty, and the server is asked
  meanwhile — the shim downloads the release at its first run, and a new attempt every two seconds would pile up —
  cost if wrong: none while the server answers.
- Reviewed: f134959, on Opus with the security lens. No BLOCKER, four SHOULD-FIX, six NOTE, all fixed: a pane that
  opens before a surface draws it was never polled (1); a server call that never ends froze the pane (2); the
  drawing of hostile text and five behaviours had no test (3, 4); a pane opened again showed the old state (5); a
  close another plugin refuses stopped the poll (6); odd entries, inherited keys and more invisible characters
  (7, 8, 9); the README's words (10).
- Reviewed: f134959..fbadbe8, a second pass. No BLOCKER, three SHOULD-FIX, five NOTE. Fixed: the binary's rest was
  counted in reads, so a slow server stretched thirty seconds to over two minutes; the tests now pin that the binary
  is the plugin's own, its time limit and the rest; a server call that hangs is the only one there is; a pane opened
  again while a poll asks for the panes stays alive; the status view shows text of a verdict, its refusal and its
  `enforced` only as plain strings of known members.
- Deferred minor: no test covers that nothing is asked after a close, because the kit cannot raise `ui.close`; it
  was seen in a live session.
- Deferred minor: a first download cut at ten seconds may leave `.stage.*` files in the plugin's `release/`, if the
  host ends the shim with SIGKILL. Which signal it sends is not established.
