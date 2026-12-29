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

# Task: What the first use asked for

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-28 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 7 |

---

## Context

The maintainer installed a local build of 0.3.0, a long round of hostile tests was run with it on another project, and its certificate was saved from the app. This is what that
use asked for. All of it goes into 0.3.0, before the release. The maintainer's word is of 2026-12-28.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | A folder that `projectPaths` does not admit is asked about: once, always, or no | L |
| 2 | P0 | `sandbox_run` answers with the names and sizes of the files that changed, and with their contents only when asked | S |
| 3 | P0 | What was cut is said: standard output, standard error, or files | S |
| 4 | P0 | That the disk ceiling is `soft` when nothing was asked is said by the tool, by the answer and by the app | S |
| 5 | P0 | A description of the run: required from a model, optional on the command line, shown beside the command | L |
| 6 | P0 | A tool that reads what a run left, by its name and in parts | M |
| 7 | P0 | A short skill in the plugin | M |
| 8 | P0 | A certificate that a model asks for is saved on the person's yes, over its two texts and its folder | M |
| 9 | P0 | The program's identifier is `ref:url:entelekheia.ai/p/explosive-sandbox@<version>` in new certificates and new runs; the old ones are read | M |
| 10 | P0 | The page about the declarations, in the maintainer's words | S |
| 11 | P0 | The texts of the questions, in the maintainer's words | S |
| 12 | P0 | The full gate, a security review, and a local build to install | M |

## Decided for it

By the maintainer:

- The eleven items, and that they come before the release.
- **`Always allow` puts the folder in `projectPaths`.** With nobody to ask, the refusal is as before.
- **A certificate that a model asks for needs a person's yes.** With nobody there, none is saved. In `sandbox_run` the question comes before the run.
- **The description is required from a model.** It is shown as the model's text, in the lists beside the command itself.
- **The tone** of the questions, of the app's screens and of the skill: direct, active, affirmative, one idea a line.

Reversible details, by the coordination of the work or by this task:

- A yes is for the resolved folder and for no other, not even one below it. The plugin passes it to the command as it passes that of the network, and the command resolves the folder
  again: one that leads elsewhere by then is refused.
- The run's entry in the journal says that its folder was allowed once. `verify`, the certificate and the reading of that run rest on that, for that folder and that run.
- `Always allow` is not offered, nor written when asked for, for `/`, the home, what contains it, and the folders of keys and credentials, with what is above or below them.
- `nativePaths` is not opened by any question.
- The policy is written by a hidden command that the plugin starts after the yes. No tool writes it, and no argument of a tool is a yes.
- With `secure` no description is kept. It is short, and has no character that is not seen.
- A run is read when its project is one that the policy admits, or was allowed for that run. One with no project is read by the session that made it and by no other, since the
  journal has those of every session.

## Implementation order

- [x] P0 — items 9, 10, 3 and 4
- [x] P0 — items 5, 2 and 6
- [x] P0 — items 1, 8 and 11
- [x] P0 — items 7 and 12

## Surprises & Discoveries

- Ruling: the status that a model reads says neither the command nor the description of a run that lives; the app and the pane, which a person looks at, show both — a model of one project
  could else read the command of another's run at work — cost if wrong: a model asks the person what is running.
- Ruling: a certificate or a folder whose text cannot be shown whole is answered no, with a notice — cost if wrong: such a folder is added in the app.
- Ruling: a certificate that nobody said yes to does not stop its run: the run goes on and leaves none — cost if wrong: a run made for nothing but its certificate.
- Ruling: the plugin asks the program what a call needs (`needs`), and passes each yes with the folder that was shown — cost if wrong: one more start of the program for each call.
- Observation: the engine's question has a chip of 12 characters at most; "💥 Sandbox" is 10 as JavaScript counts. It was not seen in the real window yet.
- Reviewed: ef8c88c..d306961, by one reviewer on the strongest model, on the person's word and on what a model reads. One blocker: a folder could be swapped while its run waited in the
  queue. All but one finding were fixed with a test each.
- Ruling: the project is copied from its open folder, and a link anywhere in the path that was checked refuses the run — cost if wrong: a project whose path becomes a link during the wait is asked for
  again.
- Ruling: the journal records the folder that ran, and who may ask about a run is judged by it. An older entry does not say it, so no model reads or verifies one — cost if wrong: an old run
  is verified in the app or a terminal.
- Ruling: no hidden folder of the home can be admitted for good, in place of a list of the known ones — cost if wrong: a project kept in one is allowed once each time, or by hand in the app.
- Observation: the first use of the skill by an agent that knew only its text found four gaps, and that a project with no repository was told that nobody had said yes.
- Decision of the maintainer, 2026-12-28: the question about a folder shows the folder, the description and, when the run has it, that it has network access. The review had pointed out that the question
  does not tell everything the model asked for: its own files, variables, the native backend. The command, which was in the question, leaves it too, and stays in the app and in the pane.
- Reviewed: d306961..e305795, in two more passes by the same reviewer. The first found that a fix let a certificate be written with no yes when a link moved at the right moment. `declare` itself
  takes on whose word it writes now, and refuses nobody's; a hundred tries of the same attack wrote none.
- Deferred minor: after the project is copied, its repository is still read by its path, so a folder swapped at that moment puts another commit in the journal. No certificate comes of it.
- Deferred minor: a hidden file of the home that is a link, as `~/.netrc` into a folder of dotfiles, does not keep that folder from "Always allow".
- Decision of the maintainer, 2026-12-28: the pane opens with `/explosive-sandbox-status`, in place of `/sandbox-status`, which is not kept as another name.
- Observation: `/reload-plugins` loads the plugin of the app again in an open session, by Claude Code's documentation and as seen in one that had 0.3.0. When the set of tools would change it warns
  and does nothing without `--force`.
- Reviewed: e305795..4812598, a short read of the folder's question and of what says that a run has the network: nothing was found that has it unsaid.
- Observation: the Swift tests run over the framework that `scripts/build-xcframework.sh` last built, so a gate has to run it first. One that did not hid that the binding gives the app the command
  of a run at work, as decided above, while its test still asked for none.
- Deferred minor: the app does not say that the command of a run at work is cut, in the lists, when it has more than 32 arguments.
