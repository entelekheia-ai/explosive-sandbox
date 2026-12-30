<h1 align="center">explosive-sandbox</h1>

<p align="center">
  <strong>Run untrusted code in a disposable, memory-capped sandbox and get back a typed verdict of how it ended.</strong><br>
  A macOS app with a command and tools for Claude Code, for security tests, fuzzers and code a model just wrote.
</p>

<p align="center">
  <a href="https://github.com/entelekheia-ai/explosive-sandbox/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/entelekheia-ai/explosive-sandbox"></a>
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue"></a>
  <img alt="Platform: macOS on Apple silicon" src="https://img.shields.io/badge/platform-macOS%20arm64-lightgrey">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#what-ran-and-what-happened">What ran</a> ·
  <a href="https://github.com/entelekheia-ai/explosive-sandbox/tree/main/docs/reference">Reference</a> ·
  <a href="https://github.com/entelekheia-ai/explosive-sandbox/releases">Releases</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/app-dark.png">
    <img alt="The app's window: a list of runs with the verdicts ok, oom and timeout, and one open with its command, its commit and what it used" src="assets/app-light.png" width="820">
  </picture>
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

1. Download the disk image from the [latest release](https://github.com/entelekheia-ai/explosive-sandbox/releases/latest) and drag **Explosive
   Sandbox** to Applications. The app is signed and notarized.
2. Install [Apple's `container`](https://github.com/apple/container/releases), which runs the sandboxes, and start it:

   ```bash
   container system start
   ```

   The first start on an account asks to install a Linux kernel, a download of about 680 MB. The system stops at every logout and restart. A run can
   start it for you: [Apple's container system](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/container-system.md).
3. Open the app and choose **Connect to Claude Code** in its menu. It lists what it would do, and does it after a click: it installs its plugin, prepares
   your data directory with a default policy, and links the command `explosive-sandbox` in `~/.local/bin`.
4. Fetch the image that runs start from:

   ```bash
   explosive-sandbox setup --pull
   ```

Without Claude Code, the command is `/Applications/Explosive Sandbox.app/Contents/MacOS/explosive-sandbox`: link it where your `PATH` looks, and step 4
prepares the rest.

Nothing has to stay running: each run is a process that ends with it, and the command works with the app closed. The app asks once whether it may look for new versions.
[Connecting](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/connecting.md) has what is installed, and how to take it out.

To build from source instead (Rust 1.89 or newer and a C compiler):

```bash
cargo build --release
scripts/build-launchers.sh                      # unsigned launchers into target/launchers
target/release/explosive-sandbox --data "$HOME/sandbox-data" setup --launchers target/launchers
```

## Usage

```text
explosive-sandbox [--data <dir>] <command>

  schema <run-spec|verdict|policy|queue-entry|journal-entry|status|declaration>
                                     print a document's JSON Schema
  validate --spec <file|->           check a run spec against the policy without running it
  run --spec <file|-> [--description <text>] [--secure] [--verify [--offline]] [--certificate <text> --reading <text>]
                                     run a spec and print the verdict as JSON
  status [--recent <n>]              print the queue and the last ended runs as JSON
  stop <run>                         stop a run, waiting or at work
  verify --run <run> --repo <dir> [--commit <rev>] [--offline]
                                     compare the files a run started from with a git commit
  certificate save --run <run> --repo <dir> --about <text> --reading <text> [--spec <file|->] [--to <dir>]
                                     leave a declaration of a run already made, in its repository or in <dir>
  certificate check <file> --repo <dir>
                                     tell whether a declaration is the one of a record
  setup [--launchers <dir>] [--pull] [--adopt-policy-from <dir>]
                                     prepare this machine
  mcp [--secure]                     serve the sandbox tools over MCP on stdin/stdout
```

`explosive-sandbox schema run-spec` prints the shape of a spec. `run` exits 0 whatever the verdict says;
read the verdict, not the exit code. Only with `--certificate` it exits 4 when there is no declaration. A request can only tighten the policy: a looser one comes back as
`refused`, naming the policy key.

### Running a project

Out of the box only code passed inline, in the spec's `files`, runs. For a project, Claude Code [asks you](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/permissions.md), once or for good. On the
command line, list its folder under `projectPaths` in `policy.json`, in the [data directory](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/data-directory.md), and name it as `project` in the spec.
The run works on a copy. On `macos-native`, keeping it from the original is best effort, as `enforced.filesystem` says.

To test the project with a script of your own, put the script in the spec's `files` under `.explosive-sandbox/tests/`. `verify` tells the
files there from the project's, and says how many there were:

```json
{
  "project": "/path/to/project",
  "files": { ".explosive-sandbox/tests/hostile.sh": "…" },
  "argv": ["sh", ".explosive-sandbox/tests/hostile.sh"]
}
```

`macos-native`, the backend for code that needs macOS binaries, also wants the folder in `nativePaths` and
`"macos-native"` in `backends.allowed`.

### What ran, and what happened

A verdict says how a run ended. `--verify` also says what ran. Here the code of an installed package was edited by hand:

```console
$ explosive-sandbox run --verify --spec spec.json | jq -r 'select(.summary).summary'
differs: 1 npm package was altered. Tracked files with the commit's content: 4. Besides, 1 file not checked,
.package-lock.json in "node_modules". The project's .git is not covered.
```

Every run leaves an unsigned line in the [journal](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/journal.md) that answers two separate questions:

- **What ran:** which commit, which published packages, and which files match neither.
- **What happened:** the verdict the sandbox observed.

Each answer stands alone: the run above can still end with the verdict `ok`. explosive-sandbox observes results; judging
whether code is safe stays with you.

`verify` compares what ran with the project's commit, and its installed packages with what vouches for them: npm's signatures, what crates.io
and the hosts of Swift packages say, or the hashes and commits in the commit's lockfile. Ask for it with the run, as above, or later:

```sh
explosive-sandbox verify --run <localName> --repo <project>
```

| Answer | Exit code of `verify` | Meaning |
|---|---|---|
| `verified` | 0 | Every file of the project is the commit's or belongs to a package that npm signed, crates.io or its git host has, or the commit's lockfile names. The first line counts each, and the test files beside the project, and names the exceptions. |
| `differs` | 1 | A tracked file or a package was changed. |
| none | 2 | The run cannot be compared, and the output says why. |
| `unconfirmed` | 3 | Nothing differs, and something could not be checked, such as build output. |

The answer is kept, and `status` shows it.

**Network.** Runs stay offline unless your policy lets one ask for the network. `verify` sends `registry.npmjs.org` the names and versions of the packages whose signature or archive is missing
from npm's cache, crates.io those of vendored crates that cargo asked it for before, and the host of each Swift package the address that SwiftPM asked before. `--offline` keeps it on this machine, and `"verifyNetwork": "never"` in the policy does so for every caller.

**Limits.** The project's own `.git` is outside the comparison. npm's signature and the answer of crates.io or of a git host prove that a package came from
there, and the lockfile that it is the one the project asked for. Neither says that it is safe.

[Verifying a run](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/verify.md) has the rules: what is compared, what is asked of the network and what is let through.

### Showing that a project was tested

A run can leave a short public file in the project's repository: which commit was tested, when, and under what isolation.

```sh
explosive-sandbox run --spec spec.json --certificate "Hostile input" --reading "No input made the parser crash"
```

It is written to `.explosive-sandbox/journal/` only when the command ended with 0 and the files are the commit's, and it says nothing of how the test was
made. The full record stays on your machine. Nothing signs the file: a reader has to believe you that the test ran.
[Declarations](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/certificate.md) has the rules.

### What stays on your disk

**Every run's command, output and changed files are written to the [journal](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/journal.md), unredacted**, readable by
your user only. `--secure`, or `"secure": true` in the spec, keeps the text out and leaves the sizes and how the run
ended.

### More

- [Queue and last runs](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/queue-and-status.md): `status`, and `/explosive-sandbox-status` in Claude Code.
- [Disk ceiling](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/disk-ceiling.md): `soft` watches, `hard` makes the kernel refuse the write.
- [Verifying a run](https://github.com/entelekheia-ai/explosive-sandbox/blob/main/docs/reference/verify.md): what is compared, and what is asked of the network.

## Requirements

- macOS 26 or newer, on Apple silicon.
- Apple `container`, for the default backend, from [Apple's installer](https://github.com/apple/container/releases) or Homebrew.
- Claude Code 2.1.354 or newer, for its tools there.

## License

Apache-2.0 — see [LICENSE](LICENSE).
