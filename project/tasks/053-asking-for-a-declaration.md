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
| Status | Planned |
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

## Implementation order

- [ ] Red tests, the distinct texts first: the project at the root of its repository for "no path", and a folder in one apart, since `projectFolder` is
      there by design
- [ ] Items 1 to 3, by one implementer behind the gate
- [ ] Item 4, in the main loop, and in the reference each field and each step of the scale, and the warning that `about`,
      `reading` and `projectFolder` are public and not the place for the method nor for a flaw that is not fixed
- [ ] The security review over the whole track, its triage in the main loop, and the acceptance observed here

## Surprises & Discoveries

- Ruling: `run --certificate` and `certificate save` exit with 4 when there is no declaration — 1 is a failure to print, 2 a usage error and no answer, 3
  `unconfirmed` — cost if wrong: a number in the reference changes before 0.3.0.
