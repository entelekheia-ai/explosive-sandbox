# Declarations

A project can show that it was tested. A run asked for with a certificate leaves, when it passes, a short public file in the tested
repository, and keeps the full record on your machine. How the test was made stays out of the file.

## Asking for one

| | |
|---|---|
| With the run | `explosive-sandbox run --spec <file> --certificate "<about>" --reading "<reading>"` |
| With the run, over MCP | `sandbox_run` with `"certificate": {"about": "…", "reading": "…"}` |
| For a run already made | `explosive-sandbox certificate save --run <run> --repo <project> --about "…" --reading "…" [--spec <file>] [--to <folder>]` |
| The same, in the app | "Save certificate…" in the run's view: "Save in the repository", or "Save as…" for `--to` |
| The same, over MCP | `sandbox_certificate_save` with `run`, `repo`, `about`, `reading`, `spec` and `to` |

Over MCP `repo` and `to` are absolute paths under the policy's `projectPaths`, and so must be the project of the run, unless you [allowed it for that run](permissions.md#a-folder).

When an agent asks for one, Claude Code shows you both texts and the folder, and saves it on your yes. With the run, the question comes before it starts. With nobody to answer, or in
another harness, none is saved: save it in the app.

`about` is what was tested, in at most 200 characters. `reading` is what you concluded from the run, in at most 1000. Neither has a line break
or another character that is not seen as it is, such as one that changes the direction of the text.

**Both are public.** Leave out how the test was made, and any flaw that is not mended. With the run, `reading` is written before the result is known, so
write what a pass would mean. Do not copy it from what the
program printed: a hostile one can print what it wants you to say.

A declaration is written only when the command ended with exit code 0 and [`verify`](./verify.md) finds the files `verified` against the run's own commit. Else nothing is written, and
the answer says why. `run --certificate` and `save` exit with 4 when there is none. **A command that prints problems and ends with 0 passes:** the script of the test
has to turn a finding into another exit code.

`save` is refused too where `secure` is on: by the variable, by the plugin's setting or by the server's flag. A run is refused before it starts when it is `secure`, when its project is in no commit, when a text is out of its bounds, when `.explosive-sandbox` or its `journal` is there and is no
folder, and when the root of the repository is not under the policy's `projectPaths`: the file goes to the root, also when the project is a folder of it.

On the command line the last line is `{"certificate": {"file": "…"}}` or `{"certificate": {"none": "why"}}`, and over MCP the same is `certificate` in the answer. A run that passed is
compared as with `--verify`, and that answer is given too. `page` is there with the reason when the folder's `README.md` could not be written.

`--spec` with `save` puts the spec and its test files in the record. It has to be the spec of that run; the values of its environment variables are not compared. Without it the record says that it has none.

`--to` puts the declaration in another folder than the repository, with the same folders in it: `.explosive-sandbox/journal/`, and the `README.md` when there is none.
The folder has to be there, and the repository then gets nothing. The page in it speaks of a project tested elsewhere, unless the folder is the root of the
repository that ran. On the command line it is any folder of yours, and a link is followed to where it leads.
What makes a run get a declaration is the same. Over MCP it is no folder of another repository: the page there would speak of a project that did not run.

The app runs the same command and writes no file itself. Its button works for a run that ended with exit code 0, has a project and an answer that [stands](./verify.md#answers-that-are-kept) and is
`verified`; else it says why. What was tested starts as the run's description, when it has one, for you to change. After a refusal what you typed is still there. Saving the same run again makes a second
file. The app commits nothing.

## What is written in the repository

`.explosive-sandbox/journal/<day>-<commit, 12 digits>-<record, 8 digits>.json`:

```json
{
  "commit": "2d00fbf…",
  "testedAt": "2026-12-26",
  "about": "Hostile input against the four implementations",
  "reading": "No input of the round made a parser crash or hang. It says nothing of memory errors that do not crash.",
  "packages": { "npm": { "signed": 117 } },
  "excepted": 1,
  "enforced": { "memory": "hard", "network": "blocked", "filesystem": "clone", "pids": "hard", "disk": "soft", "tree": "contained" },
  "by": "ref:url:entelekheia.ai/p/explosive-sandbox@0.3.0",
  "record": "sha256:…"
}
```

`explosive-sandbox schema declaration` prints its shape. The form follows from the version in `by`.

| Field | |
|---|---|
| `commit` | the commit that was tested, by its full name |
| `testedAt` | the day the run started, in UTC |
| `projectFolder` | the folder that was tested; absent when it was the whole repository |
| `packages` | how many installed packages have each [step](./verify.md#what-vouches-for-a-package), by package manager; absent when there was none but those that are files of the commit itself |
| `outsideLockfile` | how many of these no lockfile of the commit names; absent when it names each |
| `excepted` | how many files were [let through](./verify.md#what-is-let-through) with nothing to vouch for them; absent when none was |
| `testFiles` | how many [test files](./verify.md#test-files) were put beside the project; absent when none was |
| `enforced` | what the sandbox enforced. `soft` and `best-effort` can be passed; `open` and `none` are no limit |
| `record` | the SHA-256 of the full record |

What vouches for a package is its step in `packages`:

| Step | |
|---|---|
| `signed` | a signature of its registry |
| `published` | its registry's word, on the day it was asked |
| `git-commit` | the commit that the lockfile names |
| `locked` | the lockfile of the tested commit alone |

The first declaration comes with `.explosive-sandbox/README.md`, which tells a reader what these files are, how to check one and how to read a pass. One that is there is left as it is.

A file is always a new one, written by the program after the run is over, and no link is followed. Commit it before the next run: until then it is a file that the commit does
not have, and that run is `unconfirmed`.

## The full record

`certificates/<record>/` in the [data directory](./data-directory.md), for your user only:

| File | |
|---|---|
| `declaration.json` | the declaration, with `record` empty |
| `run.json` | the run's line of the [journal](./journal.md): the command, **all that it printed**, the files it changed with their contents, the path of the project on your disk, the limits, the policy's masks, the image and its digest |
| `verification.json` | the answer of `verify` |
| `spec.json` | the spec with its test files and the path of the project, and the environment's names without the values; absent when it was not given |
| `random` | 16 random bytes, so that nobody can confirm a guess of the command by the hash |

It is not rotated with the journal. Delete its folder to erase it: the declaration then names a record that nobody has. When `certificates/` has 1 GiB, no declaration is written until you
delete some. As with the journal, an access list that your data directory passes on applies to it.

To show it to someone, read the folder first, and then give it to them whole. They put it, under its own name, in `certificates/` of their data directory and
[check](#checking-one) the declaration. The hash covers every byte of these five files, and nothing else that is in the folder.

## Checking one

```sh
explosive-sandbox certificate check <file> --repo <project>
```

Over MCP it is `sandbox_certificate_check`, with the file's name in `.explosive-sandbox/journal/`. The answer has `result`, `commit` (`there`, `absent` or `notLooked`), `record` (`agrees`, `differs`,
`absent` or `notLooked`) and a `summary`.

| Exit | `result` | |
|---|---|---|
| 0 | `agrees` | the repository has the commit, and the record on this machine is the one named, and neither it nor the file was changed |
| 1 | `contradicted` | the record on this machine is of another declaration, or it or the file was changed |
| 2 | `noDeclaration` | the file is no declaration, or a later version wrote it |
| 3 | `unchecked` | the form is right, and the record or the commit is not here, or the data directory is not yours alone: the answer says what could not be checked |

`agrees` says that nobody changed the declaration nor the record since they were made. The file has to be as the program wrote it, to the last space: one that a formatter wrote again is
`contradicted`, since a field can be hidden by layout alone. It does not say what is in the record: read `run.json` and `verification.json` for that, above all when the
record is someone else's. The `summary` tells when the file has another name than it was written with.

## What it does not show

| Who reads it | Can check | Has to believe |
|---|---|---|
| anyone | that the commit exists; who added the file, when that commit is signed | that the test ran, and how it ended |
| someone you give the record to | that it is the record named then, and what was run | that it is of a real run |
| someone who repeats the test from the record | the outcome, by their own run | that the image and the machine are equivalent |

Nothing signs a declaration, and none says that a project is safe. A step in `packages` says whose a package is, not that it is safe. The project's own `.git` and what came with the system
image were compared with nothing.
