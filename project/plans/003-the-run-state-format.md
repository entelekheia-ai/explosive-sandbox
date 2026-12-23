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

# Plan-003: The run-state format — who runs, who waits, what ran

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-10 |
| Author | Danilo Borges |
| Depends on | [Plan-002](./shipped/002-milestone-2.md) |

---

## Summary

The sandbox is about to get surfaces that show its state: a Claude Code mod and a command that read the
queue (the next plan), and a macOS app that carries the plugin instead of the other way round (the plan
after it). Today there is nothing for them to read. The queue is one lock file per slot holding a
number, a run that waits leaves no trace, and a run that ends leaves nothing behind but the verdict its
caller already received. The CLI and the plugin's MCP server — the same binary — keep two separate data
directories, so even the slots they hold are two queues. This plan defines the state as files with a
published format: every run gets a `ref:` identifier before it waits, the queue records who holds each
slot and who is waiting, a journal records every run that ended, and the CLI and the MCP server share
one data directory. It ships the format, its schema and its fixtures, and nothing that displays them, so
the surfaces after it can be built in parallel against a contract that already holds.

## Goals

1. Every run, from the moment its spec has been read, has one identifier in the `ref:` scheme, minted,
   built and checked only through the `ref-id` crate, and the same identifier appears in the queue and
   the journal.
2. While a run holds a slot, its slot file describes it (identifier, pid, start time, backend, memory
   ceiling, entry point); while a run waits, a file under `queue/waiting/` describes it; and a reader can
   tell a held slot from a stale one without disturbing admission.
3. Every run that reaches a verdict — including refusals that never enter `src/run.rs` — appends one line
   to `journal/runs.jsonl`, and the journal keeps at most two files.
4. `explosive-sandbox schema` prints the schema of the queue entry and of the journal entry, generated
   from the Rust types, and committed fixtures validate against both.
5. The CLI and the plugin's MCP server use one data directory,
   `~/Library/Application Support/explosive-sandbox`, and therefore one queue and one journal.

## Scope

### In scope

- The run identifier: its `ref:` form, minted at the entry point, threaded through the run.
- The queue entry format, written into each held slot and into `queue/waiting/<id>.json`, and the
  library function that reads a consistent snapshot of the queue.
- The journal entry format, the append at both entry points, the rotation, and the library function that
  reads the most recent entries.
- Two new documents for `explosive-sandbox schema`, and fixtures under `tests/fixtures/run-state/`.
- Removing the plugin's own data directory, with a one-time adoption of its `policy.json` by `setup`.

### Out of scope

- Any command, MCP tool or mod pane that shows this state. A `queue` command, a `sandbox_queue` tool
  and the mod's pane are the next plan, Plan-004, which reads the library functions this plan adds.
- The macOS app and the Rust library bridged to Swift. They are Plan-005. Nothing here assumes the app's sandbox; the format is plain files
  under the data directory so any reader can consume it.
- A daemon. The queue stays lock files with no process owning them.
- Windows and Linux backends.

## Design

### The run identifier

A run's identifier today is `r<pid>-<nanos hex>-<counter>`, minted by `run_id()` in `src/run.rs`
(lines 137-148) only after the run holds a slot (line 285). A waiting run therefore has no name, and a
refusal before the queue has none either. This plan moves the minting to the two entry points — the
CLI's `run` dispatch in `src/main.rs` (lines 291-302) and `sandbox_run` in `src/mcp.rs`
(lines 84-105) — into a `RunContext { id, entry }` that `run_text` receives, minted as soon as the
spec has been read and before it is validated or queued. `entry` is `cli` or `mcp`.

The identifier is a `ref:` identifier: a published scheme that names anything a format declared, with
its grammar, its qualifiers and its conformance vectors shipped as data. The binary builds, parses and
compares it only through the `ref-id` crate — `name`, `build`, `parse`, `relate` and `same_identifier` —
never by formatting or splitting the string by hand. The crate comes from crates.io, at 0.8.0
or a later 0.8, the first version that exports `name`:

```toml
ref-id = "0.8"
```

Under that scheme a run is a reading, not a declared thing of its own: the sandbox reads a project under
given conditions. The identifier therefore names what was read, and the conditions of the reading go
into the scheme's own qualifiers — the ones it defines to tell two readings of one thing apart:

```text
ref:folder:my-project;by=ref:pkg:cargo/explosive-sandbox@0.2.0;when=2026-12-10T14:03:11.123456789Z
    └─ what was read: the project, by the name it declares
                      └─ by: the instrument, a bare pointer to this binary and its version
                                                              └─ when: the moment the run was handed over
```

- **The locator is the name the project declares**, not where its directory sits, so every clone and
  every worktree of one project get the same locator and no machine path enters the identifier. The
  `ref-id` crate exports `name()`, a pure function with no IO and no precedence of its
  own: the caller declares the facts it collected — a package (ecosystem, name, version, whether it is
  published), a folder name and its `origin`, a subpath — and says which one to use; `name` returns the
  type, the locator and the `origin=` qualifier in the shape `build` takes, with stable observation codes
  (`package-unpublished`, `package-declared`, `folder-without-origin`), or a refusal. The binary collects
  the facts itself, offline — the project's root manifest and its git configuration — hands them over already in the scheme's form, adds `by=` and
  `when=` to the parts `name` returned, and calls `build`; it never passes `name`'s result to
  `build` untouched, and it holds no copy of the scheme's minting rule. Which fact the binary chooses to
  use, which manifests it reads, and whether the observations travel with the run are in the
  Decision Log. The binary has no use for the crate's `describe`, which reads an identifier
  back into facts.
- **The binary normalises what it collects**, because `name()` never does: it refuses, as `out-of-format`,
  an ecosystem that is not lowercase, a separator left raw in a package's name or version, a `.` or `..`
  segment in a subpath, and an origin outside `https://host/path`. So the SSH form of a remote is
  rewritten, the `.git` suffix, port and trailing slash are dropped, and the whole is lowercased. A user
  name and password in the remote's user-info (`https://user:token@host/…`) are dropped before anything
  else: they reach neither the identifier nor the journal. A token written in the remote's path cannot be
  told from the path, and stays. An origin, name or subpath over 1024 bytes is treated as absent, so an
  identifier never passes 4096. The project's files are untrusted, so both are read as data, with no
  include followed and no `git` run. A `.git` file is believed only when it points to a place the
  repository itself made: its `worktrees/<name>`, which names that file back, or a submodule's directory
  under the `modules` of the checkout above, whose `core.worktree` is this checkout.
- **`by=` is the instrument**, a nested identifier that is a bare pointer:
  `ref:pkg:cargo/explosive-sandbox@<version>`. A run of another version is another instrument.
- **`when=` is the start**, RFC 3339 in UTC to the nanosecond, the form the scheme fixes. The system
  clock here advances in microseconds, and consecutive reads repeat a value (measured 2026-12-17), so
  `RunContext` keeps `when=` strictly increasing within a process; two processes minting for one project
  in the same microsecond remain possible, and the journal keeps both lines, told apart by their pid.
  It is the run's only wall-clock start: the verdict carries only durations (`durationMs`, `queuedMs`),
  and no entry repeats the time in a field of its own.
- **What the run found is not in the name.** The verdict, its kind, the peak memory, the pid, the
  backend and the entry point are attributes; they are fields of the queue entry and the journal line
  beside the identifier.
- **A run with no project name** is `ref:folder:<case>`, and `data.unnamed` holds the case (see the
  Decision Log).
- **`state=none` is declared.** The scheme's `state=` freezes the content that was read, and this plan
  does not yet know it: the identifier says so with the declared level `none`, which differs from saying
  nothing. Hashing the files that ran, and replacing `none` with that hash, is
  [Plan-006](./006-run-provenance.md).

### The envelope

Every record this plan writes — a queue entry, a waiting file, a journal line — is an envelope in the
scheme's own sense: `{ "id": …, "sets": …, "data": … }`, where `id` is the run's `ref:` identifier,
`sets` holds the members of any qualifier whose value is a digest (none yet, so it is absent), and
`data` is ours and opaque to the scheme. The `ref:` is the identifier a run is shared by, outside this
repository; inside it, `data.localName` carries `RunContext::local_name`, the name the stage directory,
the container and the waiting file use. Before a record is written, `ref_id::validate_envelope` checks
it, so a record the scheme would refuse at ingestion is never stored. Read whole, a journal envelope is
a weak certificate of the run — this project, read by this binary at this moment, under these limits,
gave this verdict — weak because nothing signs it yet.

That form parses with status `ok`, and two runs of one project that differ only in `when` are not the
same identifier. Checked on 2026-12-17 against the scheme's TypeScript implementation; the form the
maintainer first proposed, with `when=` and `over=` after the `#`, is refused there (`malformed`, part
`when`), because after the `#` only the registered refinements `lines`, `item` and `para` are admitted
and the condition keys belong before it.

The stage directory, the container name and the waiting file need a name a filesystem and the
`container` CLI accept, and a `ref:` string is not one. One function, `RunContext::local_name`, makes it:
`r<pid>-<counter>-<when in compact form>`, for example `r4242-0-20261210T140311123456789Z`. The pid in
front is what `owner_alive` (lines 156-168 of `src/run.rs`) reads to tell a live owner from a dead one;
nothing else parses the local name.

A reader parses the envelope and takes from `data` only the fields it needs, because two versions of the
binary can share one data directory: a new field or a new enum value does not raise `formatVersion`, and
an entry that has one is still read. The printed schemas are open for the same reason.

### The queue entry

`src/queue.rs` admits a run under the mutex `queue/queue.lock` by `try_lock` on `slot-0 … slot-N`, and
writes into the slot only the ceiling in MiB as text (lines 218-220). The slot file outlives the lock:
after release it still holds the last ceiling, so only a failed `try_lock` proves a slot is held. A
waiting run polls with backoff and holds nothing between attempts (lines 173-191).

The slot file becomes one envelope, the queue entry:

```json
{ "id": "ref:folder:my-project;state=none;by=ref:pkg:cargo/explosive-sandbox@0.2.0;when=2026-12-10T14:03:11.123456789Z",
  "data": { "formatVersion": 1, "localName": "r4242-0-20261210T140311123456789Z", "pid": 4242,
            "entry": "mcp", "backend": "apple-container", "ceilingMiB": 512,
            "heldSince": "2026-12-10T14:03:12Z" } }
```

Admission reads `data.ceilingMiB` from it; a held slot whose content does not parse still counts as the whole
budget, as today. A waiting run writes the same object, without `heldSince`, to
`queue/waiting/<local name>.json` before its first attempt, by writing a temporary file and renaming it,
and removes it when it gets a slot, times out or is cancelled. A waiter that dies leaves its file; the
next admission removes any waiting file whose `pid` is no longer alive.

The file is a description; the lock is the truth. `queue::snapshot(dir)` takes the mutex, `try_lock`s
each slot and releases it at once, and returns the holders (slots whose lock failed, with their parsed
entry) and the waiters (waiting files whose pid is alive). Holding the mutex is what keeps the reader from
admitting itself into a slot between an admission's check and its write.

```mermaid
flowchart TD
    E[Entry point: CLI run or sandbox_run] --> M[Mint RunContext: ref with when, entry]
    M --> V{Validates?}
    V -- no --> R[Verdict refused]
    V -- yes --> W[Write queue/waiting/id.json]
    W --> A{Slot fits the budget?}
    A -- not yet --> P[Back off and retry] --> A
    A -- timed out or cancelled --> D[Remove waiting file] --> R
    A -- yes --> S[Remove waiting file; write queue entry into slot]
    S --> X[Stage, run, verdict] --> U[Release slot lock]
    U --> J[Append journal line]
    R --> J
```

### The journal

Nothing in the data directory records a run after it ends. Today's layout is `policy.json`,
`launchers/`, `work/native/`, `work/container/` and `queue/`, all mode 0700 (`src/data.rs`, lines 82-102).
The journal lives at `journal/runs.jsonl` — mode 0700 directory, mode 0600 file, outside `work/` for the
same reason the queue is: a native workload can write under `work/`.

Each line is one journal entry, an envelope whose `id` is the run's identifier (its `when=` is the
start) and whose `data` holds `formatVersion`, `localName`, `entry`, `endedAt`, `backend` (absent when
the refusal came before a backend was chosen), the spec's full `argv`, its project path, the limits
requested, and the complete verdict, `enforced` included. The append happens at
the two entry points, after the verdict exists, because `src/run.rs` has no single return and two
refusals never reach it: the MCP pending-call cap (`src/mcp.rs`, lines 85-91) and the CLI's spec read
(`src/main.rs`, lines 292-301). A `journal::record` function owns the write: it opens the file with
`O_APPEND | O_NOFOLLOW`, takes an exclusive lock on `journal/journal.lock`, writes the line with one
`write`, and rotates first when the file already holds 1000 lines or the new line would take it past
64 MiB — `runs.jsonl` becomes `runs.1.jsonl`, replacing the previous one. A journal that cannot be written does not change the verdict the caller receives; the
failure goes to stderr.

With `secure: true` in the run spec, which is also how an MCP client asks for one run, or with `--secure`,
on `run` or on `mcp` for every run that server takes, or with the plugin's `secure` setting, which reaches
the binary as `EXPLOSIVE_SANDBOX_PLUGIN_SECURE`, or with the variable `EXPLOSIVE_SANDBOX_SECURE`, the journal line keeps no text the
caller or the workload wrote: `data.omitted` holds the sizes in bytes of `stdout`, `stderr` and the
changed files' contents and the number of changed files; `argv` is absent, the verdict's `stdout`,
`stderr` and `changedFiles` are empty, and a refusal keeps its `key` and loses its reason. The verdict the
caller receives is always complete. There is no redaction in between.

`journal::recent(dir, n)` returns the newest `n` entries across both files, skipping a line that does
not parse instead of failing.

### One data directory

The data directory resolves in one place, `data::data_dir`: `--data`, else `EXPLOSIVE_SANDBOX_DATA`,
else `~/Library/Application Support/explosive-sandbox` (`src/data.rs`, lines 16-52). The plugin sets
`EXPLOSIVE_SANDBOX_DATA` to `${CLAUDE_PLUGIN_DATA}` for its MCP server (`.claude-plugin/plugin.json`,
line 22), and its `/setup` command passes `--data "${CLAUDE_PLUGIN_DATA}"` (`commands/setup.md`,
line 14), so the CLI and the server each have a queue. The plugin drops both, and the default directory
becomes the only one; it survives plugin updates, which was the reason for the plugin's own. To keep the
policy a user already edited, `setup` takes `--adopt-policy-from <dir>`: if that directory has a
`policy.json` and the data directory has none, it copies it once, says so, and goes on; it never reads
from that directory again. The plugin's `/setup` passes its old directory there. This is a source to
copy from, not a second resolver, and it gets the guards the resolver has: a relative path is refused,
and the source `policy.json` is opened with `O_NOFOLLOW` and copied only if it is owned by the effective
user and writable by nobody else — the check `data::check_private` applies to the data directory's own
`policy.json`. A policy planted where the flag points is never read.

The launchers are signed at `setup` into the data directory's `launchers/`, with entitlements that
carry that directory's paths, so the ones signed under the plugin's directory do not move. After the
plugin update that ships Track 4, every run through the plugin is refused until `/setup` runs once more,
unless the shared directory was already set up for the CLI: it has no policy yet, and a `macos-native` run
needs the launchers too. The plugin's files and a release that knows `--adopt-policy-from` ship together,
because the shim runs the release of its own `VERSION`. The release notes say to run `/setup` again.

## Tracks

Track 1 is the contract and lands first. Tracks 2 and 3 touch disjoint files and run in parallel once it
has landed; Track 4 follows Track 3, with which it shares `src/main.rs`.

- [x] **Track 1 — The contract.** (dossier (closed dossier — `git show d05dd82b34eb365dd24fcb7297f93be1fc56312a:project/tasks/014-the-run-state-contract.md`)) Adds the `ref-id` dependency and `RunContext`, which builds the
      identifier through `ref_id::build` — project name, `by=`, `when=` — and derives `local_name`; it is minted
      in `src/main.rs` and `src/mcp.rs` and threaded into `src/run.rs` in place of `run_id()`, and the
      hidden `queue-hold` subcommand (`src/main.rs`, lines 76-94 and 326-347), which calls the queue
      directly, mints one too. Adds the types `QueueEntry` and `JournalEntry`, the two documents
      `queue-entry` and `journal-entry` to `explosive-sandbox schema`, and fixtures under
      `tests/fixtures/run-state/` — a held slot, a waiter, and a journal line for each verdict kind,
      refusals before and after the queue included. At the end, the fixtures validate against the printed
      schemas in a round-trip test, every fixture is an envelope `validate_envelope` admits, and the
      stage directory of a real run is its `data.localName`.
- [x] **Track 2 — The queue entry.** (dossier (closed dossier — `git show d05dd82b34eb365dd24fcb7297f93be1fc56312a:project/tasks/015-the-queue-entry.md`)) Changes `src/queue.rs` to write and read the queue entry, adds the
      waiting files and their sweep, and adds `queue::snapshot`. At the end, the hidden `queue-hold`
      subcommand holding a slot leaves a parsing entry in `slot-0`; a second process waiting for it has
      a file under `queue/waiting/` that disappears when it is admitted, times out or is cancelled;
      `snapshot` taken during that wait returns one holder and one waiter; and a killed holder shows as no
      holder. The existing tests in `src/queue.rs` and `tests/queue.rs` keep passing.
- [x] **Track 3 — The journal.** Adds `src/journal.rs` with `record`, the rotation and `recent`, and the
      calls at both entry points. At the end, a CLI run, an MCP run, a run refused for an invalid spec
      and a run refused by the pending-call cap each add one line that validates against the schema; two
      processes appending at once interleave whole lines; the 1001st line rotates the file, and so does the
      line that would take it past 64 MiB; a `--secure` run whose command, output, changed file and refusal
      carry a marker leaves no marker in the journal; and an
      unwritable journal leaves the verdict unchanged. Every test that asserts a journaled verdict also
      asserts its `enforced`. The source-of-truth table in `AGENTS.md` gains the journal's row, pointing
      at `src/journal.rs`. A security review on the strongest model reads it before it merges, because it
      writes the command line to disk.
- [x] **Track 4 — One data directory.** (dossier (closed dossier — `git show d05dd82b34eb365dd24fcb7297f93be1fc56312a:project/tasks/017-one-data-directory.md`)) Removes `EXPLOSIVE_SANDBOX_DATA` from
      `.claude-plugin/plugin.json` and `--data` from `commands/setup.md`, adds `--adopt-policy-from` to
      `setup`, and updates the data directory section of `README.md`. At the end, the MCP server started
      as the plugin starts it and the CLI with no flag resolve the same directory, and `setup` with an
      old directory holding a policy copies it once and leaves an existing one untouched, while a
      relative source and a source whose `policy.json` is group-writable are both refused.
- [x] **Track 5 — A run stopped from outside is `interrupted`.** (dossier (closed dossier — `git show d05dd82b34eb365dd24fcb7297f93be1fc56312a:project/tasks/018-the-interrupted-verdict.md`))
      Adds the verdict kind `interrupted` to both backends: once the command started, no failure ends as
      `refused`. The run's output, changed files and duration are kept, and a peak nobody could measure is
      `null`. At the end, a container run stopped with `container stop` while it works returns `interrupted`
      with its partial output, a timeout or a disk limit the host had already seen still wins, a hostile
      test records whether the workload can cause `interrupted` to hide an `oom` or a `pid_limit`, and the
      journal's fixtures, the schema and the documents list the new kind. It depends on Track 3 and starts from a
      branch that has merged `main`.
- [x] **Before the next release — an independent security review of Track 5.** Done on 2026-12-22 by
      `claude-opus-5-5`, read-only over `808b338...939d15c`: no blocker, no major finding, three minor ones
      and three notes, and "ready for the release". A first attempt on another model the same day was
      stopped by that model's safeguards before it wrote a finding. The findings came from reading the
      code; two of them were not reproduced. Two minor findings and one note are fixed; the third is the
      known limit in Outcomes.
- [x] **Before the next release — the `ref-id` dependency comes from crates.io.** Replaces the git `rev`
      in `Cargo.toml` with the published version that exports `name` (0.8.0 is expected) and updates
      `Cargo.lock`. At the end, `grep -c 'git = ' Cargo.toml` prints `0` and the whole gate passes. It
      waits for that version to be published, blocks no other track, and no release of this repository is
      cut while it is open.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file
      itself is kept. Stays unchecked until the plan is actually closed; a track list that is otherwise
      complete but has this box open is not finished.

## Success criteria

- `cargo test` passes, and `cargo test --features integration` passes on a machine with the container
  system running and `alpine` pulled.
- `explosive-sandbox schema queue-entry` and `explosive-sandbox schema journal-entry` each print a JSON
  Schema, and every file under `tests/fixtures/run-state/` validates against the matching one.
- With `explosive-sandbox queue-hold` holding the only slot, `cat <data>/queue/slot-0` prints a JSON
  envelope whose `id` carries `by=ref:pkg:cargo/explosive-sandbox@` and a `when=`, and a second run started meanwhile
  shows as one file under `<data>/queue/waiting/` until it is admitted.
- After a CLI run with no `--data` and a `sandbox_run` through the plugin, both lines are in
  `~/Library/Application Support/explosive-sandbox/journal/runs.jsonl`, and
  `grep -c EXPLOSIVE_SANDBOX_DATA .claude-plugin/plugin.json` prints `0`.
- On a machine set up under the plugin's old directory, after the plugin update a `macos-native`
  `sandbox_run` returns `refused` naming `setup`; after `/setup` the same run returns a verdict, and
  `policy.json` in the data directory equals the one the user had edited.
- `./scripts/check.sh; echo $?` prints `0`.

---

## Decision Log

- Decision: the graphical surface Plan-002 deferred is split into three plans, in this order: this
  plan, the state format; Plan-004, the command and the Claude Code mod that read it; Plan-005, the spike
  that decides whether a Mac App Store build is possible, and the macOS app.
  Rationale: the maintainer asked for fronts that can run in parallel later. A format with a schema and
  fixtures lets the mod, the command and the app be built against it at the same time, and the Mac App
  Store question — whose sandbox may rule out the native backend and spawning the `container` CLI — is
  answered by an experiment before any app design depends on it.
  Date / Author: 2026-12-10 / Danilo Borges

- Decision: the product becomes app-first. A macOS app carries the plugin, with as much of the Rust core
  as possible in a library bridged to Swift and the rest native; the distribution channels are decided
  after the spike in Plan-005.
  Rationale: the maintainer's direction, so that the same bridge can serve Windows and Linux later. It is
  recorded here because it is why this plan's format is plain files with a published schema rather than
  something only the Rust binary reads.
  Date / Author: 2026-12-10 / Danilo Borges

- Decision: a run is named by a `ref:` identifier, built and parsed only through the `ref-id` crate, and
  minted at the entry point as soon as the spec has been read, before validation and before the queue.
  Rationale: the maintainer asked that runs carry the same identifier scheme the maintainer's other tools
  use, so a store outside this repository can point at a run. Minting it at the entry point is what lets a
  waiting run and an early refusal be named at all.
  Date / Author: 2026-12-10 / Danilo Borges

- Decision: a run is named as a reading: the locator is the name the project declares, `by=` is a
  bare pointer to this binary at its version, `when=` is the start; what the run found, its pid, backend
  and entry point are fields beside the identifier, never part of it. This replaces the form recorded
  earlier on 2026-12-17, which put `when=` on the binary's own `pkg` locator with `#r<pid>-<counter>` as
  the fragment.
  Rationale: the maintainer pointed out that a qualifier on the binary's locator classifies the sandbox,
  not the reading. The scheme's own guidance for minting identifiers — only declared things are named,
  a reading is told apart by `by=`, `over=` and `when=`, and what it found is an attribute — gives this
  form; the maintainer's other proposal, the conditions after the `#`, is refused by the parser. Checked
  on 2026-12-17: the chosen form parses `ok`, and two runs differing only in `when` are distinct.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the project is named through the `ref-id` crate's `name`, which arrives in the
  crate's next release; Track 1 waits for that release, and until then no copy of the scheme's minting
  rule is written into this repository, not even provisionally.
  Rationale: the plan first took the last segment of the `project` path, which names one project
  differently in each worktree; the scheme's minting script, run on this repository's worktree on
  2026-12-17, gave `ref:pkg:cargo/explosive-sandbox` where that rule gave the worktree's directory name.
  The maintainer ruled that the crate gains a pure `name` — the caller declares the facts and chooses,
  the crate applies no default and no precedence — and that collecting the facts stays with the caller.
  Until the release, this plan diverges from the scheme's minting skill on purpose: the skill's script
  collects and chooses with a precedence of its own (nearest manifest, then the `origin` remote, then a
  refusal), and the binary will choose explicitly instead.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: every record is an envelope of the `ref:` scheme — `id`, `sets` when a qualifier carries a
  digest, and our `data` — checked with `validate_envelope` before it is written; the identifier
  declares `state=none` until Plan-006 hashes what ran; `data.localName` is the internal name.
  Rationale: the maintainer wants the scheme used as the base of the record, not as an identifier glued
  to it: the `ref:` is what a run is shared by, and the envelope makes a journal line a weak certificate
  of the run — this project, read by this binary at this moment, under these conditions, gave this
  verdict. Declaring `state=none` keeps an unknown content distinct from an unstated one.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the journal is JSON Lines at `journal/runs.jsonl`, one line per run, with the full `argv`
  and the complete verdict, rotated at 1000 lines with one previous file kept.
  Rationale: the maintainer chose the more complete record for now over recording only the executable.
  JSON Lines stays readable with `cat` and needs no dependency; the rotation bounds it without a policy
  key.
  Date / Author: 2026-12-10 / Danilo Borges

- Decision: the CLI and the plugin's MCP server share one data directory, the CLI's default; `setup`
  adopts the plugin directory's `policy.json` once through `--adopt-policy-from`.
  Rationale: the maintainer's ruling that the MCP server is the CLI and must see the same state. The
  default survives plugin updates as the plugin directory did, and a copy flag keeps `data::data_dir` the
  only resolver.
  Date / Author: 2026-12-10 / Danilo Borges

- Decision: how the work is carried out. Track 1 stays in the main loop, because it fixes a public
  contract that two later plans and a Swift reader consume. Tracks 2, 3 and 4 each go to an implementer
  subagent behind the `cargo test` and `./scripts/check.sh` gate, in parallel once Track 1 has landed
  (Track 4 at once). Track 3 gets a security review on the strongest model before it merges.
  Rationale: agreed with the maintainer on 2026-12-10. Once the types and fixtures exist, each of the
  other tracks is a closed contract that fits in a paragraph; the journal is the one track that writes
  caller-supplied command lines to disk, so it gets the stronger review.
  Date / Author: 2026-12-10 / Danilo Borges

- Decision: the plan is run with `/orchestration:run-plan`, and its pre-flight reads this entry. Track 1
  is `main loop`: it freezes the contract, settles the cases under Open questions with the maintainer,
  and cannot start before the `ref-id` release that exports `name`. Track 2 is `implementer`, depends
  on Track 1. Track 3 is `implementer`, depends on Track 1, and its security review on the strongest
  model is reserved to the main loop. Track 4 is `implementer` and depends on Track 3, because both add
  to `src/main.rs` (the entry-point append and the `setup` flag). No track is `lead`: each of Tracks 2–4
  is one change in one subsystem whose acceptance is the gate.
  Rationale: the maintainer chose to drive the plan with that skill and left the split to this analysis.
  Tracks 2 and 3 touch disjoint files — `src/queue.rs`; `src/journal.rs`, `src/main.rs` and
  `src/mcp.rs` — and run at once after the contract commit; Track 4 adds `.claude-plugin/plugin.json`,
  `commands/setup.md`, `src/setup.rs` and `README.md` to a file Track 3 writes.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: Track 1 starts now, with `ref-id` pinned to commit
  `e142b635aca4be0435d1952e5a0590bbb31836b2` of its public repository. This replaces the two entries
  above where they make Track 1 wait for the crate's release; everything else they say stands. Condition:
  before the next release of explosive-sandbox the dependency moves to the version on crates.io, which is
  an item of its own under Tracks.
  Rationale: `name` is ready at that commit, and a commit hash fixes the code as exactly as a version
  does, so waiting would only delay the three plans that depend on this format. A release keeps the
  condition because it should be built from published dependencies.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: the project is named as a folder. The name comes from the `origin` remote, normalised, and
  the identifier carries `origin=`; without a usable `origin` it is the name the root `Cargo.toml` or
  `package.json` declares. A project that is a subdirectory of a repository carries its subpath.
  `name`'s observations are not stored.
  Rationale: the manifest is untrusted, so naming the package would let a hostile project that declares
  `serde` be recorded under the published crate's name; and Plan-006 builds its members as
  `ref:folder:<project>/<dir>#<file>`, while `name` refuses a package subpath without a version. With this
  choice the observations say nothing the identifier does not.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: a run with no project name is `ref:folder:<case>`, with `<case>` one of `inline-files` (the
  spec has only inline `files`), `unnamed-project` (the project gives no name the scheme accepts) and
  `unreadable-spec`. The form is provisional, and the accepted cost is that it can equal the name of a
  real folder. The entry's `data.unnamed` holds the case, absent when the project was named, and a reader
  decides from that field, never from the folder's name.
  Rationale: the maintainer chose to start with the folder form and improve it later. Naming inline
  files by the hash of their content belongs to Plan-006, which carries the evolution as an item. The
  field is an addition to the format this plan described; without it a reader could not tell a project
  called `inline-files` from a run with no project.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: the journal keeps the complete verdict by default and rotates at 1000 lines or 64 MiB,
  whichever comes first. A `--secure` flag records the sizes instead of the text.
  Rationale: `outputBytes` caps `stdout`, `stderr` and the changed files separately, 1 MiB each by default,
  so 2000 lines could reach about 6 GB; the byte limit keeps two files near 128 MiB, unless a single line
  is longer than that (see Outcomes). A single longer line
  gets a file to itself: Track 3 measured 3 MiB of plain text at the default cap and 151 MB of NUL bytes,
  escaped, at the maximum one. The maintainer wants
  no redaction of sensitive data yet: a line holds everything or nothing. For that to be true the flag also
  drops the command, the changed files' paths and the refusal's reason, which can quote the spec.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: this plan merges after the pending fix of the container network's label and before Plan-004,
  which Plan-005's Track 2 and Plan-006 follow. A run whose base moved merges `main` before its own merge.
  Rationale: Plans 004 to 006 build on this format, and share `src/main.rs`, `src/mcp.rs` and the
  run-state fixtures with it.
  Date / Author: 2026-12-22 / coordinator ruling, revertible by the maintainer

- Decision: while this plan runs, the work on Plan-005 edits neither `src/` nor this file; a change it
  needs in the format is sent as a note to whoever runs this plan.
  Rationale: one writer keeps the contract consistent.
  Date / Author: 2026-12-22 / coordinator ruling, revertible by the maintainer

- Decision: a run that started and was stopped from outside ends as a new verdict, `interrupted`, with its
  real duration, output and changed files, and `null` for a peak that could not be measured. In general,
  once the command started no failure becomes `refused`. A timeout or a disk limit the host already
  observed wins over `interrupted`. The work is Track 5 of this plan.
  Rationale: the maintainer stopped a run's VM about 37 s in and got `refused` with no output and a
  duration of zero, while `refused` is defined as "never ran". The journal would have stored that false
  record.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: Track 5 is merged into the run's branch without the independent security review the plan asked
  for, and the review becomes an item that must close before the release.
  Rationale: the review was stopped by the model's safeguards, not by a finding, the change is not
  published by merging it here, and the plans that build on this format can go on.
  Date / Author: 2026-12-22 / Danilo Borges

- Decision: `secure` is on every surface: it is also a field of the run spec, so a client of `sandbox_run` asks for it the way it
  passes `argv` or `limits`, and a setting of the plugin, off by default. Any one of the field, the flag and
  the setting is enough, and none can turn off what another asked for.
  Rationale: the maintainer asked for the same way in that the other parameters use; until then a user of
  the plugin had no way to keep a run's text off the disk. The setting makes it hold for every run without
  depending on the client to ask. A spec that asks for it and is then refused as
  unreadable is still recorded without text.
  Date / Author: 2026-12-22 / Danilo Borges

## Outcomes & Retrospective

Every goal is met. The format, its schema and its fixtures exist, and Plan-004 was built on them while this
plan was still running, which is what the split was for. Checked against the plan's text on 2026-12-22:

1. **One identifier.** `RunContext` is minted at both entrances and the same `ref:` identifier reaches the
   queue and the journal. The crate comes from crates.io at 0.8; no identifier changed with that move.
2. **The queue says who holds and who waits.** With one `queue-hold` on the only slot and a second waiting,
   `slot-0` held the envelope and `queue/waiting/` one file, gone once it was admitted. `snapshot` reports a
   slot held by version 0.1.2 as a holder without an entry.
3. **The journal.** Every verdict of `run` and `sandbox_run` adds a line, early refusals included, in at most
   two files. The size the plan expected was wrong for the extreme case: two runs in a row at the largest
   `outputBytes`, all NUL, leave about 288 MiB, not 128. `secure` grew from a flag into a field of the spec,
   an environment variable and a plugin setting, because a user of the plugin had no way to ask for it.
4. **Schemas and fixtures.** Both documents print, and every fixture validates in a test.
5. **One data directory.** A CLI run and a `sandbox_run` with no directory given wrote to one journal, under a
   scratch home. The plan had said that `apple-container` runs were unaffected by the move. They are
   affected: with no policy in the shared directory every run is refused, naming `setup`, until it runs again.
6. **`interrupted`**, which was not in the first plan. It came from the maintainer stopping a VM by hand and
   getting `refused`, and the journal was about to store that false record. The maintainer tried it again at
   the end, stopping a run from a container manager, and got `interrupted` with the partial output.

**The success criteria.** Unit tests, `clippy`, the schemas, the queue and `./scripts/check.sh` pass. Two were
not met as written. The integration suite has one failure when its parts run at once: a test that samples the
free space of the whole disk. It passes alone, with the same numbers as before Track 5. The update of an
installed plugin cannot be run before a release exists, so it was rehearsed with the binary and a scratch
home: refused naming `setup`, then the edited policy adopted byte for byte, then a verdict.

**The security review of Track 5** took two attempts. The first, on another model, was stopped by that model's
safeguards before it wrote a finding; a review of correctness was made meanwhile. The second, by
`claude-opus-5-5`, read `808b338...939d15c` and found no blocker and nothing major: three minor findings and
three notes. Two minor findings and one note were fixed in `62722f3`, which no review has read. The third is
the known limit below.

**Before the release:** run `tests/container_service.rs` again on the commit that is published. It last passed
at `3b85097`, before the fixes in `62722f3` changed the container backend. It stops the container system. The
release notes must tell plugin users to run `/explosive-sandbox:setup` again, and the plugin's files and the
binary ship together.

- Known limit, left as debt for a later plan: the container backend reads the guest's memory and process
  counters once, after the command ends. A workload that brought its VM down would lose them, and an `oom`
  or a `pid_limit` it had already hit would be reported as `interrupted`, never as `ok`. No attempt made it
  happen. Reading the counters while the command works, and keeping the last values seen, would close it.

**What stays open**, none of it blocking:

- A native run without launchers is refused naming `setup`, not the plugin's `/explosive-sandbox:setup`.
- A repository whose name starts with a dot is not named after it, but after its manifest or as unnamed.
- [Plan-006](./006-run-provenance.md) has to keep `state=none` in the journal's identifier, or the queue's
  identifier no longer covers it.
- `writers_that_create_the_journal_at_once_all_record` failed in 4 of 28 runs of code modified for a review,
  with no message kept, and in none of about 150 of the real code.
- An access control list inherited from the directory the user chose is not refused; `README.md` says so.
- `snapshot` shows a dead run as waiting while another process has its pid, until the next admission.

---

## Open questions

None.

## Related

- [Plan-002](./shipped/002-milestone-2.md) — the mod in `hooks/` that Plan-004 extends.

- Task dossiers closed and removed per the task lifecycle (`Planned → In Progress → Done → file removed, git history is the archive`):
  - `git show d05dd82b34eb365dd24fcb7297f93be1fc56312a:project/tasks/014-the-run-state-contract.md`
  - `git show d05dd82b34eb365dd24fcb7297f93be1fc56312a:project/tasks/015-the-queue-entry.md`
  - `git show d05dd82b34eb365dd24fcb7297f93be1fc56312a:project/tasks/016-the-journal.md`
  - `git show d05dd82b34eb365dd24fcb7297f93be1fc56312a:project/tasks/017-one-data-directory.md`
  - `git show d05dd82b34eb365dd24fcb7297f93be1fc56312a:project/tasks/018-the-interrupted-verdict.md`
