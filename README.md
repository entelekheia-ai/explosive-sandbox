<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/icon/readme-dark.png">
    <img alt="explosive-sandbox icon: a glowing seven-pointed burst held inside a glass tile" src="assets/icon/readme-light.png" width="160">
  </picture>
</p>

<h1 align="center">explosive-sandbox</h1>

<p align="center">
  <strong>Run untrusted code in a disposable, memory-capped sandbox and get back a typed verdict of how it ended.</strong><br>
  One binary, a CLI and an MCP server, for security tests, fuzzers and code a model just wrote.
</p>

<p align="center">
  <a href="https://github.com/entelekheia-ai/explosive-sandbox/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/entelekheia-ai/explosive-sandbox"></a>
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue"></a>
  <img alt="Platform: macOS on Apple silicon" src="https://img.shields.io/badge/platform-macOS%20arm64-lightgrey">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#data-directory">Data directory</a> ·
  <a href="#journal">Journal</a> ·
  <a href="https://github.com/entelekheia-ai/explosive-sandbox/releases">Releases</a>
</p>

A shell loop that doubles a string until memory runs out, run under a 256 MiB ceiling:

```console
$ cat bomb.json
{
  "argv": ["sh", "bomb.sh"],
  "files": { "bomb.sh": "s=x; while :; do s=\"$s$s\"; done\n" },
  "limits": { "memoryMiB": 256, "timeoutMs": 30000 }
}
$ explosive-sandbox run --spec bomb.json
{
  "verdict": "oom",
  "exitCode": 137,
  "peakMiB": 256,
  "durationMs": 1256,
  "changedFiles": [],
  "backend": "apple-container",
  "enforced": {
    "memory": "hard",
    "network": "blocked",
    "filesystem": "clone",
    "pids": "hard",
    "disk": "soft",
    "tree": "contained"
  },
  ...
}
```

## Why

Security tests, fuzzers and code a model just wrote can exhaust memory, fill the disk or reach the
network, and a crashed host tells you nothing about which one happened. This tool runs them in a
throwaway environment — an Apple `container` VM with a hard memory ceiling, or a native App Sandbox for
code that needs macOS binaries — and answers with a verdict a caller can branch on: `ok`,
`exit_nonzero`, `oom`, `timeout`, `disk_limit`, `pid_limit`, `interrupted` (it started, or may have,
and its end was not seen: stopped from outside, for one) or `refused` (it never ran). Every verdict carries
`enforced`, what the sandbox actually guaranteed for that run, so a `soft` ceiling is never mistaken for a
hard one.

## Install

The CLI, from the latest signed and notarized release:

```bash
curl -fsSL https://raw.githubusercontent.com/entelekheia-ai/explosive-sandbox/main/install.sh | sh
```

It installs a small shim into `~/.local/bin` and runs `setup`, which creates the data directory and a
default policy, signs the native launchers for this machine and checks that Apple `container` and the
`alpine` image are present, printing one line per step. On first run the shim downloads the release
binary and refuses it unless its sha256 is pinned in the repository and macOS accepts its Developer ID
signature and notarization; that first check needs a network.

The Claude Code plugin, from the `entelekheia` marketplace — it serves the MCP tools `sandbox_run`,
`sandbox_validate` and `sandbox_status` and adds a `/explosive-sandbox:setup` command:

```text
claude plugin marketplace add entelekheia-ai/skills
claude plugin install explosive-sandbox@entelekheia
```

Then run `/explosive-sandbox:setup` once, before the first sandbox call: a first download inside the MCP
server's startup can outlast the client's timeout. Run it again after an update from a plugin version
that had a data directory of its own: until then the shared directory may hold no policy, launchers or
release, and runs are refused. It copies the policy you edited in the old directory, if the shared one
has none.

When a run is refused with a refusal naming `containerService` — the container system is stopped and
the policy or the plugin's `container_service` setting does not allow starting it — the plugin asks in the session whether to start it; on yes it runs
`container system start` (which installs a missing kernel, about 680 MB) and repeats the run once. In a
session that cannot ask — `claude -p`, or a client that does not load plugin modules — the refusal
arrives as it is, naming the command.

The default policy admits no project directory: until you list one under `projectPaths` in the data
directory's `policy.json` (see [Data directory](#data-directory)), a run whose spec names a `project` is
`refused`, and only code passed inline in the spec's `files` runs.

The default backend needs Apple's container system running, and it stops at every logout and restart.
Start it once per login session:

```bash
container system start
```

Or let a run do it: set `"containerService": "start"` in `policy.json` (the default is `"refuse"`, and
a stopped system then comes back as `refused`, naming `containerService`). A run then starts a stopped
system with `container system start --disable-kernel-install` and never downloads the kernel: on a
machine without one the run is `refused`, naming `setup`. The plugin mirrors the key as its
`container_service` setting (`refuse` or `start`, default `refuse`), passed to the server as
`EXPLOSIVE_SANDBOX_CONTAINER_SERVICE`; the stricter of the two wins, so `start` needs both, and any other
value in the variable is refused naming it.

The first start on an account asks to install a Linux kernel: the download is about 680 MB, of which
about 15 MB stays in `~/Library/Application Support/com.apple.container/kernels/`. Then run
`explosive-sandbox setup --pull` to fetch the `alpine` image and the init image the VMs boot from. Until
the system runs, every run on that backend is `refused`: naming `containerService` when the system is
stopped, and `setup` when the kernel or the image is missing.

`macos-native`, the backend for code that needs macOS binaries, runs only on a `project` that is listed
in both `projectPaths` and `nativePaths` of `policy.json`; the default policy lists none. Add the folder
to both lists, and add `"macos-native"` to `backends.allowed`.

To build from source instead (Rust 1.89 or newer and a C compiler):

```bash
cargo build --release
scripts/build-launchers.sh                      # unsigned launchers into target/launchers
target/release/explosive-sandbox --data "$HOME/sandbox-data" setup --launchers target/launchers
```

## Usage

```text
explosive-sandbox [--data <dir>] <command>

  schema <run-spec|verdict|policy|queue-entry|journal-entry|status>
                                     print a document's JSON Schema
  validate --spec <file|->           check a run spec against the policy without running it
  run --spec <file|-> [--secure] [--verify [--offline]]
                                     run a spec and print the verdict as JSON
  status [--recent <n>]              print the queue and the last ended runs as JSON
  verify --run <run> --repo <dir> [--commit <rev>] [--offline]
                                     compare the files a run started from with a git commit
  setup [--launchers <dir>] [--pull] [--adopt-policy-from <dir>]
                                     prepare this machine
  mcp [--secure]                     serve the sandbox tools over MCP on stdin/stdout
```

`explosive-sandbox schema run-spec` prints the shape of a spec. `run` exits 0 whatever the verdict says;
read the verdict, not the exit code. A request can only tighten the policy: a looser one comes back as
`refused`, naming the policy key.

### Queue and last runs

`explosive-sandbox status`, and the MCP tool `sandbox_status`, answer with one JSON document: the memory
budget and slots, the runs that hold a slot, the runs that wait, and the last ended runs, newest first (20,
or `--recent <n>` up to 100). It covers every run that shares the data directory, whichever project or session started it.
What a run printed and changed is left out and its sizes are given; the [journal](#journal) has the text, unless it was kept out.
In Claude Code the plugin's `/sandbox-status` command shows the queue and the last 10 runs in a pane beside the
chat, read again every two seconds until you close it. Outside the terminal, a run in a container has a button that
opens it in [Orchard](https://github.com/andrew-waters/orchard), if you have that app in `/Applications`.
`explosive-sandbox schema status` prints the document's shape. When the state cannot be read, the answer is
`{"ok": false, "refusal": …}` and the command exits 2.

### What ran, and what happened

A run's line in the [journal](#journal) is its certificate, one that nothing signs. It answers two separate questions:

- **What ran:** which commit, which published packages, and which files match neither.
- **What happened:** the verdict the sandbox observed.

Neither changes the other. An altered package leaves the verdict of its run as it is, and a verdict of `ok` does not say
that the packages are the published ones. explosive-sandbox observes results; it does not judge whether code is safe. It checks
what it can against what is on this machine, the project's commit and npm's cache, and names what it could not check.

`verify` answers the first question. It compares the files a run started from with a commit:

```sh
explosive-sandbox verify --run <localName> --repo <project> --commit HEAD
```

`--run` takes the `localName` that `status` shows, or the run's identifier. `--repo` is the folder that ran, in a checkout
with both the commit asked for and the one the project was at. `--commit` takes `HEAD`, a branch, a tag or an object name;
without it, the commit is the one the run started from.
The answer is JSON. Its `summary` opens with the reasons, how many of each and where, `reasons` has the same in fields, and the
lists have the paths. Its `result`, and the exit code, is one of:

| `result` | Exit | |
|---|---|---|
| `verified` | 0 | every file the run had is the commit's or of a package npm signed, except those the first line names, and every tracked one was there |
| `differs` | 1 | a tracked file is missing or not the commit's, or an npm package was altered or is not the one npm signed |
| none | 2 | there is no answer: the run or the commit is not there, no command ran, or no list of files was kept |
| `unconfirmed` | 3 | nothing differs, and some of what the run had could not be compared: built output, a file never committed, a submodule, or a package with no proof |

**Together with a run.** `run --verify` compares the run with its own commit once it has ended and let go of its place in the queue, and prints
the answer as a second JSON object, on a line of its own; without the option there is only the first. The verdict and the exit code stay those of the run, and the time it
takes is not the run's. Over MCP it is `"verify": true` in `sandbox_run`, and the answer is `verification` beside the verdict.

**Answers are kept**, by either way of asking, in `journal/verifications.jsonl`: the result, the sentence, the reasons and counts, the commit, when,
by which version, and whether it was `--offline`. `status` shows one for each run: the last that found it `verified` or `differs` from its own commit, else the last that could
not tell. An answer about another commit is kept, and stands for nothing. None shown means that nobody asked. Asking again adds an answer, and the run's own line is
never written again. When the run leaves the journal its answers are shown no more. A run with no
commit and a `secure` one have no answer, and why is kept.

**Tracked files.** `verify` runs no `git`, checks nothing out and obeys no configuration. A file that git converts on checkout,
by line endings or large-file storage, is one that differs. A folder in which nothing was tracked is recorded as one: the
answer does not say which file in it is new.

**npm packages**, installed by npm or pnpm. npm's registry signs the name, the version and the hash of every archive it publishes.
`verify` checks that signature with npm's keys, which are in this program, takes the signed archive from npm's cache on this machine or
else from the registry, and compares its files with those the run had. A package is one of three things:

- *signed*: every file is that of the archive npm signed, and there is no other;
- *different*: `packages-altered` when the run found files that are not those of the archive in npm's cache, with what differs;
  `packages-not-signed` when they are not those of the signed one. `signatures.otherInCache` counts those that came so from npm's cache.
  A package that changes itself as it is installed and one changed by `pnpm patch` are different too. `esbuild` is the exception: it puts
  the program of its package for the machine in the place of a file of its own, and is signed when that file is the one in the signed
  package, which the `summary` names;
- *without proof*: the `summary` says why, as no signature, no answer, or a package not known to come from the public registry.
  Packages of yarn and bun always are.

A signature says that npm published the package, not that the package is safe. Names and versions are what the packages
declare. A workspace is as good as its folder in the commit.

**What is asked of the network.** Runs ask nothing. `verify` asks `registry.npmjs.org`, and no other, for the signatures and the archives
that npm's cache does not have. An archive is read and thrown away: nothing is installed, kept or run. This tells npm the names and
versions of those packages. It asks only about packages recorded as from there: npm's lockfile has the address of each, and pnpm
writes in `node_modules/.modules.yaml` the registries of its last install. Any other could be private, and is told to no one. Two
cases escape: a private package installed by pnpm before its registry was taken out of the settings, and a registry of yours, set outside the project, that gives npm
public addresses for private packages. Use `--offline` for these. It uses
no proxy. `--offline` asks nothing, and leaves without proof what npm's cache does not prove.

The policy has the last word on it, `verifyNetwork`: `allow`, the default; `never`, which keeps every comparison offline; and `ask`, for which one asked for over
MCP is offline unless the client says that the user approved it, with `"verifyApproved": true`. Any client can say so, and this program cannot tell who did:
`ask` is for a client that asks you, and only `never` is a guard. The answer says that it was offline, and why.

**What is let through.** What npm and pnpm put beside the packages, links to them and to their commands and the scripts pnpm writes for these,
is checked one by one when it runs, and one that is not theirs is a file like any other. Two kinds of file leave a run `verified` with nothing to vouch for them, and the first line names them, as in
`verified, except 2 files not checked, react@19.0.0 + .DS_Store, node_modules/.package-lock.json: …`:

- a `.DS_Store` that starts as Finder writes it;
- what npm and pnpm keep of what they installed, whatever it holds: `.package-lock.json`, `.modules.yaml` and
  `.pnpm-workspace-state-v1.json` in a `node_modules`, and `.pnpm/lock.yaml`.

Neither may be executable, and their hashes are in the run's list. A script that runs every hidden file it finds would run them too.

**Large projects.** The list of a run has a bound of 512 KiB, some 2,000 installed packages. Past it whole folders stand for what is in
them, which `verify` cannot open: such a run is `unconfirmed`, and the `summary` says so.

**What this does not prove:**

- The project's own `.git` is not covered, although the run could read it.
- Nothing signs the record.

### Disk ceiling

`limits.diskMiB` bounds what a run may write, and `limits.disk` says how it is enforced:

- `soft` (the default): the host watches the run's directory and ends the run past `diskMiB` with
  `disk_limit`. A fast enough write can outrun the watch.
- `hard`: the run works in a disk image of `diskMiB`, so the kernel refuses a write past its size and the
  verdict reports `enforced.disk: "hard"`. Only `apple-container` offers it.

`macos-native` enforces no disk ceiling (`enforced.disk: "none"`), so it refuses an explicit `disk` or
`diskMiB`, and a `hard` policy floor, rather than running without them.

The policy file's `disk` key is a floor, `soft` by default. A request can only tighten it: `hard` under a
`soft` floor runs hard, and `soft` under a `hard` floor is `refused`, naming `disk`.

A hard run costs more. The project is copied into the image rather than cloned, so the time and the space
grow with its size. It counts against `diskMiB` inside the image, and APFS keeps about 2 MiB of a small
image in reserve, so a very small `diskMiB` leaves little room.
Deleting files in `/work` during a hard run frees no space until the run ends: the share into the VM
keeps them open.

### Data directory

All state lives in one directory: `--data <dir>`, else `EXPLOSIVE_SANDBOX_DATA`, else
`~/Library/Application Support/explosive-sandbox`. The CLI and the plugin use that same directory, so they
share one policy, queue and journal. If you set `EXPLOSIVE_SANDBOX_DATA`, set it where both see it: an app
opened from the Dock does not read your shell's profile.

`setup --adopt-policy-from <dir>` copies `<dir>/policy.json` when the data directory has none, and never
changes one that is there: it names the old one when the two differ, and copying from it is then up to
you. A plain `setup` run first writes the default policy, so it leaves nothing to adopt. `<dir>` must be absolute. The source must be a regular file of yours, not a
link, writable by nobody else, at most 1 MiB and a valid policy; otherwise `setup` fails that step and
writes no default in its place.

| Path | Holds |
|---|---|
| `policy.json` | The limits and allow-lists you set. Edit it to list your `projectPaths`; a request can only tighten it. |
| `release/<version>/` | The verified release the shim downloaded: the binary and the unsigned launchers. |
| `launchers/` | The launchers signed by `setup` for this machine. |
| `work/native/`, `work/container/` | Per-run working directories. |
| `queue/` | Runs waiting for the memory budget. |
| `journal/` | One line for each run that ended; see [Journal](#journal). |

### Journal

**By default, the command of every run, its output and the files it changed are written to your disk**, the
output and contents up to the run's `outputBytes` limit.
Each verdict from `run` or `sandbox_run`, refusals included, adds one line of JSON to
`journal/runs.jsonl` in the data directory. The files are readable by your user only (unless the directory you
chose for the data passes an access control list on to them), and nothing is
redacted: a password on a command line or a token a program prints is stored as it is.

A line holds the run's identifier and start and end times, the entrance (`cli` or `mcp`), the command
(`argv`), the project's path, the limits the spec asked for, and the whole verdict: `stdout`, `stderr`,
the paths and contents of changed files, and the reason of a refusal. It says which files the run started
from too: the commit the project is at and what differs from it, each with its hash, which installed npm packages are
as they were published, and the names and hashes of the files the run
created, changed or deleted. Nothing signs it, and it does not cover the project's own `.git`, whose hash is apart.
`explosive-sandbox schema journal-entry` prints its shape.

Lines are kept by count and size, not by age. When `runs.jsonl` holds 1000 lines, or the next line would
take it past 64 MiB, it becomes `runs.1.jsonl`, replacing the one before. A single line larger than
64 MiB, which a run that asks for a large `outputBytes` can produce even under the default policy, has a
file to itself. Delete the `journal/`
directory to erase what is stored.

To keep the text out, ask for it in any of these ways; one is enough, and none turns off another:

- `"secure": true` in the spec, which is also a parameter of `sandbox_run`, for that run;
- `--secure`, on `run`, or on `mcp` for every run that server takes;
- the plugin's `secure` setting (`false` or `true`, default `false`), for every run the plugin takes;
- the environment variable `EXPLOSIVE_SANDBOX_SECURE` set to anything but `false` or nothing.

A line then keeps none of the text: no
command, no output, no name of a file or hash of a single one, no commit, a refusal keeps the policy key but not its reason, and an
interrupted run keeps the kind but not what interrupted it.
It keeps the sizes of what was left out (`omitted`), one hash over all the files, by which two runs can be told
equal, the hash of the project's `.git` folder, how many files there were and changed, and also the identifier, which names the project, the
project's path, the limits, and how the run ended: verdict kind, exit code, durations, peaks and
`enforced`. Who has the project can compute the same hash from a clean checkout, and so tell which commit ran. The verdict you receive is complete either way, and earlier
lines are not rewritten. `verify` has no answer for such a run, and keeps no text of it. A spec that cannot be read is still heard when it holds the word `secure`.

A run that cannot be recorded says so on standard error, once per reason in an MCP server; its verdict and
exit code do not change. A run waits at most two seconds for another process that is writing the journal, and
a call refused because too many are pending, at most four.

## Requirements

- macOS on Apple silicon.
- Apple `container` for the default backend, with its system started in the current login session and
  the `alpine` image and its init image pulled (`setup --pull` pulls both).

## License

Apache-2.0 — see [LICENSE](LICENSE).
