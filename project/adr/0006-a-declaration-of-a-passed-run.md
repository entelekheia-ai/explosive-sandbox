---
vibe-ops-template: adr@2
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# ADR-0006: What a repository says of a run that passed

| Field | Value |
|---|---|
| Status | Accepted |
| Date | 2026-12-26 |
| Deciders | Danilo Borges |

---

## Context

The record of a run is in the journal of who ran it. Nobody else can see that a project was tested, and the journal cannot be shown whole: it has the command, what was printed and
the test itself. With those, someone who could not have written an attack can repeat it.

What a repository would show is written by the machine of who ran the test. A key kept by this program would prove that a certain program wrote it, and the user holds that program.

The project under test can be hostile, and the file goes into its repository on the host. The tests are often asked for by an agent, with nobody there to look at the result.

## Decision

We will write, when it is asked for and the run passed, one small public file in the tested repository, and keep the full record on the user's machine under the hash that the file names.

- **There is one only** for a run whose command ended with 0 on files that `verify` finds to be the commit's. In any other case nothing is written, and the answer says why.
- **It has** the commit, the day, what who asked wrote of the test (`about`) and of the result (`reading`), counts of packages and of files, what the sandbox enforced, the program's version
  and the hash of the record. It has no command, image, output, environment, nor the path or name of any file. The folder of the project in its repository is the one exception.
- **What is the same in every one is not in it.** A `README.md` in `.explosive-sandbox/` says it once: what the files are, how to check one, and that a pass is exit code 0 and the statement of who ran the test. The reference that it leads to says what they do not show. It is made with the first
  declaration and never changed.
- `reading` is written by a person or an agent. Nothing here takes it from what the tested program printed, and whoever writes it is told not to.
- **The hash covers the declaration too,** and 16 random bytes. So a declaration with one word changed names no record, and a short command cannot be guessed from the hash.
- It is asked for in the same way over MCP and on the command line, for a new run or for one of the journal.
- What runs in the sandbox has no part in the writing. The host does it, once the run is over: a new file, no link followed, nothing replaced, in a repository that `projectPaths` admits.

## Options considered

- **Option A — the journal's line, public** — nothing to build; rejected because it says how the attack was made.
- **Option B — a signature with a key of this program** — looks stronger; rejected because it proves nothing that the user of the program could not make, and a reader would believe it.
- **Option C (chosen) — a short declaration, and a private record that it names** — who wants more asks who ran the test for the record.
- **A file in the tested repository that says when to write one** — rejected because the project under test would then decide what is written on the host.
- **A declaration of a run that failed** — rejected for now: it would publish a flaw before it is mended.
- **A fixed notice, or the form's version, in each file** — rejected by the maintainer: a file does not repeat what never changes. The form follows from the program's version.

## Consequences

- A stranger can check that the commit exists, and who added the file when that commit is signed. That the test ran, and how it ended, they have to believe.
- Who is shown the record can check that it is the one that was named then. That it is of a real run they have to believe too, or repeat the test.
- Neither the file nor the page says in so many words that nothing signs it: the page calls it a statement of who ran the test, and the reference says it plainly.
- `about`, `reading` and the folder's name are public text that nobody checks. They can say too much of the method, or claim more than the run showed.
- A command that prints failures and ends with 0 passes. The script of a test has to turn a finding into a failure.
- The form cannot change without a new version of the program, and each released form has to be read from then on.
- The record is outside the journal's rotation: it stays until the user deletes `certificates/`, with all that the run printed. Past 1 GiB there
  are no new ones.
- Two new files can appear in a project that the policy admits, asked for by whoever may ask for a run, an agent included.
- An uncommitted declaration is a file that the commit does not have: the next run is `unconfirmed` until it is committed.

## Related

- [Plan-009](../plans/shipped/009-a-certificate-to-share.md) — the design.
- [ADR-0005](./0005-what-is-tested-and-what-tests-it.md) — what `verified` means when a run brings its tests.
