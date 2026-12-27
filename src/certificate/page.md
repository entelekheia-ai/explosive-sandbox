# Tested in a sandbox

This project is tested in [explosive-sandbox](https://github.com/entelekheia-ai/explosive-sandbox).
Each test runs on a separate copy of the code, under the limits that its declaration lists.
Every file in `journal/` is the declaration of one test that passed.

## What a declaration tells you

- **The exact code.** `commit` is the version that was tested. The project's files were compared with it.
- **The dependencies.** `packages` counts the installed packages and says what vouches for each one:
  its registry's signature, or the lockfile in this repository, for example.
- **The conditions.** `enforced` lists each limit and how strongly it was applied.
- **The result.** `about` says what was tested, and `reading` what the author concluded.

## Check it yourself

1. Look up the commit in this repository's history.
2. Ask the author for the full record: the command, what it printed and, when they were kept, the test files.
   `record` is its SHA-256 fingerprint, so you can tell that you got the original.
3. Put the record's folder in `certificates/` of your explosive-sandbox data directory, and run
   `explosive-sandbox certificate check <file> --repo .` to compare the two.

## How to read a pass

A pass means that the test command finished with exit code 0 on that commit. Each declaration is a statement
by the person who ran the test, in the same way as a changelog entry. The test itself stays private,
so that a security test does not become a recipe for an attack.

[Every field explained](https://github.com/entelekheia-ai/explosive-sandbox/blob/v{version}/docs/reference/certificate.md)
