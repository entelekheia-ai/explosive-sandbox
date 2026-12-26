# Verifying a run

`verify` compares the files a run started from with a git commit, and its npm packages with npm's signatures.
`run --verify` does the same as a run ends. The [README](../../README.md#what-ran-and-what-happened) says what the
answer is for; this page has the rules.

## Asking

```sh
explosive-sandbox verify --run <localName> --repo <project> --commit HEAD
```

`--run` takes the `localName` that `status` shows, or the run's identifier. `--repo` is the folder that ran, in a
checkout with both the commit asked for and the one the project was at. `--commit` takes `HEAD`, a branch, a tag or an
object name; without it, the commit is the one the run started from. The answer is JSON. Its `summary` opens with the
reasons, how many of each and where, `reasons` has the same in fields, and the lists have the paths. What is said of
packages is under the name of their package manager, which is `npm` for pnpm's too: `packages` and `signatures`, the
`manager` of a reason, and `vouched`, which counts those that are `signed`, those that are `contradicted`, altered or not
the signed ones, and those with `none`, nothing to vouch for them. Its `result`, and the exit code, is one of:

| `result` | Exit | |
|---|---|---|
| `verified` | 0 | every file the run had is the commit's or of a package npm signed, except those the first line names, and every tracked one was there |
| `differs` | 1 | a tracked file is missing or not the commit's, or an npm package was altered or is not the one npm signed |
| none | 2 | there is no answer: the run or the commit is not there, no command ran, or no list of files was kept |
| `unconfirmed` | 3 | nothing differs, and some of what the run had could not be compared: built output, a file never committed, a submodule, or a package with no proof |

`run --verify` compares the run with its own commit once it has ended and let go of its place in the queue, and prints
the answer as a second JSON object, on a line of its own; without the option there is only the first. The verdict and
the exit code stay those of the run, and the time it takes is not the run's. Over MCP it is `"verify": true` in
`sandbox_run`, and the answer is `verification` beside the verdict.

## Answers that are kept

Answers are kept, by either way of asking, in `journal/verifications.jsonl`: the result, the sentence, the reasons and
counts, `vouched`, the commit, when, by which version, and whether it was `--offline`. `status` shows one for each run: the last
that found it `verified` or `differs` from its own commit, else the last that could not tell. An answer about another
commit is kept, and stands for nothing. None shown means that nobody asked, or that the answer was rotated out. Asking
again adds an answer, and the run's own line is never written again. When the run leaves the journal its answers are
shown no more. A run with no commit and a `secure` one have no answer, and why is kept.

## Tracked files

`verify` runs no `git`, checks nothing out and obeys no configuration. A file that git converts on checkout, by line
endings or large-file storage, is one that differs. A folder in which nothing was tracked is recorded as one: the
answer does not say which file in it is new.

Two forms of a repository are not read, and the answer says which: one that names its objects by SHA-256, and one that
keeps its references in reftables. In the second, `--commit` with the full name of a commit works. There git does not go by its `HEAD` file: whoever
changes that one, in the `.git` that is not covered, chooses the commit `HEAD` stands for. The answer names the commit it used.

## npm packages

Packages installed by npm or pnpm are checked. npm's registry signs the name, the version and the hash of every
archive it publishes. `verify` checks that signature with npm's keys, which are in this program, takes the signed
archive from npm's cache on this machine or else from the registry, and compares its files with those the run had. A
package is one of three things:

- *signed*: every file is that of the archive npm signed, and there is no other;
- *different*: `packages-altered` when the run found files that are not those of the archive in npm's cache, with what
  differs; `packages-not-signed` when they are not those of the signed one. `signatures.npm.otherInCache` counts
  those that came so from npm's cache. A package that changes itself as it is installed and one changed by `pnpm patch` are
  different too. `esbuild` is the exception: it puts the program of its package for the machine in the place of a file
  of its own, and is signed when that file is the one in the signed package, which the `summary` names;
- *without proof*: the `summary` says why, as no signature, no answer, or a package not known to come from the public
  registry. Packages of yarn and bun always are.

A signature says that npm published the package, not that the package is safe. Names and versions are what the
packages declare. A workspace is as good as its folder in the commit.

## What is asked of the network

Runs ask nothing. `verify` asks `registry.npmjs.org`, and no other, for the signatures and the archives that npm's
cache does not have. An archive is read and thrown away: nothing is installed, kept or run. This tells npm the names
and versions of those packages. It asks only about packages known to come from there:

- by npm, when its lockfile has that address for the package;
- by pnpm, when `node_modules/.modules.yaml` names the public registry for it, which versions to 11.22 write at each
  install, or when pnpm's cache on this machine has the public registry's own word on the same archive.

Any other could be private, and is told to no one. Two cases escape: a private package installed by pnpm to 11.22 before its
registry was taken out of the settings, and a registry of yours, set outside the project, that gives npm public addresses
for private packages. Use `--offline` for these. After pnpm's cache is emptied, what later versions installed is without
proof until the next install that asks the registry.

No proxy is used. `--offline` asks nothing, and leaves without proof what npm's cache does not prove.

The policy has the last word on it, `verifyNetwork`: `allow`, the default; `never`, which keeps every comparison
offline; and `ask`, for which one asked for over MCP is offline, and a command of yours is not. The answer says that
it was offline, and why. Versions up to 0.2.0 refuse every run of a policy with this key: restart the sessions that
still use one before you write it.

## What is let through

What npm and pnpm put beside the packages, links to them and to their commands and the scripts pnpm writes for these,
is checked one by one when it runs, and one that is not theirs is a file like any other. Two kinds of file leave a run
`verified` with nothing to vouch for them, and the first line names them, as in `verified, except 2 files not checked, .package-lock.json in "node_modules", react@19.0.0 + .DS_Store: …`:

- a `.DS_Store` that starts as Finder writes it;
- what npm and pnpm keep of what they installed, whatever it holds: `.package-lock.json`, `.modules.yaml`,
  `.package-map.json`, `.pnpm-workspace-state.json` and `.pnpm-workspace-state-v1.json` in a `node_modules`, and
  `.pnpm/lock.yaml`.

Neither may be executable, and their hashes are in the run's list. `.package-map.json` can send a package's name to another
folder, and Node reads it only when pnpm's settings turn that on. A script that runs every hidden file it finds would
run them too.

The scripts are known as pnpm 10.0 to 12.30 writes them. One of a version that writes them otherwise is a file like any
other, and leaves the run `unconfirmed`.

## Large projects

The list of a run has a bound of 512 KiB, some 2,000 installed packages. Past it whole folders stand for what is in
them, which `verify` cannot open: such a run is `unconfirmed`, and the `summary` says so.

## What this does not prove

- The project's own `.git` is not covered, although the run could read it.
- Nothing signs the record.
- In a folder that is recorded as one, a package that was altered is told by the run's counts alone, and the run's identifier
  does not cover those. The identifier covers the folder's hash.
