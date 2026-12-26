# Sandbox declarations

Each file in `journal/` says that a commit of this repository was tested in
[explosive-sandbox](https://github.com/entelekheia-ai/explosive-sandbox), and when, and under what isolation. The program writes one only when the command
of the test ended with exit code 0 and the project's files were those of the commit.

**Nothing signs these files.** They are written by whoever ran the test, and anyone can write one by hand. The commit that adds one to
this repository tells who added it, when that commit is signed. Nothing tells who ran the test.

A declaration does not show:

- that the test ran, or what it looked for. How it was made is left out on purpose;
- that nothing was found. A command that prints problems and ends with 0 passes;
- that the project is safe.

| Field | |
|---|---|
| `commit` | what was tested |
| `testedAt` | the day, in UTC |
| `about` | what was tested, in the words of whoever asked for the test |
| `reading` | what they concluded, in their words |
| `projectFolder` | the folder that was tested, when it was not all of the repository |
| `packages` | how many installed packages there were that are not files of the commit itself, by package manager and by what vouches for them |
| `outsideLockfile` | how many of these no lockfile of the commit names |
| `excepted` | how many files were there that nothing vouches for, such as a `.DS_Store` |
| `testFiles` | how many files were put beside the project to test it |
| `enforced` | how strong each limit of the sandbox was. `soft` and `best-effort` can be passed, and `open` and `none` are no limit |
| `by` | the version of the program that wrote the file |
| `record` | the hash of the full record, which stays with whoever ran the test |

What vouches for a package never says that it is safe: `signed`, a signature of its registry; `published`, its registry's word on the day it was asked;
`git-commit`, the commit that the lockfile names; `locked`, the lockfile of this repository alone.

The project's own `.git` and what came with the system image were not compared with anything.

[Declarations](https://github.com/entelekheia-ai/explosive-sandbox/blob/v{version}/docs/reference/certificate.md) has the rules, and how to check a file.
