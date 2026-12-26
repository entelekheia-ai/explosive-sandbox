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

# Task: the engine, with npm and pnpm

| Field | Value |
|---|---|
| Status | Done |
| Created | 2026-12-26 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-010](../plans/010-an-engine-for-installed-packages.md), Track 1 |

---

## Context

`src/packages.rs` finds npm's packages, reads their archives and compares; `src/signed.rs` proves the archives; `src/compose.rs` and
`src/verify.rs` name npm in their own rules and sentences. This track parts what is common from what is npm's, and gives the record and
the answers their form by package manager. It changes no answer.

Done means the acceptance of the plan's Track 1: the tests of npm and pnpm pass with their expectations changed in the names of fields
alone; three real projects give the same answers and counts before and after, online and offline, in no more time; a package that npm's
signature contradicts is `differs`, by a test; the status shows the counts and no name; a second adapter, made up in the tests and shaped
as cargo, is one module and one line; and the battery of hostile cases passes on both.

Gate, one command each: `cargo test --workspace`; `cargo clippy --workspace --all-targets`; `cargo fmt --check`;
`cargo test --features integration --bin explosive-sandbox` and each `--test <name>` but `container_service`; `./scripts/check.sh`.
Every cargo command runs with `CARGO_INCREMENTAL=0` and the one `target/` of the checkout.

## The contract

### Modules

| Module | Holds |
|---|---|
| `src/packages.rs` | the engine: the types and the trait below, the list of the adapters, finding whose a folder is, comparing, `Standing` |
| `src/packages/archive.rs` | reading an archive within bounds |
| `src/packages/commit.rs` | a commit's object: hashed again, and its tree |
| `src/packages/cache.rs` | reading a file of a cache of the user's within bounds, with no link followed |
| `src/packages/npm.rs` | npm's and pnpm's adapter: the lockfile, the settings, what is beside the packages, the doubts, npm's cache, `esbuild` |
| `src/packages/npm/pnpm.rs` | what `src/pnpm.rs` has |
| `src/packages/npm/signatures.rs` | npm's keys, addresses, and how its answers and its cache are read |
| `src/signed.rs` | proving by a signature: asking within bounds, checking with a key, comparing with the signed archive. No name of npm's |

`src/main.rs` changes in its `mod` lines alone; `verify::of_user`, `verify::Offline`, `verify::Asker` and `verify::kept_offline` keep their
signatures.

### The trait

Names and small shapes may move as the code asks; the rules under it may not.

```rust
pub(crate) trait Adapter: Sync {
    /// Its name as a type of Package URL: the members, the record and the answers go by it.
    fn name(&self) -> &'static str;
    /// The file of a package that a member names it by.
    fn manifest(&self) -> &'static str;
    /// The folders of the user's caches it asks for files of, by its own order.
    fn caches(&self) -> Vec<Option<PathBuf>>;
    /// Whether this can be the name and the version of a package: what is not is never put in an address or a sentence.
    fn is_package(&self, package: &Package) -> bool;
    /// The outermost folders that hold packages.
    fn tops(&self, look: &Look) -> Vec<String>;
    /// What is known of the packages in them. `look` has nothing that is in the folder of another adapter's.
    fn project<'a>(&'a self, look: &'a Look<'a>) -> Result<Box<dyn Project + 'a>, Incomplete>;
    /// What the tool makes of an archive as it installs it, in each way it can. The first is compared file by file.
    fn layouts(&self, archive: &Archive) -> Vec<Layout>;
    /// Whether the file at `path` is a list the tool keeps for itself, let through and named.
    fn is_own_list(&self, _path: &str, _kind: Kind) -> bool { false }
    /// Whether `folder` is one where whatever is there can be run by its name: nothing is let through in it.
    fn is_commands(&self, _folder: &str) -> bool { false }
    /// The one file of a package that is taken from another as it is installed.
    fn swap(&self) -> Option<&'static Swap> { None }
    /// Who can be asked about its packages, whether it signs them or not.
    fn host(&self) -> Option<&dyn Host> { None }
}

pub(crate) trait Project: Sync {
    /// The folders of the packages.
    fn packages(&self) -> Vec<String>;
    /// Whether the folder at `path` holds packages and is none.
    fn holds(&self, path: &str) -> bool;
    /// The name of the folder in a package that holds others.
    fn nested(&self) -> Option<&'static str>;
    fn beside(&self, packages: &…, late: …) -> Result<Beside, Incomplete>;
    fn settings(&self) -> Vec<&'static str>;
    /// What the project and the caches say of the package at `folder`. A claim, whatever it says.
    fn claim(&self, folder: &str) -> Claim;
}

pub(crate) struct Claim {
    pub declared: Option<Package>,          // by its manifest
    pub lockfile: Option<Package>,          // by the lockfile
    /// The package as its host may be asked about it, or why it may not: the evidence that the package manager of this machine
    /// asked that host for it before is read here, as the run starts.
    pub ask: Result<Package, NotAsked>,
    pub doubts: Vec<PackageDoubt>,
    pub reference: Option<Reference>,
}
pub(crate) enum Reference {
    Archive { package: Package, at: Place, hash: Hash, integrity: String },
    Commit { package: Package, object: Place, name: Id },
}
pub(crate) enum Hash { Sha512([u8; 64]), Sha256([u8; 32]) }
/// A file the engine opens: in the stage, or below the nth of `Adapter::caches`.
pub(crate) enum Place { Stage(String), Cache(usize, String) }

/// Why no host is asked about a package.
pub(crate) enum NotAsked { NoEvidence, Elsewhere, NoName }

pub(crate) trait Host: Sync {
    /// The keys it signs with; none for a host that does not sign.
    fn keys(&self) -> &[(&str, &str)];
    /// Where its word on a package is, and the archive.
    fn word_at(&self, package: &Package) -> Address;
    fn archive_at(&self, package: &Package) -> Address;
    /// Its word, of the answer: JSON for npm, and other text for others.
    fn word(&self, package: &Package, answer: …) -> Option<Word>;
    fn cached_word(&self, caches: &Files, package: &Package) -> Option<Word>;
    fn cached_archive(&self, caches: &Files, hash: &Hash) -> Option<Place>;
    fn cached_as(&self, caches: &Files, package: &Package) -> Option<Hash>;
}
/// An address over HTTPS. The host can be another for each package, as for git's hosts.
pub(crate) struct Address { host: String, path: String }
/// What a host says of a version.
pub(crate) struct Word { reference: Hash, signed: Option<Signed>, withdrawn: bool }
pub(crate) struct Signed { message: String, signatures: Vec<(String, String)> }
```

- **An adapter gives no answer.** `Standing` and `Proof` are made in the engine alone, their constructors private to it by the module.
  An adapter opens no file, follows no path and starts no process: `Look` and `Files` give it text within a bound.
- **All it returns is checked again.** A folder is one of the stage, below one of its own `tops`, and in none of another adapter's; a `Place` has
  no `..`, no empty step and does not start with a slash; an address has a plain host's name, no port and no user, and
  only plain characters; a package's name is `is_package` before it is in an address or a sentence.
- **A package belongs to the adapter of the outermost top that holds it.** Tops are gathered from all, one that is in another's is dropped,
  and one that two name is the first adapter's. So what a vendored crate has in a `node_modules` is the crate's, and the other way round.
- **An archive** gives for each file its path, git's hash, whether it is executable and for whom, its first bytes, and what the adapter asked
  for: its SHA-256, its hash with the first line's `\r` taken off, or its text when it is one of a few named and small. A `Layout` can drop and
  rename files and add one made of bytes, which the engine hashes.
- **A cache gives no step.** It is where an archive is taken from, once hashed, and the evidence that a host may be asked. Only a signature by a
  key held here makes a cached word count; one with none has to be asked again.
- **The entries of a stage come to the engine at one place**, where what is another adapter's, and git's, is left out. A later plan leaves out
  one more folder there.
- **The list of the adapters is a parameter**, `Managers`, with the caches of each: the stage and `verify` take it, and only the user's entry
  points build the real one. Nothing for tests is in the real list.
- The one place that names all adapters is one array in `src/packages.rs`.
- `compose.rs` and `verify.rs` have, at the end, no `npm`, `pnpm`, `node_modules`, `package.json` or `.bin` outside of comments and tests.

### The record

- `data.packages` is a map from the manager's name to what `PackagesFound` has today, with `npmrc` renamed to `settings`, a list of short words
  the adapter gives. `Verification.signed` becomes `vouched`: by manager, then by step, a count (`{"npm": {"signed": 3}}`), with those that are contradicted and those
  without a step beside the steps. The status's short form of an answer has it too.
- `VerifyReason` and a reason of the report get `manager`, absent for one that is of no manager. `packages-altered`, `packages-not-signed`,
  `packages-unproven` and `workspaces-unknown` have it, one reason for each manager. The sentences say the manager's name as they say npm's today.
- The report's `signatures` is by manager too.
- **What can better an answer is in the members.** Each member of a package that is not a `pkg:` has `manager=<name>`. One without it is
  refused, as any form that is not known. A name this version does not know is counted as without proof, under that name, and never asked
  about. The counts in `data` can worsen an answer and never better it.
- A manager's name in a record is a letter and then letters, digits, `.`, `-` or `+`, all lower case, 32 at most.
- `status` shows, below a name of that form, numbers and `settings` that are words of that form; anything else below it goes, and is told as
  `clipped`. `secure` takes the lists out of every manager's part.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The engine, the trait and npm's adapter, with the same answers | L |
| 2 | P0 | The record, the answers, the status and `secure` by manager | M |
| 3 | P0 | The adapters made up for the tests, the battery, and the package that npm contradicts | M |
| 4 | P0 | The measurement after, the security review, the documents | M |

## Implementation order

- [x] P0 — the answers of three real projects before, with the caches held still: 12 comparisons, clean and with a package changed that the cache
      confirms, online and offline
- [x] P0 — item 1. Delegable: may touch `src/packages*`, `src/pnpm*`, `src/signed*`, `src/compose.rs`, `src/verify.rs`, `src/stage.rs`, `src/run.rs`,
      `src/testkit.rs`, the tests beside them and the `mod` lines of `src/main.rs`; may not change what a test expects
- [x] P0 — item 2. Delegable: the same and `crates/core/src/state.rs`, `status.rs`, `run_data.rs`, `tests/`
- [x] P0 — item 3. Delegable to an agent that wrote neither: tests alone, and what they find comes back
- [x] P0 — item 4. This session

## Surprises & Discoveries

- Observation: the first measurement had no package that is `altered`: the file changed was of a package whose archive the cache lacks.
  Evidence: every offline comparison of a changed project was `unconfirmed`. The one now changed is one the cache confirms.

### Item 1: rulings of the implementer (Claude, a ruling of the run, not a maintainer decision)

- Ruling: `Standing` and `Installed` are in `src/packages/compare.rs`, not in `src/packages.rs`, and `Proof` stays in `src/signed.rs`; each is a struct with a
  private field around an enum anyone can read (`Compared`, `Proved`) — `packages::npm` is a child of `packages`, and a child sees all that is private in
  its parent — wrong, it costs a move of one module.
- Ruling: the trait has `Adapter::wants` and `Project::named`, which the contract does not — an archive is read once, so what is asked of it is said
  before; and the file of `esbuild` is looked for by the names of folders, which only npm has. `Project::beside` gets the folders that passed the
  checks. `Host::cached_archive` has no `caches`, since it names a place and reads nothing. An address is made in a module of its own,
  `src/packages/address.rs`. The reason in `NotAsked` is given by npm and read by nobody yet — small changes of a private trait.
- Ruling: `Word::reference` is an `Option<Hash>` — a word whose hash is of no known kind and whose signature does not hold is `bad-signature` today,
  and without the option it would be `no-signature` — one `ok_or` in the engine.
- Ruling: an address that is not plain counts as `no-signature`, and has no `?` — nothing npm asks for has one — Swift's `info/refs?service=…` needs the check
  in `src/packages/address.rs` widened by one form.
- Ruling: `prove` takes the packages of all managers at once, with one bound for how many are asked about and for the time to read; hosts are asked
  one manager after the other, and those whose turn comes after two minutes are `out-of-time` — a call for each manager would have multiplied the
  bounds — with one slow host the packages of a later manager stay without proof.
- Ruling: where a member names no manager (`kind=intact` and `kind=claimed`), and for the name in the sentences, `Managers::unnamed` gives the first of the
  list — the record says it only after item 2, which takes that method away — until then a second real adapter would have its claimed packages
  taken for npm's.
- Ruling: `Reference::Commit` takes a commit's object as git keeps a loose one, by zlib; its `integrity` is `git:<name>`; an empty folder in the package is a
  difference, as with an archive — an object in a pack has no place of its own — Track 4 has to add the pack if SwiftPM keeps the commits so.
- Ruling: the commit's tree is compared with the hash the member has, of the package's own files, or with that hash and the `.DS_Store` files
  that are let through, not with the hash of the folder in the stage — a commit can track one, and the stage's hash has what is installed in the package too —
  the member has the hash without them, so Track 4 has to give `verify` both; and one more `.DS_Store` beside one that the commit has is a
  difference.
- Ruling: git's own entries are gone from all that the adapter sees. Before, a link in `.git` was followed to a command, and a file
  `.git/…/node_modules/@esbuild/…/bin/esbuild` could excuse a changed `esbuild` as `claimed` — this can only turn such a case to `altered` or to a
  file of the project, never the other way — a project with a package in its `.git` gets another answer than before.
- Ruling: the file taken from another package is tried on all three layouts and not on two — the third differs from the second only in commands, and
  `esbuild` has no command but that file — none known.
- Ruling: a package of a manager with no host is `no-signature` — there is no step for it yet — Track 2 decides.
- Observation: `AGENTS.md:14` and `scripts/pnpm-scripts.py:2,5` name `src/pnpm.rs`, which is `src/packages/npm/pnpm.rs` now. Neither was in the write set of item 1.
- Observation: the answers of several addresses come from one `curl`, parted by a line with the status. A line of three digits alone in an answer would be
  read as one, and move those after it. npm's answers are one line of JSON; Tracks 3 and 4 read other text, and need another mark.
- Observation: `is_own_list` and `is_commands` are asked of every adapter for a path at `verify`, since the record does not say whose folder it is in.

### Item 2: rulings of the implementer (Claude, a ruling of the run, not a maintainer decision)

- Ruling: the form of a manager's name is one function of the core, `state::is_short_word`, and one record speaks of 32 managers at most
  (`state::MAX_MANAGERS`): `verify` refuses more, in the members or in `data.packages`, and `status` shows 32 and tells — each makes a reason, a
  sentence and a key of the brief, which nothing else bounds — wrong, it costs a constant.
- Ruling: `verify` refuses `data.packages` with a key or a word of `settings` that is not of that form — an unknown word of `npmrc` was refused as another
  form, and any list of short words is known now — so the test `what_is_said_of_packages_in_another_form_is_refused` has the word `LATER` where it had
  `later`: a changed expectation that is more than the name of a field.
- Ruling: of a manager this version does not know, the links in `data` are not looked at, so such a link is a file like any other — the list of links is
  the one thing in `data` that can better an answer — a link of a later manager's workspace leaves the run `unconfirmed`, which it is already.
- Ruling: a package of an unknown manager is counted as it is read, also when the commit tracks it as it ran — that is how `unconfirmed` is counted —
  a run whose packages are all committed is then not `verified` by an older version. One that is `altered` stays altered, and is not counted twice.
- Ruling: the folder of a `pkg:` of an unknown manager is its corpus without the last step — its manifest is not known — a manager with a manifest in a
  folder of the package would be read one folder too deep, and be without proof all the same.
- Ruling: the lists share the 64 KiB so: the links of each manager as it would have them alone, in equal parts when those of all do not fit; then what
  is altered of all, what is doubted, and what is loose — with one manager this is exactly the order of before, and a test compares the two —
  none known.
- Ruling: `status` asks the short form of the names of the counts too, so a count of a later version in camel case is removed and told — a name of a
  number is text as well — one word more to choose with care when a count is added.
- Ruling: the brief's `vouched` is empty when the answer is none — an answer of a later version is none here, and its words can mean something else —
  its counts are not shown.
- Ruling: with more than one manager without proof the sentence says `of npm, …; of later, …`, and a package of an unknown manager has words of its own
  — `not known to come from the public registry` would be a guess. `workspaces-unknown` names no manager in the sentence, only in the field, since it named none.
  The sentence that a registry was not asked is one for each manager that has a host.
- Ruling: `vouched` counts a package that the commit tracks as it ran under no word, as `signed` did not — it is the commit's — the counts of `vouched`
  can add up to less than those of `packages`.
- Ruling: the sentence that sends to `packages.alteredList` says `packages.npm.alteredList` — the field moved — none.

- Ruling: the brief has eight words at most for one manager — there are six, and the view does not cut the brief as it cuts an entry — a constant.
- Observation: `tests/provenance.rs`, under the feature `integration`, read `data.packages.unconfirmed`; it reads it below `npm` now, and nobody ran it: the
  gate of item 2 leaves that feature out. No other test under it names a field that changed (`git grep`).
- Observation: `project/plans/007-the-app-is-the-package.md:478` reads `data.packages.intact`, which is below a manager's name now. It was not in the write
  set. No code of the app, the hooks or `crates/ffi` reads a field that changed.

- Observation: after items 1 and 2 the twelve comparisons of the three real projects are the same as before, the whole report and the list of the run, but
  for the names of fields. With the network the time is that of the network: one binary took 7 to 27 s for the same run.

### Item 3: rulings of the implementer (Claude, a ruling of the run, not a maintainer decision)

- Ruling: the battery is `src/packages/tests/battery.rs`, and each manager is a module beside it (`npms.rs`, `crates.rs`, `commits.rs`) and one line in
  `tools()`; it records a run and reads the status by itself — `verify::tests` cannot be seen from there without a change of `src/verify.rs` — some
  twenty lines are there twice.
- Ruling: every case has all the managers in the list, and says besides the answer how many packages were compared and how, the reasons with their
  manager, and `vouched` — a clean run of `crates` and `commits` is `unconfirmed` today, so the answer alone would show nothing for them — Track 2
  changes `Tool::is_vouched` and the answer of `Want::Clean`, and no case.
- Ruling: a folder of packages that is a link, and the folder of one package that is a link, are answered by `other-files` with no manager — nothing there
  is a package — none known.
- Ruling: for a commit, the cases of an archive are cases of its object: another kind, another length than it has, no end, a tree that is not first and one
  over 1 MiB — it has no entries, and its tree is only compared — a pack, which Track 4 may read, needs cases of its own.
- Ruling: faults were planted in a copy of the sources outside the worktree, not in the tree as the brief says — two reviewers were reading the tree —
  none known.
- Observation: `compare::installed` bounds by `MAX_CLAIM` what a manifest declares and not the package of a `Reference` nor of `ask`
  (`src/packages/compare.rs:75,92,107`). npm's `is_name` and `is_version` have the bound themselves. An adapter without it puts a version of 10,000 characters into the list of
  the run. Evidence: `the_engine_bounds_the_name_of_a_package`, ignored.
- Observation: an empty folder more in a package is `differs` when the archive was in the cache as the run started, and `verified` when it was not and the
  registry signs the package: the hash of a member has no empty folder (`src/compose.rs`, `Tree::own`), and nothing says that one was there. It predates this
  track. Evidence: `an_empty_folder_in_a_package_is_told_without_the_archive_too`, ignored.
- Observation: a package that was published with another name in its manifest is `verified` when npm signs the archive, and the sentence counts it as one to
  look at. The battery holds it so, since the files are the published ones.
- Observation: of 38 faults planted one at a time in the engine, the archives, the commits, `compose`, `verify`, `signed` and the status, the new tests caught
  35, and older tests two: a package taken from outside its manager's folders, and an unknown member of `packages` that the status shows. One changes
  nothing: that a folder of packages is a folder (`src/packages.rs:514`), since nothing is below what is none.

- Reviewed: 42df948..0e6b60b, with the security lens, on the strongest model, by two agents that wrote none of it: the engine, and the record. No
  blocker. 20,000 made trees and 40,000 archives read alike by the old code and the new.
- Ruling: an empty folder more in a package whose archive was not at hand is recorded, and leaves the run `unconfirmed` — the answer went by whether the
  cache had the archive: `differs` with it and `verified` without — it is Track 2's, since it changes an answer; cost if wrong: one kind of member.
- Deferred minor: an altered package in a folder that is one member is told by the counts of the record alone, which the identifier does not cover. It was so
  before; `docs/reference/verify.md` says it.

### Corrections after the reviews: rulings of the implementer (Claude, a ruling of the run, not a maintainer decision)

These go before the contract above and the rulings of items 1 and 2: `Host::message` gives the text that is signed, and `Signed` has signatures alone; a
package as its archive that no host may be asked about is `kind=unasked;manager=…;claims=…`; `kind=links` has `manager=…`; a record speaks of 8 managers
at most, with 8 settings for each.

- Ruling: npm says that a package may be asked about where it gives a reference only while the archive is in npm's cache (`Look::is_cached`) — with
  another registry in `.npmrc`, a leave wherever there is a reference would turn a package whose archive is gone from `unconfirmed` to `claimed`, and
  its name would go to npm; a test holds both — one corner is left: an archive in the cache with other bytes than its hash, under such a `.npmrc`, is
  `claimed` and not `unconfirmed`.
- Ruling: a package that is as its reference is named as its host's only when `ask` is that very package, not when it is another — a leave is for one
  name and version — none known; npm gives its reference's own.
- Ruling: whether a package may be asked about is a field of `Installed` beside its `Standing`, and the counts of the record still have it as `intact` —
  it was compared, and is as its archive — a reader of the counts alone does not see that nobody can vouch for it.
- Ruling: a package whose one difference is the file it takes from another, and that may not be asked about, is `unconfirmed`, with what differs in the
  record — only its host can tell whether that file is the right one, so `altered` would say more than is known — no real adapter has the case.
- Ruling: an `unasked` package that the commit has as it ran is the commit's, and is not counted as without proof, as for one as published — when any
  other file in the folder differs, each committed crate has a member — none known.
- Ruling: `Word::reference` is a `Result<Hash, String>`, whose text is what is signed of a hash of a kind that is not known — npm's text is made again
  from a SHA-512 byte for byte, since `sha512_of` reads only the padded base64 with nothing in its last bits, and a test holds it; for any other
  `integrity` there is no hash to make the text from, and a signature over it is `bad-signature` when it does not hold and `no-signature` when it does,
  as before — that text can never make a package `signed`: `signed_hash` gives a hash only from the message the engine asked for.
- Ruling: `Host::message` has to put all of the package and of the hash in the text, and the engine does not check that it does — it cannot be told from
  one text — an adapter that leaves one out is wrong; a test of each host's `message` is the guard, and npm's has it.
- Ruling: a member may have only the keys of its own kind, not any key that some kind has — a list of all known keys would pass over `manager` on a file —
  a later version cannot add a word to any member without an older one refusing the run.
- Ruling: a `ref:pkg:` member always has a `corpus`, and no fragment — a run's own subject is `folder` or `unknown` (`crates/core/src/context.rs`,
  `project_parts`), so no member of a file starts so — a subject of the type `pkg` would need this rule changed.
- Ruling: the links of a manager that is not known count as one without proof for each folder, among its packages — there is no word for them alone — the
  number in the sentence is of folders and packages together.
- Ruling: for a run whose one member is the hash of all of it, a link is looked up in that tree when it is the commit's, and is believed when it is
  not — the tree may not be in the repository, and the run differs already — none known.
- Ruling: one constant of the core, `state::MAX_WORDS`, bounds the settings and the words of `vouched` — both are eight words for one manager — wrong, it
  costs a second constant.
- Observation: with a package that takes its file from one that may not be asked about, `verify` says `packages-not-signed`: the giver is not among those
  asked about, as one that is `unconfirmed` is not. npm cannot have it for a giver that is as its archive.
- Observation: the acceptance, at the end. `cargo test --workspace`: 502 passed, 0 failed, 1 ignored, which is Track 2's. With `--features integration`, without
  `container_service`: all pass, but for two that failed as other work used the disk and pass alone (`container_a_gigabyte_into_work_under_128_mib…`,
  `the_next_container_stage_detaches_a_dead_runs_image`); neither is in a file this track changed. The Swift tests of the binding and of the app pass. The
  twelve comparisons are as before in the whole report, but for the names of fields; hashing took 1.7 to 2.2 s before and after on the largest, and an offline
  comparison 0.2 s.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
