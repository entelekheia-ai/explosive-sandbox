---
vibe-ops-template: plan@3
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# Plan-001: explosive-sandbox milestone 1 — a macOS sandbox runner that returns a typed verdict

| Field | Value |
|---|---|
| Status | Shipped |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Related | [design](../../../docs/explanation/sandbox-verdict-design.md) |

---

## Summary

Untrusted code — security tests, fuzzers, code a local model or Claude just wrote — has been run
directly on the author's Mac, and some of it has taken the machine down by exhausting memory.
This plan builds `explosive-sandbox`: one native Rust binary that serves a CLI and an
MCP server, runs a command in a disposable sandbox under a memory ceiling, and returns a typed
verdict of how it ended. Milestone 1 is macOS only, with two backends — Apple `container` (hard
ceiling, the default) and a native App Sandbox launcher (soft ceiling, for code that needs macOS
binaries) — and ships as a Claude Code plugin anyone can install. The design, its alternatives and
every measured fact it rests on are in the [design document](../../../docs/explanation/sandbox-verdict-design.md);
this plan does not repeat them.

## Goals

- `explosive-sandbox run --spec run.json` and the MCP tool `sandbox_run` return the same verdict for the
  same spec: `{verdict, exitCode, signal, peakMiB, durationMs, queuedMs, stdout, stderr, truncated,
  changedFiles, enforced}`.
- The four hostile workloads end with the verdict the acceptance table below names, on each backend,
  and the Mac stays responsive throughout.
- A caller cannot loosen the user's policy: a spec beyond it is `refused`, naming the policy key.
- The original project is never written: every run works on an APFS clone.
- A person who is not the maintainer installs the plugin from the marketplace, runs `setup`, and gets
  a verdict on a clean Mac.

## Scope

### In scope

- A new repository holding the Rust crate, its governance baseline and its commit gate.
- Backends `apple-container` and `macos-native`.
- Run spec as JSON under a published JSON Schema; `run`, `validate`, `schema`, `setup` subcommands;
  MCP tools `sandbox_run` and `sandbox_validate`.
- User policy file (ceilings, timeout, output cap, backends, network profiles, images, per-path
  rules, memory budget, maximum parallel runs) with tighten-only merge.
- On-disk run queue with a global memory budget.
- Release: Developer ID-signed and notarized macOS binary on GitHub Releases; plugin listed in a public
  Claude Code marketplace.

### Out of scope

- Linux, Windows and unkernel backends, and the Swift in-process `container` backend — later
  milestones; the backend trait is shaped for them now.
- Containing fork bombs on `macos-native` (a dedicated macOS user is the later fix); the verdict
  declares `enforced.pids: "none"` instead.
- Long-lived environments, cloud execution, judging whether the code under test is correct.
- A graphical surface — a Claude Code mod panel first, a menu-bar app later — over a run journal
  (JSONL in the data directory: queued, started, peaks, verdict). Orchard already shows the `es-…`
  containers but cannot see the queue, verdicts or native runs. Each run is one record of the journal,
  and its identifier is a `ref:` identifier (the ref-id scheme) derived from the record, so the panel,
  other tools and the verdict itself point at the same run; the random run id stays internal (work
  directory, container name). A plan of its own after milestone 1.

## Design

The design document holds the architecture; this section fixes what the tracks build against.

```mermaid
flowchart TD
  A[spec: CLI flags, --spec file, or MCP args] --> B[parse + JSON Schema]
  B --> C{policy: tighten-only}
  C -- beyond policy --> R[verdict: refused]
  C --> D{backend probe}
  D -- fails --> R
  D --> E[queue: slot file + memory budget]
  E --> F[stage: APFS clone and/or inline files]
  F --> G{backend}
  G -- apple-container --> H[container run, cgroup wrapper in guest]
  G -- macos-native --> I[signed launcher + watcher + pgid]
  H --> J[host timeout, output caps]
  I --> J
  J --> K[collect: exit, signal, peak, oom, changed files]
  K --> L[verdict by precedence, enforced copied from backend]
  L --> M[destroy clone, release slot]
```

**Crate layout.** One binary crate, modules by responsibility:

| Module | Owns |
|---|---|
| `spec` | `RunSpec`, `Verdict`, `Enforced` (serde + schemars); `schema` export |
| `policy` | the user policy file, tighten-only merge, `refused` reasons |
| `queue` | slot files under the workdir, `File::try_lock`, budget, `queuedMs` |
| `stage` | APFS clone (`cp -c -R` semantics), inline files, changed-file diff, cleanup |
| `backend` | `trait Backend { probe, prepare, run, kill, capabilities }` |
| `backend::container` | argument builder, runner, guest cgroup wrapper, OOM mapping |
| `backend::native` | launcher selection, watcher, process-group kill |
| `verdict` | precedence `refused > timeout > oom > pid_limit > exit_nonzero > ok`, truncation flag |
| `setup` | signs the three launchers, prepares the default image, writes the policy file |
| `cli`, `mcp` | clap front-end; `rmcp` stdio server whose tool input schema is `RunSpec`'s |

**Dependencies pinned by the survey (2026-12-04):** `rmcp` 3.12 (features `server`, `macros`,
`transport-io`), `schemars` 1.x (the major `rmcp` requires), `clap` 4.6 derive, `jsonschema` 0.64,
`libproc` 0.15 (`pidrusage::<RUsageInfoV4>` → `ri_phys_footprint`), `serde`/`serde_json`. Minimum
Rust 1.89, for `std::fs::File::try_lock`. Process groups through `CommandExt::process_group(0)`;
descendant listing through raw FFI to `proc_listchildpids`, which `libproc` does not wrap.

**Launchers.** `launcher/launcher.c` is the three-line `execv` program; three copies are built with
distinct embedded `Info.plist` bundle ids (`<id>.offline`, `<id>.net-client`, `<id>.net-server`) and
shipped unsigned. `setup` signs each ad-hoc with its entitlements: `app-sandbox`, network keys per
profile, read-only exceptions for runtime prefixes found at setup (`/opt/homebrew/` by default), and
a read-write exception for the workdir. Re-signing happens only when the runtime list changes.

**Acceptance table** (the contract Track 7 proves):

| Workload | apple-container | macos-native |
|---|---|---|
| gradual memory bomb, ceiling 512 MiB | `oom`, `peakMiB` ≈ ceiling, `enforced.memory: "hard"` | killed by the watcher, `oom`, `enforced.memory: "soft"` |
| infinite loop, timeout 3 s | `timeout` | `timeout` |
| fork bomb | `pid_limit` | not run; spec refused unless policy allows, `enforced.pids: "none"` |
| tree-sitter fuzz with a `.dylib` grammar | not applicable (macOS binary) | `ok` or `exit_nonzero`, original folder untouched |
| `curl` to any host, offline profile | non-zero exit, no egress | non-zero exit, no egress |

## Tracks

- [x] **Track 0 — Repository.** This repository brought to the baseline before any code landed: the
      governance skeleton, a licence, the agent map and the commit gate, with the npm package baseline
      declared skipped because the crate is Rust. Acceptance: `./scripts/check.sh; echo $?` prints `0`.
      Dossier: `001-track-0-repository` (closed dossier — `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/001-track-0-repository.md`).
- [x] **Track 1 — Prove the platform.** Apple `container` updated to 1.7.1. A probe script records,
      as facts in this plan's Decision Log: which network form blocks egress (`--network` with an
      `--internal` network, or a `none` value if 1.7.1 has one); that `--mount …,readonly` refuses
      writes; which `--ulimit` types are accepted; that the default image exposes cgroup v2
      `memory.peak` and `memory.events` to a child cgroup; container boot time per run. Acceptance:
      every later track's container assumption names the probe line that proves it.
      Dossier: `002-track-1-prove-the-platform` (closed dossier — `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/002-track-1-prove-the-platform.md`).
- [x] **Track 2 — Contract.** `spec`, `policy`, `verdict` modules; `schema` and `validate`
      subcommands. Acceptance: `cargo test` covers tighten-only merge (every loosening refused with
      its key), verdict precedence for each pair of simultaneous conditions, and schema round-trip.
      Dossier: `003-track-2-contract` (closed dossier — `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/003-track-2-contract.md`).
- [x] **Track 3 — Queue.** `queue` module. Acceptance: tests with two processes show the second
      waits while the first holds the only slot, a slot held by a killed process is released, and a
      run whose ceiling exceeds the remaining budget waits with `queuedMs > 0`.
      Dossier: `004-track-3-queue` (closed dossier — `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/004-track-3-queue.md`).
- [x] **Track 4 — apple-container backend.** Argument builder (pure, unit-tested against the Track 1
      facts), runner, guest cgroup wrapper, OOM mapping. Acceptance: the container column of the
      acceptance table passes in an integration suite gated on `container` being present.
      Dossier: `006-track-4-container-backend` (closed dossier — `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/006-track-4-container-backend.md`).
- [x] **Track 5 — macos-native backend.** Launchers, `stage`, watcher, host timeout, and a kill of
      every process in the launchers' sandbox containers (the process group alone let a child escape;
      two security reviews). Acceptance: the native column of the acceptance table passes; the
      original folder's checksum is unchanged after every run.
      Dossier: `005-track-5-native-backend` (closed dossier — `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/005-track-5-native-backend.md`).
- [x] **Track 6 — Setup, CLI and MCP.** `setup`, `run`, the `rmcp` server exposing `sandbox_run` and
      `sandbox_validate`. Acceptance: one spec run through the CLI and through the MCP server returns
      identical verdicts (ignoring durations); every backend returns `refused` naming `setup` before
      it ran.
      Dossier: `007-track-6-setup-cli-mcp` (closed dossier — `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/007-track-6-setup-cli-mcp.md`).
- [x] **Track 7 — Hostile acceptance and security review.** The full acceptance table on this Mac,
      with Activity Monitor's memory pressure staying out of red; then a security review of the whole
      branch. Acceptance: the table, plus every review finding fixed or recorded here with its reason.
      Dossier: `008-track-7-hostile-acceptance` (closed dossier — `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/008-track-7-hostile-acceptance.md`).
      Two review rounds; the LaunchServices escape on `macos-native` stays open and is reported as
      `best-effort` (Decision Log).
- [x] **Track 8 — Release.** Plugin manifest (`mcpServers` pointing at
      `${CLAUDE_PLUGIN_ROOT}/bin/explosive-sandbox`, state under `${CLAUDE_PLUGIN_DATA}`), a `setup`
      slash command, the small committed shim at `bin/explosive-sandbox`, `install.sh`, Developer ID
      signing and notarization in the release workflow, and the marketplace listing, as the Decision Log
      entry on how the plugin is released fixes. Acceptance: install from the marketplace on a clean
      macOS account, `setup`, and a verdict for the memory bomb.
      Shipped as `v0.1.0`; the install was accepted on the maintainer's own account.
      ~~The clean-account install and a 512–2048 px icon~~ — cut from this milestone, deferred by the
      maintainer; both are open below and pass to the next plan.
      Dossier: `009-track-8-release` (closed dossier — `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/009-track-8-release.md`).
- [x] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check, the tracking
      issue closed. The plan file itself is kept. Stays unchecked until the plan is actually closed; a
      track list that is otherwise complete but has this box open is not finished.

## Success criteria

- `explosive-sandbox run --spec bomb.json` with a 512 MiB ceiling returns `"verdict": "oom"` on both
  backends, and the Mac stays usable.
- `explosive-sandbox validate --spec loose.json`, where the spec asks for more than the policy allows,
  exits non-zero and names the policy key.
- `cargo test` passes in the new repository; its integration suite passes on a Mac with `container`
  1.7.1 and `setup` done.
- A fresh macOS account installs the plugin from the marketplace and gets the same verdicts.

---

## Decision Log

- Decision: Rust core in one binary for CLI and MCP; per-platform backends behind a trait; Swift only
  later, as the in-process Apple backend, through the C ABI; the unkernel backend later as an
  out-of-process JS host, so the core never loads a JavaScript runtime.
  Rationale: native performance for a process that mostly manages non-JS work, and a core that ports
  to Linux and Windows, where native hard memory ceilings exist (cgroup v2, Job Objects).
  Date / Author: 2026-12-04 / Danilo Borges
- Decision: native backend isolation through App Sandbox launchers (one per network profile, signed
  once at setup), never `sandbox-exec`.
  Rationale: `sandbox-exec` is deprecated; App Sandbox is the documented route to the same kernel
  mechanism, measured working on the author's Mac through an ad-hoc signed launcher with an embedded
  `Info.plist`.
  Date / Author: 2026-12-04 / Danilo Borges
- Decision: fork bombs on `macos-native` are not contained in milestone 1; the verdict says so.
  Rationale: macOS has no per-tree process limit; a dedicated user is a later milestone.
  Date / Author: 2026-12-04 / Danilo Borges
- Decision: policy belongs to the user's config; callers only tighten; default backend
  `apple-container`.
  Rationale: the caller may be a model writing harmful code.
  Date / Author: 2026-12-04 / Danilo Borges
- Decision: a run is a JSON document under a published schema — CLI file or stdin, flags as
  shorthand, the MCP input schema identical — with `validate` checking a spec before it runs.
  Rationale: large or generated specs, one contract for every entry point.
  Date / Author: 2026-12-04 / Danilo Borges
- Decision: the binary is also a queue (memory budget, maximum parallel runs, both in the policy),
  kept on disk as locked slot files, with no daemon.
  Rationale: CLI invocations and the MCP server are separate processes.
  Date / Author: 2026-12-04 / Danilo Borges
- Decision: the product, its repository, crate and binary are named `explosive-sandbox`; licence
  Apache-2.0; the repository stays local, with no remote, until Track 8; Track 1 may pull `alpine`,
  `node:alpine` and `python:alpine`.
  Rationale: answered by the maintainer before work started.
  Date / Author: 2026-12-04 / Danilo Borges

- Decision: the apple-container backend rests on these facts, each a line of
  `scripts/probe-container.sh` on `container` 1.7.1 (commit a15b460), all PASS:
  `--network none` leaves the guest with `lo` only and blocks egress by IP (`net-none`), so the
  offline profile uses it and no `--internal` network is created; a readonly bind mount reads and
  refuses writes and creates (`mount-readonly`), and a bind mount source must be a directory
  (`mount-dir-only`), so the backend mounts the staged directory, never a file; `--ulimit` accepts
  every type but `as` (`ulimit-types`); `nproc` binds a non-root uid and not uid 0 (`nproc-user`,
  `nproc-root`); the guest root cgroup is v2 with `memory.max` equal to `--memory` and
  `memory.peak`, `memory.events` and `pids.*` present (`cgroup-root`); a memory bomb exits 137 with
  `oom_kill 1` and `memory.peak` at the ceiling (`oom-kill`); a child cgroup whose `pids.max` is 32
  holds a root workload at 32 (`cgroup-child-pids`). Consequences: the offline profile is `--network
  none`; the fork bomb row of the acceptance table can report `pid_limit` with `enforced.pids: "hard"`
  only once Track 4 proves one arrangement end to end — the workload confined by a limit it cannot
  rewrite, and a root process outside the workload reading `memory.*` and `pids.*` after it ends.
  Two arrangements are ruled out already: busybox `setpriv` in `alpine` cannot change uid (it takes
  capability options only), and a workload started with `--user` that exhausts `nproc` takes its own
  shell down with it, so it cannot report its cgroup counters. Informational: boot is 470–515 ms per
  run (`boot-ms`), and the guest sees 359 MiB of memory for `--memory 256M` (`vm-memtotal`), so the
  global memory budget counts the request plus a VM overhead the host side has not measured yet.
  Rationale: Track 1's acceptance — every later container assumption names the probe line it rests on.
  Date / Author: 2026-12-04 / Claude (a ruling of the implementation run, not a maintainer decision)

- Decision: a `project` is admitted only under a policy list, for every backend: a new
  `projectPaths` key (absolute paths; empty by default, so a `project` is refused until the user lists
  one). On top of it, `masks`: glob patterns the user owns (`.env`, `.env.*`, keys and the like),
  matched against paths relative to the project root; every match is removed from the run's clone
  before the workload starts, so a masked file never enters either backend. The container backend
  therefore mounts the clone, never the original. `nativePaths` stays as the narrower list that also
  admits `macos-native`.
  Rationale: answered by the maintainer when Track 2's security review showed any caller could mount
  any host folder and print it; the masks are the maintainer's addition ("listas de sobreposição …
  desativar por máscaras, tipo o .env").
  Date / Author: 2026-12-04 / Danilo Borges

- Decision: `macos-native` keeps its claims in milestone 1 only if a spike holds — the launcher stacks
  a second sandbox profile that denies the LaunchServices services before `execv`, and the `open Z.app`
  reproduction then fails to escape. If the spike fails, native becomes a trusted-code backend:
  `filesystem`, `network` and `tree` report `best-effort`, and the docs send hostile code to
  `apple-container`. The remaining native review findings are fixed either way.
  Rationale: answered by the maintainer after the LaunchServices escape was reproduced (verdict `ok`,
  `filesystem: clone`, while the app ran unsandboxed and wrote the original project).
  Date / Author: 2026-12-04 / Danilo Borges

- Decision: the container's disk use is bounded on the host by a new policy key `diskMiB`; the watcher
  measures the run's clone and kills the run past it, with a new verdict kind `disk_limit`.
  Rationale: the maintainer asked first whether the VM itself has a maximum disk size. Apple
  `container` 1.7.1 offers none (`container run --help`: memory, `--read-only`, `--tmpfs`,
  `--shm-size`, mounts), and `/work` is a host directory bind-mounted into the guest, so a VM disk cap
  would not bound it anyway; the maintainer's fallback was "limite disk".
  Date / Author: 2026-12-04 / Danilo Borges

- Decision: the native memory-bomb row leaves `scripts/acceptance.sh` and the acceptance table; the
  small native memory integration test stays.
  Rationale: answered by the maintainer — the repository guardrail admits a hostile workload only where
  `enforced` is `hard`, and the native ceiling is `soft` (peak 777 MiB against 512).
  Date / Author: 2026-12-04 / Danilo Borges

- Decision: the container backend gets two disk modes. **Soft** (milestone 1): the run's APFS clone,
  its size polled by the host, `enforced.disk: soft`. **Hard** (after milestone 1): the project copied
  into a per-run sparse APFS disk image (`hdiutil`, attached `-nobrowse` under the data directory) and
  that mount bound into the guest, so the kernel refuses writes past `diskMiB` — `enforced.disk: hard`.
  The caller picks per run, the way launchers are picked per profile: soft for workloads not expected
  to attack the disk (a memory test), hard for fully untrusted code or a disk attack.
  Rationale: the maintainer, after the probe — a 64 MiB sparse image stopped a 200 MiB write at
  61 MiB, 1.2 s to create and attach; a sized `container volume` held too but is ext4 the host cannot
  read (no `changedFiles`, no masks) and came out at 126 MiB for `-s 64M`. Soft keeps the clone's zero
  copy cost; hard pays a copy proportional to the project. A host that dies leaves the image attached,
  so the start-of-run sweep must detach it.
  Date / Author: 2026-12-04 / Danilo Borges

- Decision: the soft disk ceiling also counts files the guest deleted while still holding them open.
  The host reads, through `libproc`, the open files of the run's `com.apple.Virtualization.VirtualMachine`
  process under the clone path, sums their allocated blocks, and deduplicates by inode with the walk of
  the clone. Nothing runs inside the VM for it, so the workload has nothing to kill or forge; a VM
  process the host cannot identify refuses the run.
  Rationale: the second security round wrote 1000 MiB into a deleted-open file under a 128 MiB ceiling
  with verdict `ok`; probed by hand, the VM process holds that file open under the clone path
  with its size. The maintainer chose the host-side read over a guest-side root exec, which a guest
  that turns root could forge.
  Date / Author: 2026-12-04 / Danilo Borges

- Decision: the plugin is compiled and released on GitHub, never committed built. The repository's
  plugin tree carries the manifest, the `/setup` command and a small committed shim at
  `bin/explosive-sandbox`; on first run the shim downloads the release tarball for the plugin's own
  version into `${CLAUDE_PLUGIN_DATA}`, verifies a sha256 pinned in the repository for that version and
  the binary's Developer ID signature and notarization (`codesign --verify`, `spctl`), then execs it;
  `/setup` does the same download and then signs the launchers; an `install.sh` (brew-style) serves the
  CLI outside Claude Code. Replaces the open question on how a marketplace install gets a built tree
  (a `release` branch written by CI, a release tarball named by the marketplace entry, or a signed
  `bin/` committed on `main`). Status: implemented locally — the shim, `bin/release.sha256`, `/setup`
  through the shim and `install.sh`. The pin for a version is committed after its release run, which
  prints it in the release notes, so the marketplace entry names a commit that carries it; the path that
  accepts a notarized binary runs for the first time on that release.
  Rationale: nothing built enters git, the marketplace installs from a plain git ref, and the
  `plugin-root-paths` check, switched off in `vibeops.config.mjs` because `bin/` does not exist in the
  repository, can be re-armed once the shim is there.
  Date / Author: 2026-12-04 / Danilo Borges (the maintainer's proposal)

- Decision: the release workflow commits the version's `<version> <sha256>` line to
  `bin/release.sha256` on the default branch itself, right after publishing the tarball. The release
  repository is `entelekheia-ai/explosive-sandbox`.
  Rationale: the tarball is built after the tag, so the tagged commit cannot carry its checksum; a manual
  pin commit left a window in which an update to a bumped version found no pin and broke a working
  install, and a marketplace entry naming the tag would always refuse. The window that remains is the
  release run itself. Rejected: keeping the newest verified release when the new one has no pin (hides a
  failed release), and a manual bump-plus-pin commit (a step a person forgets).
  Date / Author: 2026-12-04 / Danilo Borges

- Decision: the Developer ID team is a repository variable (`TEAM_ID`), never a constant in the code.
  The release workflow signs with it, verifies the signature against it and writes it into the pin
  line, `<version> <sha256> <team id>`; the shim refuses a version whose line carries no team and
  accepts only a binary signed by that team.
  Rationale: a fork signs with its own Apple ID by setting its own variable, without editing the shim,
  and the team check holds offline where `spctl` may need a network.
  Date / Author: 2026-12-04 / Danilo Borges

## Open questions

- **Track 8 — what is left of the outward half** (carried to the next plan). `v0.1.0` is released (2026-12-04): the run signed,
  notarized, published and pinned `bin/release.sha256` on `main` by itself, and the committed shim then
  downloaded it, accepted it (`TeamIdentifier=WKLPC7FNAD`, `source=Notarized Developer ID`), ran `setup`
  and returned `oom`, `memory: hard` for the memory bomb through MCP; `curl … install.sh | sh` installs
  and sets up the same way. The plugin is listed in the `entelekheia` marketplace (`entelekheia-ai/skills`,
  pull request #20, 2026-12-04), and installs from it: on the maintainer's own account,
  `claude plugin install explosive-sandbox@entelekheia`, the plugin's `setup` command line against
  `${CLAUDE_PLUGIN_DATA}`, and the memory bomb through its MCP server as inline `files` returned `oom`,
  exit 137, `memory: hard`. Left: the same on a clean macOS account (deferred by the maintainer), and a
  512–2048 px icon.

## Outcomes & Retrospective

Milestone 1 shipped as `v0.1.0` on 2026-12-04, released by its own signed and notarized workflow and
listed in a public Claude Code marketplace. Against the goals:

- **Same verdict from the CLI and the MCP tool** — met: one `run` path behind both surfaces, and the
  memory bomb returned `oom`, exit 137, `memory: hard` through each.
- **The hostile workloads end with the acceptance table's verdict on each backend, the Mac responsive**
  — met for the table as amended: the native memory-bomb row left it (Decision Log), because the native
  ceiling is soft and the bomb peaked at 777 MiB against 512. The success criterion asking for `oom` "on
  both backends" was wrong in that direction: it assumed a soft ceiling would hold a bomb. Every row
  that remains passes on this Mac.
- **A caller cannot loosen the policy** — met: a looser spec is `refused` naming the policy key, from
  every surface.
- **The original project is never written** — met on `apple-container`; on `macos-native` an app the
  project ships can still reach it through LaunchServices, so that backend reports `filesystem` and
  `network` as `best-effort` instead of claiming isolation it does not have.
- **Someone who is not the maintainer installs it on a clean Mac** — not met. The install, `setup` and a
  verdict were accepted on the maintainer's own account; the clean-account run was deferred by the
  maintainer, as was a 512–2048 px icon. Both pass to the next plan (Open questions).

Closure work after the release: the review of the task records found seven known limitations (an
unbounded drain after a surviving process chain, container stages orphaned by a killed host, no SPDX
check in the gate, launcher `Library` state kept between native runs, the init image fetched on the
first run, a stale crate-wide lint allowance, a duplicated output reader). All seven were fixed rather
than carried, and an adversarial security review of the fixes found a workload-set ACL that could block
the next native run and links that carried data across runs; both were fixed, with tests for each fix
proved to fail without it. What the work taught went to `project/log/`, ADR-0001, `AGENTS.md` and the
design document.

---

## Related

- [Design document](../../../docs/explanation/sandbox-verdict-design.md)

- Task dossiers closed and removed per the task lifecycle (`Planned → In Progress → Done → file removed, git history is the archive`):
  - `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/001-track-0-repository.md`
  - `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/002-track-1-prove-the-platform.md`
  - `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/003-track-2-contract.md`
  - `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/004-track-3-queue.md`
  - `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/005-track-5-native-backend.md`
  - `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/006-track-4-container-backend.md`
  - `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/007-track-6-setup-cli-mcp.md`
  - `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/008-track-7-hostile-acceptance.md`
  - `git show 678ee611197a83405b0df2e799f01a22fd84dcfb:project/tasks/009-track-8-release.md`
