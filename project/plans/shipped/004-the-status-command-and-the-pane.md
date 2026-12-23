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

# Plan-004: The status command and the pane — the queue and the last runs, beside the chat

| Field | Value |
|---|---|
| Status | Shipped |
| Created | 2026-12-17 |
| Author | Danilo Borges |
| Depends on | [Plan-003](./003-the-run-state-format.md) |

---

## Summary

Plan-003 puts the sandbox's state on disk with a published format: who holds a slot, who waits, and a
journal line for every run that ended, each run named by a `ref:` identifier. Nothing shows it yet. This
plan adds one read-only status document built from that state, two ways to get it — an
`explosive-sandbox status` command and a `sandbox_status` MCP tool — and a pane in the plugin's Claude
Code mod that keeps the queue and the last runs beside the chat while it is open. The command is also
what the macOS app of Plan-005 reads until its own library binding exists.

## Goals

1. `explosive-sandbox status` prints one JSON document: the memory budget and slots, every run holding
   a slot, every run waiting, and the most recent journal entries, newest first.
2. The MCP server answers `sandbox_status` with the same document, so Claude can see the queue before it
   sends a run; the call never waits on a run in progress.
3. `explosive-sandbox schema status` prints the document's JSON Schema, generated from the Rust type, and
   a committed fixture validates against it.
4. In a Claude Code session with the plugin enabled, one command opens a pane that shows the holders,
   the waiters and the last runs, and refreshes while it stays open; closing it stops the refresh.

## Scope

### In scope

- The `Status` type, its schema document and its fixture.
- The `status` subcommand and the `sandbox_status` tool.
- The pane in the hooks module under `hooks/`, its command, its refresh, and its tests.
- Correcting the `sandbox_run` tool description, which lists verdict kinds the verdict does not have.

### Out of scope

- The state itself — the queue entry, the journal and the run identifier are Plan-003's.
- The macOS app and its menu-bar view, which are Plan-005.
- Opening the pane on its own when a run starts. A pane the user did not ask for is placed only in a
  terminal at least 144 columns wide, so the pane opens on the user's command; opening it unasked is a
  later decision.
- Acting on the queue from the pane — cancelling a run, raising a ceiling. The pane only shows.
- An MCP resource the server pushes updates through. The server's crate can push resource updates, but
  neither the mod API nor Claude Code's documentation consumes them, so the pane polls.

## Design

### The status document

The document is a view over Plan-003's state, computed when asked and never stored:

```json
{ "formatVersion": 1, "takenAt": "2026-12-17T10:00:02Z",
  "budget": { "memoryBudgetMiB": 4096, "maxConcurrent": 1, "heldMiB": 512 },
  "holders": [ { "project": "my-project", "elapsedMs": 22000,
                 "envelope": { "id": "ref:folder:my-project;state=none;by=ref:pkg:cargo/explosive-sandbox@0.2.0;when=2026-12-17T09:59:40Z",
                               "data": { "entry": "mcp", "backend": "apple-container", "ceilingMiB": 512, "…": "…" } } } ],
  "waiters": [],
  "recent": [ { "project": "my-project", "elapsedMs": 4100,
                "envelope": { "id": "…", "data": { "verdict": { "verdict": "oom", "…": "…" }, "…": "…" } },
                "omitted": { "stdoutBytes": 8192, "stderrBytes": 96, "changedFiles": 1, "changedFilesBytes": 640 } } ] }
```

`status::read(data_dir, recent)` in a new `src/status.rs` builds it from `queue::snapshot` and
`journal::recent`, both from Plan-003, and from the policy's `queue.memoryBudgetMiB` and
`queue.maxConcurrent` (`src/policy.rs`, lines 72-81). Each entry is the envelope Plan-003
stores, with `project` and `elapsedMs` beside it, and two things taken out. The text a run produced is
left out of `recent`: `stdout`, `stderr` and `changedFiles` are empty, as `--secure` leaves them, and
`omitted` beside the envelope gives their sizes in the same shape. An entry the journal itself stored
without text has no `omitted` beside the envelope, only the one in its `data`, so the two cases stay
apart. What is left of the caller's text — the command, a refusal's reason — is cut
to 1024 bytes a string and 32 items a list, and further until the entry's `data` fits 8 KiB, and text in a verdict member this version does not know is removed,
since it could be output; `clipped` says that either happened. A slot that is held but cannot be read is an
entry with no envelope, and counts as the whole budget in `heldMiB`. `project` and `elapsedMs` are derived: `project` is the
envelope identifier's locator and `elapsedMs` is `takenAt` minus its `when=`, read through the `ref-id`
crate. They exist because the mod cannot parse a `ref:` the
way the binary does: a hooks module imports only files inside the plugin by relative path and the
`claude-code` module, so the scheme's published TypeScript package is out of its reach, and a second
parser written into the mod is the thing Plan-003 refuses. The document is a view, so a derived field
here copies nothing that is stored. `recent` defaults to 20 entries.

`Status` derives `Serialize` and `JsonSchema` like the verdict, and `schema status` joins the documents
`explosive-sandbox schema` prints (`enum Document` and `schema_of`, `src/main.rs`, lines 97-114).

### The command and the tool

`explosive-sandbox status [--recent N]` prints the document as one JSON line, as `run` and `validate`
print theirs; the CLI has no `--json` flag because every command it has already prints JSON
(`src/main.rs`, lines 262-307). A queue that cannot be read — a data directory that fails its privacy
check, a queue directory with the wrong owner — prints a refusal object naming the reason, and exit code
2. `validate` exits 1; 2 is also what a usage error gives, with nothing on standard output, so a caller reads
the output before the code.

`sandbox_status` is a tool in `#[tool_router] impl Sandbox` (`src/mcp.rs`, lines 65-129) with one
optional parameter, `recent`. A tool with no required input is declared without `Parameters<>` and gets
an empty input schema from the crate's macro; a single optional field keeps one `Parameters<StatusArgs>`.
The read runs in `spawn_blocking` like the other tools (lines 51-57), so it never waits on the
`sandbox_run` calls in flight, and it is not counted against their cap of four (line 20). One read runs at a
time, and a call that gets no answer in five seconds is refused, because the queue's lock is waited for with
no limit. `recent` is 20 by default and 100 at most, for the command and the tool.

The same file's `sandbox_run` description names kinds `exit_zero` and `signal` (line 77), which the
verdict does not have (`src/verdict.rs`, lines 13-29); the description is corrected to the actual
kinds while the file is open.

### The pane

```mermaid
flowchart TD
    C["User runs the pane command"] --> O["$.ui.open: pane opens"]
    O --> T["$.clock.every: start polling"]
    T --> F{"Fetch the status"}
    F -- "$.process.run: the binary's status command" --> D["Keep the document in a module variable"]
    F -- "the call fails" --> P["$.mcp.call sandbox_status"]
    P --> D
    D --> I["$.ui.invalidate ui.render"]
    I --> R["ui.render draws holders, waiters, recent"]
    R --> T
    X["Pane closed"] --> S["Stop the timer"]
```

The hooks module `hooks/register.ts` already uses the API this needs: `$.process.run`, `$.ui.ask` and
`$.ui.toast`, and a wrapper on `tool.call` for `sandbox_run` (lines 17-58).

The pane lives in `hooks/pane.tsx`, which `hooks/register.ts` registers. It is made of:

- **A command**, `/sandbox-status`, registered with `$.command.register`, whose `command.run` handler calls
  `$.ui.open({ id: 'sandbox-status', title: 'Sandbox', … })`.
- **A render hook**, `on('ui.render', { component: 'Pane' }, …)`, which checks the request's id and
  draws from the last document with the components `$.ui.resolve(e)` hands it — a header with the
  budget, one row per holder (project, elapsed time, backend, ceiling), one per waiter, and the recent
  runs with their verdict. Rows the pane cannot fit scroll with it.
- **A poll** with `$.clock.every`, every two seconds while the pane is open. It runs the
  `status` command of the plugin's own binary with `$.process.run`, at most ten seconds, and never two reads
  at once. If the binary does not answer, it asks the plugin's server through `$.mcp.call`, and the binary
  again thirty seconds later. Both read the same data directory since Plan-003 made it one. A new document replaces the old and calls `$.ui.invalidate('ui.render')`.

Probed in a live session of Claude Code 2.1.354: `$.mcp.call` takes `plugin:explosive-sandbox:explosive-sandbox`
and asks no permission; closing the pane raises `ui.close`, where the module stops its timer; a module reload
stops the timer and leaves the pane open, so `session.start`, which runs again, starts it when the pane is there.

## Tracks

Track 1 is the contract. Track 2 consumes it, and Track 3 consumes the tool Track 2 adds.

- [x] **Track 1 — The status document.** (dossier (closed dossier — `git show 0d82bf72a859691d33d37b75da2786b7e0edb561:project/tasks/020-the-status-document.md`)) Adds `src/status.rs` with `Status` and `status::read`, the
      `status` document to `explosive-sandbox schema`, and `tests/fixtures/run-state/status.json`. At
      the end, the fixture validates against the printed schema in the round-trip test, and `read` over
      a data directory holding one `queue-hold` slot and two journal lines returns one holder whose
      `project` and `elapsedMs` agree with its envelope's `id`, no waiter, and both lines newest first.
- [x] **Track 2 — The command and the tool.** (dossier (closed dossier — `git show 0d82bf72a859691d33d37b75da2786b7e0edb561:project/tasks/021-the-status-command-and-tool.md`))
      Adds the `status` subcommand and the `sandbox_status` tool; Plan-003 corrected the `sandbox_run`
      description. At the end, `explosive-sandbox status` prints a
      document that validates; `sandbox_status` answers while four `sandbox_run` calls are in flight,
      checked by an integration test beside `tests/mcp_bounds.rs`; and a data directory with a
      group-writable root gives a refusal and exit code 2.
- [x] **Track 3 — The pane.** (dossier (closed dossier — `git show 0d82bf72a859691d33d37b75da2786b7e0edb561:project/tasks/022-the-pane.md`)) Probes the three open facts in a live session and records them in the
      track's dossier, then adds the command, the render hook and the poll to `hooks/register.ts`, with
      tests in `hooks/pane.test.tsx` that stub both channels. At the end, in a
      desktop and a CLI session with the plugin enabled, the command opens the pane; a `sandbox_run` that
      waits behind a held slot appears under the waiters and then under the holders within two polls of
      each change, and as the newest recent run after it ends. `claude plugin test .` passes.
- [x] **Track 4 — The pane as an app draws it.** (dossier (closed dossier — `git show 0d82bf72a859691d33d37b75da2786b7e0edb561:project/tasks/023-the-pane-as-an-app-draws-it.md`)) Outside
      the terminal the pane shows what runs now first and large, with the burst of the icon, then the slots, the
      waiters and one line for each run that ended; a run in a container opens in Orchard where Orchard is
      installed. The document, the binary and the terminal's drawing do not change. The maintainer
      approved it in the desktop app on 2026-12-22, and `claude plugin test .` covers both drawings.
- [x] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file
      itself is kept. Stays unchecked until the plan is actually closed; a track list that is otherwise
      complete but has this box open is not finished.

## Success criteria

- `cargo test` passes, and `cargo test --features integration` passes on a machine with the container
  system running and `alpine` pulled.
- `explosive-sandbox schema status` prints a JSON Schema, and `tests/fixtures/run-state/status.json`
  validates against it.
- With `explosive-sandbox queue-hold` holding the only slot, `explosive-sandbox status` prints one holder
  whose envelope's `id` carries `by=ref:pkg:cargo/explosive-sandbox@`, and its `elapsedMs` grows between two calls.
- `claude plugin test .` passes, and in a live session the pane shows a waiting run move to the holders
  and then to the recent runs.
- `./scripts/check.sh; echo $?` prints `0`.

---

## Decision Log

- Decision: the state is read through one document and two channels — the `status` command and the
  `sandbox_status` MCP tool — and the pane uses the tool, falling back to the command.
  Rationale: the maintainer chose both channels on 2026-12-17: the command serves the pane and, later,
  the macOS app; the tool lets Claude see the queue before it sends a run. One document behind both keeps
  a single schema.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the command is `explosive-sandbox status`, printing JSON with no `--json` flag.
  Rationale: every command the CLI has prints one JSON line already; a flag that selects the only
  format would be noise.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the status document carries `project` and `elapsedMs` derived from each envelope's `id` by the binary.
  Rationale: a hooks module can import only the plugin's own files and `claude-code`, so it cannot use
  the scheme's package, and Plan-003 refuses a second parser of the identifier. The document is a view
  computed per call, so the derived fields duplicate nothing stored.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the pane polls every two seconds while open; it does not subscribe.
  Rationale: the mod API offers timers and `$.mcp.call` but no MCP resource reading or subscription, and
  Claude Code's documentation describes none, so a server push would reach nothing.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the plan is run with `/orchestration:run-plan`, and its pre-flight reads this entry. Track 1
  is `main loop`, because it fixes the document the pane and the app read. Track 2 is `implementer`,
  depends on Track 1. Track 3 is `main loop`, depends on Track 2: its first act is probing the mod API in
  a live session, and what it finds decides how the pane is written.
  Rationale: the maintainer chose to drive the plan with that skill and left the split to this analysis.
  Track 2 is one change in one subsystem whose acceptance is the gate; the pane repeats Plan-002's
  situation, where the module's behaviour had to be observed before it could be specified.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the status document leaves out the text a run produced and gives its sizes; the journal keeps it.
  Rationale: `outputBytes` is 1 MiB by default and 8 MiB at most, times 20 entries, read every two seconds;
  and `sandbox_status` would put the untrusted output of one project's runs into the Claude session of
  another. An option that asks for the text is a possible later addition.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: `journal::recent` returns each entry's `data` as raw JSON, and the status document passes it on, so
  an unknown verdict never drops its line. Coordinator ruling, revertible by the maintainer.
  Rationale: two versions of the binary can share one data directory.
  Date / Author: 2026-12-22 / the coordinating session

- Decision: this plan starts from Plan-003's branch and merges to main after it; Track 2 waits until Plan-003's
  Tracks 4 and 5 are on that branch. Coordinator ruling, revertible by the maintainer.
  Rationale: those tracks still change the files Track 2 edits.
  Date / Author: 2026-12-22 / the coordinating session

- Decision: the pane runs the plugin's binary first and asks the `sandbox_status` tool when the binary does not
  answer. This replaces the order the first entry chose. Coordinator ruling 7, revertible by the maintainer.
  Rationale: the tool was chosen to start no process and ask no permission. Measured in a live session of Claude
  Code 2.1.354, each call also runs the person's `PreToolUse` and `PostToolUse` hooks: about 100 ms and at least
  one process a tick where such hooks exist, and one of them replaced a 32 KB answer with text that was no
  document. The binary run directly passes no hook and took about 56 ms in a debug build. It is the file the MCP
  server is started from, with the same environment, so both read one data directory.
  Date / Author: 2026-12-22 / the coordinating session

- Decision: outside the terminal the pane has a drawing of its own, with the current run in evidence, the slots
  below its box, and a button that opens the run in Orchard. The app of Plan-005 takes a place beside that button
  when it exists.
  Rationale: the maintainer saw the first pane in the desktop app, found it the same as the terminal's, and chose
  this layout among three. The coordinating session set the limits, revertible by the maintainer: the same data, no
  text of a run in anything that is parsed, no control that acts on a run.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: the waiters are ordered by how long they have waited and have no position.
  Rationale: the queue has no order. Each waiting run tries again after a pause, and the first to try when a slot
  opens gets it, so a position would be a promise the queue does not keep.
  Date / Author: 2026-12-22 / the running session, revertible by the maintainer

## Outcomes & Retrospective

Against the goals:

1. **`explosive-sandbox status` prints one document** — met. What a run printed and changed is left out and its
   sizes are given, by the maintainer's decision, and an entry is cut to 8 KiB. The goal had not foreseen either:
   whole journal entries read every two seconds would have carried megabytes, and one project's untrusted output
   into the Claude session of another.
2. **`sandbox_status` answers with the same document and never waits on a run** — met: an integration test gets the
   answer with four runs in flight. It can wait for the queue's lock, so it is refused after five seconds.
3. **The schema is printed and a fixture validates** — met. `data` is raw JSON in it, so an entry of a later
   version still validates.
4. **One command opens the pane, it refreshes, and closing it stops the refresh** — met in the terminal: seen in
   Claude Code 2.1.354, and by the maintainer on 2026-12-22, with a run that waited, ran and ended, and one ended
   from outside as `interrupted`, and the same day in the desktop app.

Against the success criteria:

- `cargo test`, `claude plugin test .` and `./scripts/check.sh` pass. Of the integration suite every target passes
  except `tests/container_service.rs`, which was not run here because it stops every container of the machine. It
  has to be run on what is released.
- At the closure, two full integration runs failed one disk test each: a run under a soft 128 MiB ceiling took 978
  and 653 MiB of the disk before it was stopped, against the 640 the tests allow. The verdict was `disk_limit` both
  times. Alone the tests pass. Plan-003 has the same failure on record and nothing here touches that code. In the
  run of 978 MiB the sandbox itself had counted 922, so it was the run that wrote them: with the tests in parallel
  the host looks at the disk late. A soft ceiling allows it, and `hard` is the one that does not.
- One full integration run failed `a_project_on_another_volume_is_refused_not_copied`: `hdiutil` did not create the
  test's disk image. The test then passed three times alone and in the next full run. Plan-003 had recorded the same command
  failing now and then in tests; why it does was not found.
- `queue-hold` with `status` was run as the criterion says. The holder is named `unreadable-spec`, since that
  command has no spec.

What turned out different:

- The pane reads the binary first and the MCP tool second, the reverse of the first decision, because a call from
  a mod also runs the person's tool hooks and one of them replaced the answer.
- A commit of Track 2 went in with `tests/refusals.rs` failing: it still expected two tools. The output was filtered
  and the commit did not depend on the exit code. It was corrected before Track 3 ended.
- Two adversarial reviews of the pane and two of the document and its channels found no blocker. The second pass
  found that the pause counted reads and not time, which the tests of the first had not caught.

- The pane was planned as one drawing for every surface. In the desktop app it looked like the terminal, and the
  maintainer asked for more: Track 4 gave the apps a drawing of their own, chosen by the maintainer among three and
  approved in the desktop app on 2026-12-22. It needed nothing new in the document.
- The drawing of Track 4 had a review of its own, with no blocker. It found the terminal's drawing unchanged, and two
  gaps in the tests: the burst, and the button of each of several runs. Both have tests now.

Carried to [Plan-005](../005-the-app-and-the-store-spike.md), by the maintainer's decision, to be built with the app:
how much time a run has left, what a run printed, stopping a run, a notice when a long run ends or fails, and its
memory while it works. The app's own button goes beside "Open in Orchard".

Before the release: run `tests/container_service.rs` on what is released.

What stays open, none of it blocking:

- No test covers the `ui.close` event, which the test kit cannot raise; it was seen to work in a live session.
- A first download of the release that the pane cuts at ten seconds may leave files under the plugin's `release/`.
- Text that a later version adds beside the verdict, in `data` itself, is shown, cut to size.
- The document has no limit on the number of waiters. Only processes of the same user can add them.
- For a moment after a run takes its slot its container does not exist, and Orchard may show another one.
- A native run that waits for the lock of native runs shows that wait as running time.

Demotion check: nothing in `AGENTS.md` or the rules became unnecessary.

---

## Open questions

- Whether the pane should open on its own at the first `sandbox_run` of a session in a wide enough
  terminal. Left out of this plan, and not tried.

## Related

- [Plan-002](./002-milestone-2.md) — the hooks module this pane joins.
- [Plan-003](./003-the-run-state-format.md) — the queue entry, the journal and the run identifier.

- Task dossiers closed and removed per the task lifecycle (`Planned → In Progress → Done → file removed, git history is the archive`):
  - `git show 0d82bf72a859691d33d37b75da2786b7e0edb561:project/tasks/020-the-status-document.md`
  - `git show 0d82bf72a859691d33d37b75da2786b7e0edb561:project/tasks/021-the-status-command-and-tool.md`
  - `git show 0d82bf72a859691d33d37b75da2786b7e0edb561:project/tasks/022-the-pane.md`
  - `git show 0d82bf72a859691d33d37b75da2786b7e0edb561:project/tasks/023-the-pane-as-an-app-draws-it.md`
