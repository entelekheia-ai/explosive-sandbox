# explosive-sandbox — design

Status: design, approved approach. Written 2026-12-04, named `explosive-sandbox` the same day; built by
[Plan-001](../../project/plans/shipped/001-sandbox-verdict-milestone-1.md), which records the decisions taken since.

## Intent

Run code that should not be trusted — security tests, fuzzers, code a local model or Claude just
generated — somewhere disposable, with a memory ceiling, and get back a **typed verdict** of how it
ended. Two pains drive it:

- Some security tests have taken the author's whole Mac down by exhausting memory.
- A local model doing vibe coding can hallucinate harmful code; it needs a safe place to run what it
  wrote and check the result, over a tool call.

The tool must be shareable: published on GitHub as a Claude Code plugin, usable by anyone, and
usable from any MCP client (a local model's host included), not only Claude.

## Goals

- One call runs a command in an isolated, disposable environment and returns
  `{ verdict, exitCode, signal, peakMiB, durationMs, stdout, stderr, enforced }`.
- `verdict` is a closed set:
  `ok | exit_nonzero | oom | timeout | disk_limit | pid_limit | interrupted | refused`; hitting the output cap sets `truncated: true` beside it. A caller reacts to the field, never to parsed text.
- `enforced` says what was actually guaranteed on this run (memory ceiling hard or soft, network
  blocked or open, filesystem by clone or by mount) — guarantees differ per platform, and the verdict
  must not overstate them.
- The same verdict from three surfaces: a CLI, an MCP server, and (later) a library.
- Safe defaults: no network, the original project never writable, ceiling always set, every
  environment destroyed when the call ends.
- Native performance: the core never loads a JavaScript runtime.

## Non-goals

- Long-lived dev environments or agent workspaces (container-use, Docker Sandboxes already do that).
- Cloud execution.
- Judging whether the code under test is *correct* — the verdict says how it ended, the caller judges.
- First milestone: Linux and Windows backends, the unkernel backend, the Swift in-process backend.

## Anti-goals (failure even if it works)

- A verdict that claims a hard ceiling where only a soft one held.
- A run that silently falls back to *no* isolation when a backend is missing — it must refuse, saying
  why.
- Any write reaching the user's original files.
- Shipping a dependency on `sandbox-exec` (deprecated by Apple; see Context).

## Context — what exists and what was measured

Survey of existing tools (2026-12-04): nothing returns the verdict. Closest:

- **microsandbox-mcp 0.8.4** (Apache-2.0): libkrun microVM via its own fork (`msb_krun`, pinned git
  rev in its `Cargo.toml`), Hypervisor.framework on macOS — not Apple `container`. `sandbox_run` has
  no timeout; result is `exitCode` + `success` only.
- **agentkernel 0.21.4** (MIT): its Apple backend (`src/backend/apple.rs:241-294`) runs
  `container run --rm --cpus N --memory <memory_mb>M`, so the memory cap is real; but no timeout on
  the one-shot path, no network flag there, project mounted read-write, result is
  `exit_code/stdout/stderr`, and a signal death becomes `-1`. Useful reference code, not a base.
- **`@anthropic-ai/sandbox-runtime`**: Seatbelt per command, no memory or CPU limits.

macOS facts, measured on the author's machine (Darwin 27.2, Apple `container` 1.1.0 installed, kernel
already cached in `~/Library/Application Support/com.apple.container/kernels/`):

- `ulimit -v`/`-d` are rejected and do not cap memory (Python allocated 400 MB past a 100 MB `-d`).
  macOS has no cgroups; per-process memory limits exist only through a private jetsam API.
- **App Sandbox works for command-line use** through a launcher: a 3-line C program
  (`execv(argv[1], argv+1)`) with an embedded `Info.plist` (`-sectcreate __TEXT __info_plist`),
  ad-hoc signed (`codesign -s - --entitlements … -i <id>`) with `com.apple.security.app-sandbox`.
  Children inherit the sandbox. Without the embedded `Info.plist` the launcher dies at start with
  exit 133 (SIGTRAP). Re-signing takes ~9 ms.
- With entitlements `app-sandbox` + read-only exception `/opt/homebrew/` + read-write exception
  `~/<workdir>/`: `curl` and Node `fetch` fail to resolve (network blocked); Node from
  `/opt/homebrew` runs; reading `~/Documents` is denied; writing the original project is denied;
  reading and writing an APFS clone (`cp -c -R`) of the project inside the workdir succeeds. Without
  the `/opt/homebrew/` exception `execv` of node fails with 127.
- `sandbox-exec` still works but its man page marks it DEPRECATED; App Sandbox is the documented
  route to the same kernel mechanism.
- `xcrun` refuses to run inside App Sandbox (`cannot be used within an App Sandbox`), so no compiler
  is available to a `macos-native` workload: `tree-sitter fuzz`, which always recompiles the parser,
  fails there, while `tree-sitter parse --lib-path` with a prebuilt grammar runs. A fuzz harness is
  built on the host and run as a binary.
- Apple `container`: one VM per container, `--memory`, `--cpus`, `--ulimit`, `--rm`, `--network`,
  `-v src:dst:ro`; freed guest memory is not returned to the host while the VM lives (documented;
  issue #1867 open) — irrelevant here because each VM dies at the end of its call.
- Cgroup recipe for a Linux guest: wrap the command in a child cgroup v2, read `memory.peak` and
  `memory.events` (`oom_kill`) afterwards; exit 137 / signal 9 with `oom_kill > 0` is OOM.

Workload that motivated it: a set of fuzzing experiments — Node
scripts that `spawnSync` the tree-sitter CLI with `-l <grammar>.dylib`, i.e. macOS-native binaries.
A Linux VM cannot run them unchanged; this is why a native macOS backend is in the first milestone.

## Approaches considered

1. **TypeScript npm package** (CLI + MCP in Node). Installs with `npx`, the usual toolchain
   for Claude Code plugins. Rejected: loads Node to manage processes that usually are not Node,
   and the memory watcher would shell out to measure.
2. **Swift-native**. Precise memory accounting, Containerization in-process. Rejected as the core:
   Apple-only, macOS 26+, closes the door to Linux/Windows.
3. **Rust core with per-platform backends — chosen.** One native binary for CLI and MCP; platform
   specifics behind a backend trait; Swift enters only as the Apple in-process backend, via C ABI
   (Rust ↔ Swift both ways: UniFFI or `@_cdecl`). Trade-off accepted: binaries must be built and
   released per platform (no `npx`).

## Design (decided)

```text
          CLI  ·  MCP server   (Rust, single binary)
                      │
          core: profiles, staging, watcher, timeout, verdict
                      │  trait Backend { probe, prepare, run, kill, capabilities }
   ┌──────────────┬───┴──────────┬─────────────────┬───────────────────┐
 macos-native   apple-container  linux-native       windows-native     unkernel
 (milestone 1)  (milestone 1)    bwrap + cgroup v2  AppContainer +     out-of-process
                CLI now,         (hard ceiling)     Job Object         JS host
                Swift later                         (hard ceiling)
```

- **Core never loads a JS runtime.** The unkernel backend, when it comes, is a separate process on a
  JS host, started only when that backend is chosen. (Running unkernel's wasm inside wasmtime or a
  WKWebView was considered: its JIT, network/9p bridges and JSPI live in JS, so that is a port, not
  a backend. Unverified on WKWebView/macOS 27.)
- **Each backend declares capabilities**; the verdict's `enforced` field copies them for that run.
- **macos-native backend**
  - Network profiles are **fixed launchers, signed once at install**, not per call:
    `offline` (sandbox, no network), `net-client` (+ `network.client`), `net-server`
    (+ `network.server`). Each has its own identifier, so its own `~/Library/Containers/<id>/`, and the
    identifier has the team of who signed it, since macOS ties a container to its signer.
  - The containers are emptied before each run. macOS opens those of a team to that team's programs alone,
    so the command starts itself again for that, as a process that answers for itself
    ([ADR-0008](../../project/adr/0008-containers-by-signer-emptied-by-the-app-itself.md)).
  - Fixed exceptions in every launcher: the runtime prefix `/opt/homebrew/` read-only, and the
    tool's workdir read-write. Adding a runtime prefix is the only thing that re-signs.
  - The project enters by **APFS clone** into `<workdir>/<run-id>/` — instant, no extra disk — not
    by a path exception. The original is never in any exception.
  - Install signs the shipped (unsigned) launcher binary with the machine's `codesign`; no Xcode or
    compiler required.
  - Memory ceiling is **soft**: a watcher samples the process tree's footprint and SIGKILLs the tree
    past the ceiling; the verdict says `memory: soft`.
  - `filesystem` and `network` are reported **best-effort**: an app the project ships can be started
    through LaunchServices outside App Sandbox and reach the original files and the network. Hostile
    code goes to `apple-container`.
- **apple-container backend**: `container run --rm --memory --cpus --ulimit nproc=…
  --mount type=bind,source=<clone>,target=/src`, the clone mounted read-write (the original is never
  mounted), command wrapped in a child cgroup to read `memory.peak` and `oom_kill`. Hard ceiling.
  The disk ceiling is soft and bounds the clone's total allocated size (`st_blocks` × 512, hard links
  once), never its growth: APFS reports a clone's shared blocks in full, and a growth measure could be
  evaded by deleting cloned files. A project already over `diskMiB` is refused before a container
  starts. Measured on `container` 1.7.1: 1 GiB written under `diskMiB` 128 ended `disk_limit` at a
  peak of 196 MiB; 1000 MiB written into a file deleted while open ended `disk_limit` at 212 MiB. The network is removed with `--network none`, which leaves the guest with loopback only; this and every other flag the backend uses is proved on 1.7.1 by a line of the repository's `scripts/probe-container.sh`, recorded in Plan-001's Decision Log.
- **Timeouts are enforced by the host**, never by the guest.
- **Refusal over fallback**: a backend whose `probe` fails (no `container`, no signed launchers,
  App Sandbox unavailable) returns `refused` with the reason.
- **Distribution**: a Claude Code plugin whose MCP server is this binary, binaries per platform on
  GitHub Releases, plus an install step that signs the launchers. macOS release binaries are signed
  with a Developer ID Application certificate and notarized;
  the launchers are still signed locally, ad-hoc, at setup.
- **Fork bombs on `macos-native` are not contained** in milestone 1: macOS has no per-tree process
  limit, `RLIMIT_NPROC` is per user, and a `setsid`/double-fork escapes the tree the watcher samples.
  The verdict says so (`enforced.pids: "none"`, `enforced.tree: "best-effort"`). Workloads of that
  class go to `apple-container`. A later milestone may run the native backend under a dedicated
  macOS user (created once with admin rights at setup), which makes `RLIMIT_NPROC` and a kill-by-UID
  real.
- **Policy belongs to the user, not the caller.** A user config file holds the maximum ceiling,
  timeout and output cap, the backends allowed, the network profiles allowed and the images allowed;
  per-path rules may allow `macos-native` (e.g. for a fuzz folder that needs macOS binaries). A
  caller — CLI flag or MCP argument — can only tighten what the config allows; a request beyond it
  returns `refused` naming the config key. The default backend is `apple-container`.

### What ran, and what happened

A run's line in the journal holds the answers to two questions, and the code keeps them apart. *What ran* is the
provenance: the commit the project was at, the installed packages that are as published, and the files that match
neither. It is read from the working copy before the command starts. *What happened* is the verdict: it is decided from what the host observed
of the command, and nothing of the provenance enters it. So a run with an altered package gets the verdict it would
get anyway, and `ok` says nothing of where the code came from. The tool observes results and does not judge whether
code is safe; it compares what it can with sources already on the machine, and names what it could not compare.
[ADR-0002](../../project/adr/0002-the-commit-and-what-differs-from-it.md) has the choice of what is compared.

## Calls made in writing (open to correction)

- **Verdict precedence**, one value per run: `refused > timeout > oom > disk_limit > pid_limit >
  interrupted > exit_nonzero > ok`. Output truncation is not a verdict: hitting the output cap stops capture, never kills, and
  sets `truncated: true` beside the verdict.
- **`interrupted` is a run the host lost sight of**: the container was stopped from outside, the
  release or a step after it failed, or a native process outlived the sweep. `refused` stays the proof that
  nothing ran, and it is still the verdict when the release reports that it never opened the workload's
  gate. The verdict keeps the duration, the output and the changed files, `interruption` says what
  happened, and `exitCode` and `signal` are `null`, because with the VM gone they are those of the host's
  own client.
  - A process that outlived the sweep can still hold the run's output open. What the host had read 2 s after
    the sweep is kept, with `truncated: true`.
  - It guarantees that no limit the host had seen is hidden: a timeout or a disk limit already observed,
    and an `oom` or a `pid_limit` in counters that were read, are the verdict instead.
  - A container that could not be stopped is asked again for 20 s, and then the host ends its VM: the one process of
    this user that serves the run's directory, and none when there is not exactly one. `interruption` says so even beside
    a limit such as `timeout`, and so does standard error. If the VM may still run after that, the run's directory is
    kept, and the next container run tries again.
  - It does not guarantee that no other limit was hit. `oom` and `pid_limit` come only from the guest's
    counters, read after the command ends; when they are lost, `peakMiB` is `null` and the reason says
    neither could be ruled out. A caller treats `interrupted` as a run that proved nothing, never as `ok`.
  - A workload that could end its VM, or keep the counters from being read, would turn its own `oom` into
    `interrupted`, never into `ok`. This is a known limit: the counters are read once, at the end, so what
    they held dies with the VM. Reading them while the command works would close it. The attempts made on
    `container` 1.8.0 all failed: signals to pid 1 and to every process, `reboot`, sysrq, writing to,
    unmounting or covering the cgroups, and exhausting processes and descriptors.
  - The read waits about 5 s for the workload's killed processes to go. If some are left, held by writes in
    flight to a slow disk, the counters are read all the same: a limit already counted is the verdict, and
    with none counted the run is `interrupted`.
  - A container stopped after the command ended, but before the host's last look at the disk, is
    `interrupted` too, with the peak that was read: that look was lost.
- **Input**: the command is an argv array, never a shell string (a caller wanting a shell passes
  `["sh","-c",…]` explicitly). A call gives a project path to clone, inline files
  (`{path: content}`) written into an empty workdir, or both.
- **One run spec, three ways in**: a run is described by a JSON document under
  a published JSON Schema. The CLI takes it as a file (`run --spec run.json`) or on stdin
  (`--spec -`), with flags as shorthand for small runs that build the same document; the MCP tool's
  input schema *is* that schema. A `validate` subcommand checks a spec against the schema and
  against the user's policy without running it, so a large or generated spec is rejected before
  anything starts.
- **Output**: besides the verdict, the list of files the run created or changed in its clone, with
  their content up to the output cap. The clone is destroyed after that is read.
- **The executable is also a queue**: a global memory budget across concurrent
  runs (default: a fraction of physical RAM) and a maximum number of parallel runs, both in the
  user's policy file (the author expects to keep parallelism at 1; since the app, the machine's free memory says how many, see
  [the queue](../reference/queue-and-status.md)). A run whose ceiling would
  exceed the budget, or that finds every slot taken, waits; the verdict records the time queued.
  Because CLI invocations and the MCP server are separate processes, the queue lives on disk, not in
  one process: slot files under the workdir, taken with `flock`, each holding its run's ceiling.
  No daemon. A slot held by a dead process is released by the lock itself.
- **Guest image** (apple-container): one default image prepared at setup, which is the only step
  that needs network; extra images come from an allowlist in the user's config, never from the
  caller.
- **Setup is an explicit step** (CLI `setup`, surfaced as a plugin slash command): signs the
  launchers, prepares the image, writes the config. Until it ran, every backend's `probe` fails and
  calls return `refused` naming the step.

## Left to the builder

- Crate layout, MCP library, CLI argument parser.
- How the watcher reads footprint (`proc_pid_rusage` `ri_phys_footprint` vs RSS) and its sampling
  interval; it must be measured against the gradual memory bomb below.
- Output caps (`maxBuffer`) defaults and truncation marking.
- Workdir location and cleanup policy of `<workdir>/<run-id>/` and the launchers' containers.
- Acceptance suite: the three hostile workloads already proven in the unkernel test
  (gradual memory bomb `awk 'BEGIN{s="x"; while(1){ s=s s } }'`, infinite loop, fork bomb) plus a
  tree-sitter workload — `parse` with a prebuilt grammar, since `fuzz` needs a compiler App Sandbox
  refuses — each with the verdict it must produce on each backend.
