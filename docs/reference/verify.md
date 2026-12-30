# Verifying a run

`verify` compares the files a run started from with a git commit, and its installed packages with what vouches for them.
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
`manager` of a reason, and `vouched`, which counts them by [what vouches for them](#what-vouches-for-a-package). Its
`result`, and the exit code, is one of:

| `result` | Exit | |
|---|---|---|
| `verified` | 0 | every file of the project is the commit's or of a package that something vouches for, except those the first line names, and every tracked one was there |
| `differs` | 1 | a tracked file is missing or not the commit's, or a package was altered or is not the one its registry or host has |
| none | 2 | there is no answer: the run or the commit is not there, no command ran, or no list of files was kept |
| `unconfirmed` | 3 | nothing differs, and some of what the run had could not be compared: built output, a file never committed, a submodule, or a package with no proof |

`run --verify` compares the run with its own commit once it has ended and let go of its place in the queue, and prints
the answer as a second JSON object, on a line of its own; without the option there is only the first. The verdict and
the exit code stay those of the run, and the time it takes is not the run's. Over MCP it is `"verify": true` in
`sandbox_run`, and the answer is `verification` beside the verdict.

## Answers that are kept

Answers are kept, by either way of asking, in `journal/verifications.jsonl`: the result, the sentence, the reasons and
counts, `vouched`, the commit, when, by which version, and whether it was `--offline`. `status` shows one for each run,
of those about its own commit: the last that `differs`, else the last that was `verified` with the network, else the last
`verified`, else the last that could not tell. So one that found a contradiction is not hidden by a later one that asked nobody. An answer about another
commit is kept, and stands for nothing. None shown means that nobody asked, or that the answer was rotated out. Asking
again adds an answer, and the run's own line is never written again. When the run leaves the journal its answers are
shown no more. A run with no commit and a `secure` one have no answer, and why is kept.

## In the app

A run's view has two parts: "What happened", which is the verdict, and "What ran".

| "What ran" says | When |
|---|---|
| not checked yet | nobody asked |
| `verified`, `differs` or `unconfirmed`, with what is [let through](#what-is-let-through), the folders that were left out of the run, and whether a registry was asked beside the word; then when, against which commit and by which version, the reasons, and what vouches for the packages of each manager | an answer [stands](#answers-that-are-kept) |
| no answer, and why | the one that stands says so |
| checked only against another commit | every answer kept is about another one |
| cannot be checked, and why | the run was refused or `secure`, was in no commit, or its files were not read whole |

Before an answer the packages are counted as the run found them: the same as in the cache of their package manager, or not. That proves nothing. A result, a
reason, a step or a package manager of a later version is shown by its name and a neutral mark, but for a result that this version cannot read, which is no answer. The lists of
runs show the result alone, and nothing for a run nobody checked.

**Verify** runs `explosive-sandbox verify` on the run's own commit and folder. An answer made in a terminal meanwhile shows by itself. The first time, before
anything is asked, the app says what is sent and to whom, and you choose: ask the registries and the git hosts, or stay offline. The choice is kept and can be changed
beside the button. It is the app's alone: the command and the policy have their own. Under `"verifyNetwork": "never"` every check is offline and nothing is asked. "Stop" ends a check, and so does
quitting the app.

## Tracked files

`verify` runs no `git`, checks nothing out and obeys no configuration. A file that git converts on checkout, by line
endings or large-file storage, is one that differs. A folder in which nothing was tracked is recorded as one: the
answer does not say which file in it is new.

Two forms of a repository are not read, and the answer says which: one that names its objects by SHA-256, and one that
keeps its references in reftables. In the second, `--commit` with the full name of a commit works. There git does not go by its `HEAD` file: whoever
changes that one, in the `.git` that is not covered, chooses the commit `HEAD` stands for. The answer names the commit it used.

## Test files

What the spec's `files` puts under `.explosive-sandbox/tests/` is there to test the project and is no part of it. It leaves a run `verified`, and the
first line, the field `testFiles`, the kept answer and `status` say how many there were:

```text
verified, with 1 test file beside the project: every file of the project is the commit's.
```

`verified` says nothing of what a test file does: it can change how the project behaves by what it runs and writes. Only that place counts:

| A file from `files` | |
|---|---|
| under `.explosive-sandbox/tests/` | a test file; the run is refused when the project has anything at that place, in any letter case |
| under a `.git`, in any letter case | refused, as is a `cwd` there |
| anywhere else | a file of the project: `differs` over a tracked one, `unconfirmed` where the commit has none |

A run with so many files that [whole folders stand for them](#large-projects) is `unconfirmed` with test files as without. With `--commit`, a path that the
commit asked for tracks and a test file was at differs.

## What vouches for a package

Each installed package has the highest step of this scale that was proved, and the first line counts them, as in
`verified, packages: 117 npm signed, 25 npm locked, their signatures not asked: …`:

| Step | It means | npm, pnpm | cargo | Swift |
|---|---|---|---|---|
| `signed` | its registry published this under that name, by a signature | yes | crates.io signs nothing | its hosts sign nothing |
| `published` | its registry or host says, asked now, that this is what it has under that name | the signature comes with the same answer | yes | yes |
| `git-commit` | this is what a repository has at the commit that the lockfile names | they install none | a crate from git has no step | yes |
| `locked` | a lockfile of the project's commit has this archive's hash for this package | yes | yes | it has no archives |

Any step leaves a run `verified`, unless something contradicts the package. `vouched` has two words more: `contradicted`, for one
that was altered or that its registry signed another of, which makes the run `differs` whatever else vouches; and
`none`, which leaves it `unconfirmed`.

**No step says that a package is safe.** `signed` says that it is the registry's, and `locked` only that the project's commit
names it: nobody outside the project vouches for that one, and a project can name a bad one.

**`published`** is what a registry that signs nothing says as `verify` asks it: the hash of the archive it has under that name and version. A package that is not that
archive makes the run `differs`, whatever the lockfile says. An earlier answer in a cache counts for nothing. A version that the registry
has withdrawn is still what it published: it keeps its step, and the `summary` and `signatures.<manager>.withdrawn` say so.

**`locked`** is proved as the run starts: every file of the package is that of the archive with the lockfile's hash, which has to be in
the cache of its package manager on this machine. `verify` then looks whether that lockfile is, to the last byte, the one the commit has. A run with no
commit has none locked. The lockfile stands in only for a registry that nobody asked or that did not answer: when one was
asked and names no archive for that version (`no-version`: it has none, or refuses), gives an answer over 16 MiB (`too-large`), comes after others that took the 256 MiB there are for all
answers (`no-room`), has no signature though it signs, or gives a signature that does not hold or is by a key this version does
not know, it does not make up for that. Nor does it when npm's cache has such a signature.

**`git-commit`** is to a folder of a commit what `locked` is to an archive, by the same rules: the files have to be those of the commit that the lockfile names, and that
commit has to be in the cache of the package manager on this machine.

The lockfile is the nearest one above the outermost folder that holds the package: a `node_modules`, the folder of vendored crates, or `.build`. It names nothing when

- it is not tracked, was changed, is a link, or is inside a package;
- there is an `npm-shrinkwrap.json` beside it, or a lockfile further up in the project that says another thing of the package, cannot be read, or
  has the lockfile's folder as a workspace, as npm and pnpm write it;
- its entry for the package has no SHA-512, or an address in git or a folder;
- it is pnpm's, is not beside the packages and does not have their folder among its `importers`, or does not have the package among its `snapshots`;
- it is not in the form that its package manager writes: a folder or a key is there twice, or a text could be taken for an entry.

Packages that came inside another's archive and those that pnpm patches are not named by it either.

`locked` is decided from the lockfiles alone. It does not say that `npm install` would give the same today: settings, hooks,
`package.json` and the version of the package manager can make it pass over a lockfile. So an old lockfile left in the commit still names its packages for its
own folder. Delete one that is no longer used.

`outsideLockfile` counts the signed and the published packages that the commit's lockfile does not name. They are their registry's, and not what the commit
asked for. It changes no result.

### npm and pnpm

npm's registry signs the name, the version and the hash of every archive it publishes. `verify` checks that signature
with npm's keys, which are in this program, takes the signed archive from npm's cache on this machine or else from the
registry, and compares its files with those the run had.

- *Different* is `packages-altered` when the run found files that are not those of the archive the lockfile names, with what
  differs, and `packages-not-signed` when they are not those of the signed one. `signatures.npm.otherInCache` counts
  those that came so from npm's cache. A package that changes itself as it is installed and one changed by `pnpm patch` are
  different too. `esbuild` is the exception: it puts the program of its package for the machine in the place of a file
  of its own, and is signed when that file is the one in the signed package, which the `summary` names. With that file in it, it
  has no step while the network is off.
- *Without a step*, `packages-unproven`, the `summary` says why, as no signature or no answer and no archive at hand. An empty folder that
  a package was not published with is a path that is nobody's, where its archive was not at hand as the run started.
- A package **from another registry**, or of a project whose `.npmrc` sets one, names another file of settings, was masked or cannot be read, can be `locked`. Nobody is asked about it, with the network or
  without, since its name can be private; only one whose archive npm's cache has as the public registry's is asked about all the same. A registry for one scope,
  `@scope:registry`, does not count as another. The first line says so: `25 npm locked, their registry not asked, since the project's .npmrc sets another`, or `no
  host may be asked about them`. npm's signatures that are in its cache on this machine already are held against it, and so is what npm signed, asked about the same package in another folder, where the
  lockfile has the same public address for both. If there is none, and npm signed another package under that name and version, this does not find it.
- pnpm keeps files and no archives. Its packages are `signed` with the network, and without it `locked` only when npm's cache has
  the archive.
- An `esbuild` from npm whose package for the machine comes from another registry is `differs`: nobody can say whose the program in it is.
- Packages of yarn and bun have a step only where a `package-lock.json` or a `pnpm-lock.yaml` names them.

Names and versions are what the packages declare. A workspace is as good as its folder in the commit, and as
the [test files](#test-files) in it when that folder is `.explosive-sandbox`.

An altered package is told when the commit's lockfile names it for its folder and its archive is in the package manager's cache on this machine, also when the altered files are in the commit.
Without the archive there is nothing to compare committed files with, and nobody is asked about them: they are the commit's. cargo downloads none for a project whose vendored crates are
committed, so a machine that only built such a project may lack them. Who writes the commit can make a dependency
into files of the project: moved elsewhere, under another name, or with its hash taken out of the lockfile. `verify` then says that every file is the commit's,
which is so. What a commit has is for a review of the commit.

### cargo

Crates are compared when they are in the project's folder, as `cargo vendor` puts them. cargo keeps them elsewhere by default, where a run
offline does not find them. Put them there, and tell cargo so with `--config`, which leaves no file in the project:

```sh
cargo vendor --locked vendor
cargo test --frozen --config 'source.crates-io.replace-with="vendored-sources"' --config 'source.vendored-sources.directory="vendor"'
```

The first is for your machine, and the second for the `argv` of the run. A `.cargo/config.toml` in the place of `--config` is a file of the project like any other: commit it, or the
run is `unconfirmed`.

A folder that holds one with a `.cargo-checksum.json` is one of crates, whatever its name. Each crate is compared with its `.crate` in cargo's cache on this machine, whose hash has to be the one in
`Cargo.lock`. `cargo vendor` leaves some files out and adds that list of checksums: `verify` makes the list anew from the archive and believes nothing in the one that is there. What
versions 1.37 to 1.96 of cargo write is known.

- A crate from git, from a path or with no `checksum` in the lockfile has no step.
- The archive is the one with the lockfile's hash, from whichever registry cargo keeps it.
- A crate as an archive that crates.io does not have under that name and version `differs`, whatever the lockfile says.
- What is not told of an altered crate that is in the commit: one that lies right in the project's root; one below a nearer `Cargo.lock` that does not name that very archive, though cargo goes by one
  further up; one that `Cargo.lock` has under one name and version from two registries; and one of a `Cargo.lock` that is a link or in a form that cargo does not write, as with CRLF at the ends of its lines. Such a run is `verified`, since its files are the commit's. Where the crates are not in
  the commit it is `unconfirmed`.

### Swift

Packages are compared where `swift package resolve` puts them, `.build/checkouts`. Resolve them on your machine; then a run without a network can build and test with them:

```sh
swift package --disable-experimental-prebuilts resolve
swift test
```

The first is for your machine, and the second for the `argv` of the run. The option matters where a package uses `swift-syntax`: without it SwiftPM on a Mac also fetches that library compiled, and
nothing vouches for it.

Each clone is held against the commit that `Package.resolved` names, read in SwiftPM's cache on this machine, `~/Library/Caches/org.swift.swiftpm`. No `git` runs, and every object is hashed again.

- `git-commit` needs a `Package.resolved` in the project's commit. Many libraries keep it out: their packages have a step only when their host is asked.
- `published` is the commit of the version's tag, as the host of the package's address has it now. A tag that leads to another commit since makes the run `differs`.
- SwiftPM's cache can have the version's tag at another commit than `Package.resolved` names, which is not told while the host is not asked.
- A package at a branch or at a commit has no version. Its host is not asked, and `git-commit` is its highest step.
- A package at an address that is not plain `https://`, as over SSH, has no step. Nor has one with a submodule, whose files the commit does not name; what differs elsewhere in it is told.
- A file that git changes as it writes it, by line endings or large-file storage, makes the package an altered one.
- What SwiftPM keeps beside the clones is let through when it is what SwiftPM writes: `workspace-state.json` when it says no more than `Package.resolved` does, `.lock` when it is the number of a process, and
  two short files that are always the same. **What a build left in `.build` is a file like any other**, and leaves the run `unconfirmed`. Start from a `.build` that only `resolve` wrote, or have the policy's `masks`
  take the rest out.

**Two things are left out of what the run has**, since a build does not need them and settings in them can start programs: the `.git` of each clone, and `.build/repositories`. They stay in your project,
and `verified` says nothing of them. The first line says how many: `verified, 2 paths a build does not need left out, packages: 1 swift git-commit, …`, and the run's record has it as `unneeded`. Each of the
two goes whole or not at all. The `.git` folders go when every folder of `checkouts` that has one is a clone that `Package.resolved` names, and `repositories` when it has nothing but the bare repositories
that SwiftPM keeps there. Both stay in a project that takes over 5 seconds to look through, in one with a folder that cannot be read, and in one with so many files and so many `.build` folders that to
compare them all would hold up the run; fewer than four `.build` folders are never too many. Where something stays the run is `unconfirmed`, and the first line says what can be the reason.

A folder is SwiftPM's when it is the `.build` right beside a `Package.swift`, or when its `checkouts` has a package that `Package.resolved` names, whatever its own name is. In any other, files with the
names of SwiftPM's are files like any other.

Checked with Swift 6.4 in Linux containers, for packages of source, macros and build plugins. Not checked: the native backend, packages that bring a compiled library, and plugins that run `git`.

Where the folders of two package managers lie in each other, a package belongs to the manager of the outermost package it is in. One that could not be compared with anything gives way to
one in it that could.

## What is asked of the network

Runs ask nothing. `verify` asks these, and no other:

| | For | It is told |
|---|---|---|
| `registry.npmjs.org` | the signatures and the archives that npm's cache does not have | the names and versions of those packages |
| `index.crates.io` | the hash of each version, always | the names of the crates |
| `static.crates.io` | an archive that cargo's cache does not have | the names and versions of those crates |
| the host of each Swift package's address, as `github.com` | the commit of each version's tag, always | the address of the repository |

An archive is read and thrown away: nothing is installed, kept or run. A registry is asked only about packages known to come from there:

- by npm, when its lockfile has that address for the package, and no `.npmrc` of the project sets another registry, names another file of
  settings, was masked or cannot be read; and also then when npm's cache has the archive as that registry's;
- by pnpm, when `node_modules/.modules.yaml` names the public registry for it, which versions to 11.22 write at each
  install, or when pnpm's cache on this machine has the public registry's own word on the same archive;
- by cargo, when `Cargo.lock` has it from crates.io **and** cargo's own index of `sparse+https://index.crates.io/` on this machine, as cargo 1.68 and later keep it, has that name and version: cargo asked for it before. A mirror has an index of its own, which is no
  evidence;
- by SwiftPM, when its cache on this machine has the repository made from that address: SwiftPM asked for it before. No credential is sent and no redirect followed. So
  the host of a private repository gives no answer, and the lockfile vouches for the package as if nobody had been asked. No commit is fetched.

Any other could be private, and is told to no one. Two cases escape: a private package installed by pnpm to 11.22 before its
registry was taken out of the settings, and a registry of yours, set outside the project, that gives npm public addresses
for private packages. Use `--offline` for these. After pnpm's cache is emptied, what later versions installed is not asked
about until the next install that asks the registry.

No proxy is used. `--offline` asks nothing: a package is then `signed` by what npm's cache has, else `locked`, else without a step.

The policy has the last word on it, `verifyNetwork`: `ask`, the default, for which a command of yours may use the network,
one asked for in Claude Code may once you say yes, and one asked for over MCP is offline; `allow`; and `never`, which keeps
every comparison offline. The answer says that
it was offline, and why. Versions up to 0.2.0 refuse every run of a policy with this key: restart the sessions that
still use one before you write it.

## What is let through

What npm and pnpm put beside the packages, links to them and to their commands and the scripts pnpm writes for these,
is checked one by one when it runs, and one that is not theirs is a file like any other. Two kinds of file leave a run
`verified` with nothing to vouch for them, and the first line names them, as in `verified, packages: 117 npm signed, except 2 files not checked, .package-lock.json in "node_modules", react@19.0.0 + .DS_Store: …`:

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

A run is recorded with no list, and has no answer, when over 64 lockfiles of one package manager govern packages, or they have more than 32 MiB together: which one speaks for a package
would not be known.

## What this does not prove

- The project's own `.git` is not covered, although the run could read it.
- Nothing signs the record.
- In a folder that is recorded as one, a package that was altered is told by the run's counts alone, and the run's identifier
  does not cover those. The identifier covers the folder's hash.
