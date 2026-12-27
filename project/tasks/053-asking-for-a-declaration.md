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

# Task: Asking for a declaration, on both entrances

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-26 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-009](../plans/009-a-certificate-to-share.md), Track 2, last of three |

---

## Context

After [052](./052-the-record-and-the-writing.md). Done means the acceptance of Track 2, from the plan: one run over MCP leaves the declaration, and
the same on the command line; a command that fails, files that differ and packages without proof leave none, and say why; a run made before gets one by
its name, and is refused with a spec that is not its own; a declaration of a run made to have a distinct text in the command, the output, the image,
the environment, each path and each test file has none of them; a `.explosive-sandbox` or a `journal` in it that is a link, a file or a pipe is refused; the
record outlives the journal and one changed byte of it fails `check`; and a forged declaration is never answered as good; the first declaration makes the folder's `README.md`, the second leaves it alone, and one of the project's stays as it is; and no field has to be the same in the declarations of two runs. ADR-0006 is written, and
`AGENTS.md` and `docs/reference/journal.md` corrected. A security review as in Track 1.

Gate, one build directory and `CARGO_INCREMENTAL=0`: `cargo test --workspace`; `cargo test --features integration` with its targets
named, without `container_service`; the Swift tests of the binding and of `SandboxKit`; `./scripts/check.sh`. Free disk is looked at before
each large build, and the work stops under 5 GB.

Owns: `src/main.rs`, `src/mcp.rs`, `src/certificate.rs`, `tests/`, a new `docs/reference/certificate.md`, `docs/reference/journal.md`, `README.md`, `AGENTS.md`,
ADR-0006.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `certificate` as a parameter of a run | M |
| 2 | P0 | `certificate save` and `certificate check` | M |
| 3 | P0 | The tools over MCP | M |
| 4 | P0 | ADR-0006 and the documents | M |

### 1. `certificate` as a parameter of a run — P0

**What:** a run with it is a run, its line in the journal, and then the same function `save` calls, with the spec from memory.
**Change:** refused before the run: `secure` from any of its four sources, a project in no commit, an `about` or a `reading` out of bounds, a root the policy does
not admit. The answer of `verify` is given too. On the command line it is a second line and the certificate a third.

### 2. `certificate save` and `certificate check` — P0

`save` writes only for a verdict `ok` with exit code 0 and an answer that is `verified` about the run's own commit. Without the counts the form
needs, a kept answer is asked again.

### 3. The tools over MCP — P0

`sandbox_verify`, `sandbox_certificate_save` and `sandbox_certificate_check`. A model chooses the paths they take, so `repo` must be under
`projectPaths`, and `check` opens only a file in the `.explosive-sandbox/journal/` of that repository and never returns text it could not parse.
`verify` goes by `verifyNetwork` as for a client, and gives the short form.

### 4. ADR-0006 and the documents — P0

ADR-0006 has the public form and what it does not prove. `AGENTS.md` keeps "the original project is never writable" for what runs, with the one
exception, of two files: the declaration and the `README.md` of its folder. No text says "proof" or "certified by".

A `reading` or an `about` that is missing, too long or has a control character is refused before the run. No option takes either from the output.

## Design

1. **Asking.** `certificate` in `RunArgs` of `src/mcp.rs`, beside `verify`, with the form of `Request`. On the command line, `run --certificate <about> --reading <text>`, each requiring the other;
   `--certificate` asks for `verify` too, and `--offline` goes with either.
2. **Before the run,** `certificate::before`. A refusal there is the run's verdict, `refused`, recorded as any other. `secure` counts from the flag, the variable, the plugin's setting and the spec.
3. **After it,** the journal's line, then `verify` when the verdict is one that `passed` lets through, then `declare` with the spec from memory. A cancelled call stops between each.
4. **The answer.** The command line prints the verdict, the answer of `verify` when there is one, and `{"certificate": {"file": "<path>"}}` or `{"certificate": {"none": "<why>"}}`, each on a line of its own. Over MCP the same
   object is the member `certificate` beside `verification`. When the page could not be written, `page` in it says why.
5. **The commands:** `certificate save --run <run> --repo <dir> --about <text> --reading <text> [--spec <file|->] [--offline] [--policy <file>]` and `certificate check <file> --repo <dir>`.
6. **The tools:** `sandbox_verify` `{run, repo, commit?}`; `sandbox_certificate_save` `{run, repo, about, reading, spec?}`, with `spec` as an object; `sandbox_certificate_check` `{file, repo}`, where `file` is the name of a file in
   the repository's `.explosive-sandbox/journal/` and no path. Each refuses a `repo` that `projectPaths` does not admit. `sandbox_verify` is read-only and goes to the network; `check` is read-only and does not.
   Each takes a place of its own kind, so that several cannot use up the threads that `sandbox_validate` needs.
7. **Exit codes:** `run --certificate` 0 with a declaration and 4 without; `save` 0 and 4; `check` 0, 1, 2 and 3 as [052](./052-the-record-and-the-writing.md) has them.

The three texts of `src/main.rs` that Plan-010 left wrong go in with this: `run --verify`, `verify`, and `verify --offline` name the lockfile's hashes beside npm's signatures.

## Implementation order

- [x] Red tests, the distinct texts first: the project at the root of its repository for "no path", and a folder in one apart, since `projectFolder` is
      there by design
- [x] Items 1 to 3, by one implementer behind the gate
- [x] Item 4, in the main loop, and in the reference each field and each step of the scale, and the warning that `about`,
      `reading` and `projectFolder` are public and not the place for the method nor for a flaw that is not fixed
- [x] The security review over the whole track, its triage in the main loop, and the acceptance observed here

## Surprises & Discoveries

- Ruling: `run --certificate` and `certificate save` exit with 4 when there is no declaration — 1 is a failure to print, 2 a usage error and no answer, 3
  `unconfirmed` — cost if wrong: a number in the reference changes before 0.3.0.
- Ruling: over MCP `check` takes a file's name in the one folder, and not a path — a model chooses it, and a path would tell which files of the user's exist — cost if wrong: a
  declaration from elsewhere is checked on the command line.
- Ruling: `by`, `enforced` and `testedAt` can be the same in two declarations, as two runs of one version on one backend and one day are — the rule is that no field is always the
  same — cost if wrong: another form.
- Ruling: each of the three new tools takes two calls at a time — cost if wrong: a busy client is refused and asks again.
- Ruling: with `--certificate` alone a run that did not pass is not compared — cost if wrong: a line less, and nothing asked of a registry.
- Ruling: over MCP a `repo` is absolute, and one that is relative, is not there or is not admitted gets one and the same refusal — cost if wrong: a caller sends the whole path.
- Ruling: a kept answer that counts no package of a run that had some is asked again — it was made by a build before the counts — cost if wrong: one comparison more.
- Observation: a copy of the build folder keeps test binaries that start the program of the folder it was copied from, so a fault planted in a copy can pass every test. The test files have to
  be touched first.
- Observation: a name written twice in the JSON made `check` answer `agrees` for a declaration that a person reads otherwise: `"npm": {"signed": 117}` before the real
  `"npm": {"locked": 117}`. Found by the security review. `Declaration::parse` refuses a name that is there twice at any depth, and one test tries each name of the form.
- Observation: `save` did not hear `secure` from the server's flag or the variables, and would have kept the text of a run on a machine whose user asked for none. It is refused now.
- Observation: over MCP, a run with no commit could be compared with any admitted repository, and so a guess of a file's content confirmed for a project the policy does not admit. `sandbox_verify` asks now that `repo`
  is the project that ran, or has the commit it started from.
- Ruling: past 1 GiB in `certificates/` there is no new declaration, and the answer names the folder — nothing removes a record, and one can have as much as a line of the journal — cost if wrong: who
  keeps many large ones has to delete some.
- Ruling: `agrees` says that the record is the one named, unchanged, and not that its run says the same: a record made up whole could say anything — cost if wrong: a reader who does not open a record shown
  by another is not told that it contradicts itself. The summary and the reference say it.
- Ruling: a file with another name than its own is told in the summary, and changes no result — cost if wrong: a renamed file is `agrees`.
- Ruling: `sandbox_verify` is not marked read-only, since it keeps its answer — cost if wrong: a client asks its user once more.
- Deferred minor: an access list that the data directory passes on applies to the records, as it does to the journal. The reference says so.
- Deferred minor: a program killed as it writes a declaration can leave a cut file, which `check` calls no declaration.
- Reviewed: 96543ff..154dcdf, with the security lens, on the strongest model, in two parts: what the public file gives away and claims, and what can be made to happen on the host. One BLOCKER, seven
  SHOULD-FIX, all mended; of the notes, two are deferred.
- Observation: with names twice refused, a field could still be hidden from a person by layout: five thousand columns to the right, or as a list with no names. `agrees` now needs the file as the program writes
  it, but for the ends of its lines. So a released layout cannot change without the version that reads the older one.
- Observation: a clone of a project that the policy does not admit has the run's commit, and opened a run of that project over MCP, with the names of files never committed. The project of the run has to be admitted
  too, for `sandbox_verify` and for `sandbox_certificate_save`.
- Ruling: a project that is gone from the disk is judged by the path in the journal — cost if wrong: a run named through a link, whose project is gone, is refused over MCP.
- Reviewed: 154dcdf..808a3b0, the fixes alone, with the security lens, on the strongest model. No BLOCKER; two SHOULD-FIX and one note mended.
- Observation: the acceptance was observed through the built command on `apple-container`: `exit 3` gave no declaration and exit 4; the same project with a test file gave one with exit 0, and `git status -uall` had it and
  `.explosive-sandbox/README.md` alone; `check` gave 0 there and 3 with another data directory. The rest of it is in `tests/certificate.rs`, over both entrances.
- Observation: in the whole binary suite, `container_a_gigabyte_into_work…` and `container_a_deleted_but_open_file…` fail now and then with "free space fell": they wait for each other and not for the other
  container tests, which write 100 to 300 MiB each at the same time. Run one at a time, every acceptance test of both backends passes. They predate this track.
- Observation: the approved text of the page said "with limits on memory, processes, disk and network", and `macos-native` has none on processes and disk; that the record always has the test files, and `save` without the spec has
  none; that the check runs at once, and the record's folder has to be put in `certificates/` first; and "record" both for the public file and the private one. These four sentences were changed.
