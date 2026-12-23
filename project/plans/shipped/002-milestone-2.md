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

# Plan-002: Milestone 2 — a container system that starts when asked, a hard disk ceiling, visible VMs

| Field | Value |
|---|---|
| Status | Shipped |
| Created | 2026-12-08 |
| Author | Danilo Borges |
| Depends on | [Plan-001](./001-sandbox-verdict-milestone-1.md) |

---

## Summary

Milestone 1 shipped a sandbox that works once the machine is prepared, and a clean-account install
showed where preparation still falls on the user. Apple's container system stops at every logout and
restart, so the first sandbox call of a new login session comes back `refused` and the user has to find
and run `container system start` by hand. The container backend's disk ceiling is soft: the host polls
the run's clone and kills the run past `diskMiB`, which a fast enough write can outrun. And the VMs the
backend starts look like any other container in a container manager, with nothing saying they belong to
a sandbox run. This plan makes starting the container system a decision the user takes once — in the
policy file, mirrored in the plugin's settings — with an in-session prompt for the case they chose to
refuse; adds the hard disk mode Plan-001 designed and deferred; and labels the backend's VMs so a
container manager can show them as sandboxes.

## Goals

1. With `containerService: "start"` in `policy.json`, a run on `apple-container` whose container system
   is stopped starts it and runs; with `"refuse"` (the default) it comes back `refused`, naming the key,
   exactly as today.
2. The Claude Code plugin exposes the same choice as a setting the user is asked for when the plugin is
   enabled, and the server applies the stricter of the setting and the policy file.
3. In a Claude Code session, a `sandbox_run` refused because the container system is stopped offers to
   start it; on yes the system starts and the call is retried, on no the refusal stands.
4. A run that asks for the hard disk mode cannot write past `diskMiB` on the container backend, and its
   verdict reports `enforced.disk: hard`; a host that dies mid-run leaves no disk image attached after
   the next run starts.
5. Every VM the container backend starts carries labels a container manager reads to show it as a
   sandbox, its owner and its network profile.

## Scope

### In scope

- The policy key `containerService` and its enforcement in the container backend's probe.
- The plugin's `userConfig` setting that mirrors it, and its path to the MCP server.
- A Claude Code mod in the plugin that turns that refusal into a question.
- The hard disk mode on `apple-container`: the spec field, the policy floor, the per-run disk image, the
  verdict, and the sweep of images left attached.
- Labels on the container backend's VMs.

### Out of scope

- A dedicated macOS user for `macos-native` runs. The container backend already reports `pids: hard`,
  and a fork bomb belongs there.
- A library surface (a Rust crate API or bindings) beside the CLI and the MCP server.
- A plugin icon.
- New backends: a unikernel, Linux, Windows, or an in-process Swift backend over Apple's
  Containerization framework.
- A `container` CLI plugin that adds an `explosive-sandbox` subcommand to Apple's `container` tool.
- Installing the container system's kernel without asking. The first start on an account downloads
  about 680 MB; neither the binary nor the mod downloads it silently.

## Design

### Starting the container system

`containerService` is a new top-level key of the policy in `src/policy.rs`, an enum with two values,
`refuse` and `start`, defaulting to `refuse` so an existing `policy.json` keeps today's behaviour. It
answers one question: may this tool start Apple's container system when it finds it stopped? The rest of
the policy bounds what a run may do; this key bounds what the tool may do to the machine, which is why
it is the user's and lives in the same file.

The container backend's check in `src/backend/container.rs` (`ContainerBackend::check`, reached through
`probe`) already tells a stopped system apart from a missing image. On a stopped system it reads the
resolved value: `refuse` returns the refusal it returns today, naming `containerService` as the key that
would allow it; `start` runs `container system start --disable-kernel-install`, waits for it, and checks
again. The flag is the point: on an account whose kernel was never installed the command fails instead
of asking a question nobody can answer from inside the MCP server, and the run is `refused` naming
`setup`, which is where the kernel download is explained. A start that fails is a refusal carrying the
command's own message; a start that succeeds but leaves the system unready refuses the same way. Nothing
ever falls back to another backend.

The plugin mirrors the key as a `userConfig` entry in `.claude-plugin/plugin.json`: a string named
`container_service`, options `refuse` and `start`, default `refuse`. Claude Code asks for it when the
plugin is enabled and keeps it editable afterwards; the manifest passes it to the server as
`EXPLOSIVE_SANDBOX_CONTAINER_SERVICE=${user_config.container_service}` in the `env` block. The server
combines the two sources with the policy file's rule that input can only tighten: `start` only when both
say `start`, `refuse` when either says `refuse`. An unset or unknown environment value counts as absent,
not as `refuse`, so the CLI outside the plugin reads the policy file alone; a value that is present and
unknown is refused at startup naming the variable, the way a malformed policy is.

The mod is a hooks module the plugin ships under `hooks/`, declared in `hooks/hooks.json`. It wraps tool
calls whose name matches the plugin's MCP tools, lets the call run, and reads the result. When the
result is a `refused` verdict whose reason is the stopped container system, it asks the user, through
the client's own question UI, whether to start it now. On yes it runs `container system start` — without
`--disable-kernel-install`, because the user is at the keyboard and the question states the download
size when no kernel is present — and repeats the call once; on no, or when the start fails, it returns
the original refusal unchanged. The mod changes nothing in the policy and cannot widen it: what it does
is what the user would type in a terminal, after the user said yes. Modules run in the CLI, the desktop
app and the VS Code extension, and not in `-p`, WSL or SSH sessions; there the refusal arrives as it does
today, and its text already names the command.

```mermaid
flowchart TD
    A[run on apple-container] --> B{container system running?}
    B -- yes --> R[run]
    B -- no --> C{policy AND plugin setting both say start?}
    C -- yes --> D[container system start --disable-kernel-install]
    D --> E{started and ready?}
    E -- yes --> R
    E -- no --> F[refused: command's message, or setup when no kernel]
    C -- no --> G[refused: names containerService]
    G --> H{mod loaded in this client?}
    H -- no --> I[user sees the refusal]
    H -- yes --> J{user says start?}
    J -- no --> I
    J -- yes --> K[container system start] --> L{started?}
    L -- yes --> M[call repeated once]
    L -- no --> I
```

### The hard disk mode

Plan-001 decided the shape and measured it: a per-run sparse APFS disk image, created with `hdiutil` at
`diskMiB`, attached with `-nobrowse` under the data directory, the project copied into it with the
policy's masks removed, and that mount bound into the guest at the place the clone is bound today. The
kernel refuses writes past the image's size, so the verdict can claim `enforced.disk: hard`. A 64 MiB
image stopped a 200 MiB write at 61 MiB and took 1.2 s to create and attach.

The mode is a run spec field, `limits.disk`, with the values `soft` and `hard`, and a policy floor of the
same name. A request can only tighten: `hard` under a `soft` floor runs hard; `soft` under a `hard` floor
is `refused` naming the key. The default floor is `soft`, so existing specs run as they do today. Only
`apple-container` offers `hard`; `macos-native` refuses a `hard` request rather than running it soft.

The stage gains a third constructor beside `Stage::create_masked`, which builds the masked copy inside
the attached image instead of an APFS clone; the AGENTS.md invariant on stage constructors gains it in
the same commit. The cost the clone avoided comes back: a hard run copies the project, in time and
space proportional to its size. `changedFiles` keeps working because the host reads the mounted image.
The soft watcher keeps running in hard mode, since it also counts open-but-deleted files, and a kill it
issues is still `disk_limit`.

The image is detached and deleted when the run ends, whatever the verdict. A host that dies mid-run
leaves it attached, so the start-of-run sweep that already removes stale work directories also lists
images attached under `work/container/` and detaches them. It acts only on mount points under the data
directory, and it never follows a path from inside a run directory.

### Labels on the VMs

The container backend's `container run` invocation in `src/backend/container.rs` gains
`--label com.orchard.sandbox=true`, `--label com.orchard.sandbox.owner=explosive-sandbox` and
`--label com.orchard.sandbox.network=none`: the backend refuses every network profile but `offline`, so
the value is a constant. Orchard, a container manager for Apple's container system, reads these three to
show a VM as a sandbox with its owner and network. As shipped, Orchard 2.7.1 lists the VM as a sandbox
but still displays it as "Egress open", network NAT; the VM has only `lo` and reaches nothing, so the
display is Orchard's, not a leak. Labels are metadata on
the host's side; the guest cannot see or change them. Nothing in the binary depends on Orchard being
installed.

## Tracks

- [x] **Track 1 — The `containerService` key and its plugin mirror.** Task: 010 (closed dossier — `git show 376149e84f588db4930d383eac3dd1bd09f4ad65:project/tasks/010-track-1-container-service.md`). Adds the policy key with its
      schema and default, the start path in the container backend's check, the environment variable and
      its combination with the policy, and the `userConfig` entry in `.claude-plugin/plugin.json`. At the
      end, a stopped container system with both sources at `start` runs; any `refuse` gives today's
      refusal naming the key; a missing kernel gives a refusal naming `setup`. Unit tests cover the
      combination table and the refusal texts; an integration test stops the system and runs once per
      value.
- [x] **Track 2 — The mod that asks.** Task: 013 (closed dossier — `git show 376149e84f588db4930d383eac3dd1bd09f4ad65:project/tasks/013-track-2-the-mod-that-asks.md`). Adds `hooks/hooks.json` and the hooks module, and teaches
      `scripts/package-plugin.sh` to ship them. At the end, in a desktop or CLI session with the plugin
      at `refuse`, a `sandbox_run` against a stopped system asks, starts it on yes and returns the
      retried run's verdict, and returns the refusal unchanged on no. Its first act is to print the
      result `next(e)` returns for a refused call, since the shape the module reads is unverified.
- [x] **Track 3 — The hard disk mode.** Task: 012 (closed dossier — `git show 376149e84f588db4930d383eac3dd1bd09f4ad65:project/tasks/012-track-3-hard-disk-mode.md`). Adds `limits.disk` to the spec and its policy floor, the
      image-backed stage constructor, the backend's `enforced.disk` per run, the detach at the end of a
      run and the sweep at the start of the next. At the end, a hard run writing past `diskMiB` ends
      with `disk_limit` or a write error the workload sees, never more bytes on the host than the
      image's size, and `enforced.disk: hard`; a killed host leaves no attached image after the next run.
      A security review attacks it before it merges.
- [x] **Track 4 — Orchard labels.** Task: 011 (closed dossier — `git show 376149e84f588db4930d383eac3dd1bd09f4ad65:project/tasks/011-track-4-orchard-labels.md`). Adds the three labels to the run invocation and a unit test on the
      argument list. At the end, a run's VM shows in Orchard as a sandbox, checked by the maintainer.
- [x] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file
      itself is kept. Stays unchecked until the plan is actually closed; a track list that is otherwise
      complete but has this box open is not finished.

## Success criteria

- `cargo test` passes, and `cargo test --features integration` passes on a machine with the container
  system running and `alpine` pulled.
- With the system stopped (`container system stop`), `explosive-sandbox run --spec bomb.json` returns
  `refused` naming `containerService` under the default policy, and returns `oom` after
  `"containerService": "start"` is written to `policy.json`.
- `explosive-sandbox schema policy` lists `containerService`; `explosive-sandbox schema run-spec` lists
  `limits.disk`.
- A spec with `"limits": { "diskMiB": 64, "disk": "hard" }` that writes 200 MiB returns a verdict with
  `enforced.disk` equal to `hard` and leaves `hdiutil info` with no image under the data directory.
- `./scripts/check.sh; echo $?` prints `0`.

---

## Decision Log

- Decision: `macos-native` refuses any explicit `limits.disk`, keyed `disk`, as it refuses `diskMiB`;
  a hard disk mode for native is left to a later probe.
  Rationale: the final review found native accepting `disk: soft` and echoing it from `validate` while it
  enforces no disk ceiling. A hard mode for native would need the launcher's own sandbox container
  (`~/Library/Containers/<bundle>/Data`, its `HOME` and `TMPDIR`) on the run's image too, which nobody
  has measured, and would still sit inside `filesystem: best-effort`.
  Date / Author: 2026-12-08 / Danilo Borges

- Decision: starting the container system is a policy key, `containerService` (`refuse` | `start`,
  default `refuse`), mirrored by the plugin's `userConfig`; the server takes the stricter of the two.
  Rationale: the maintainer asked that the plugin's constraint file carry the choice and that the
  plugin's settings reflect it. Starting a system service is an action on the machine, so the default
  stays at today's behaviour and the more cautious source wins.
  Date / Author: 2026-12-08 / Danilo Borges

- Decision: when the choice is `refuse`, a Claude Code mod in the plugin intercepts the refusal, asks
  the user and starts the system on yes.
  Rationale: the maintainer's design — the refusal stays the default, and the user who is at the
  keyboard gets a one-click way through instead of a command to copy. Outside clients that load modules,
  the refusal's text names the command.
  Date / Author: 2026-12-08 / Danilo Borges

- Decision: the binary starts the system with `--disable-kernel-install`; only the mod, after asking,
  may let the first start download the kernel.
  Rationale: the first start on an account downloads about 680 MB, and inside the MCP server nobody can
  answer the question it asks. A refusal naming `setup` is honest; a silent download is not.
  Date / Author: 2026-12-08 / Danilo Borges

- Decision: how the work is carried out. Track 1 goes to an implementer subagent behind the `cargo test`
  and `./scripts/check.sh` gate. Track 2 stays in the main loop, because the module's result shape is
  unverified and has to be probed in a live session. Track 3 goes to a track lead, which writes its own
  micro design and red tests, and gets a security review on the strongest model before it merges.
  Track 4 stays in the main loop; the maintainer checks the labels visually.
  Rationale: agreed with the maintainer on 2026-12-08. Track 1 is a closed contract that fits in a
  paragraph; Track 3 touches the stage, the backend, the verdict and the sweep, and its failure mode is a
  security property.
  Date / Author: 2026-12-08 / Danilo Borges

## Outcomes & Retrospective

Every goal is met, checked against the plan's own text on 2026-12-09:

1. **`containerService`.** With the system stopped, a memory bomb on `apple-container` came back
   `refused` naming `containerService` under `refuse`, and `oom` (peak 256 MiB, `enforced.memory: hard`)
   once the policy said `start`; the integration suite stops the system and runs once per value. A
   missing kernel is refused naming `setup`, a case the plan named and the review sharpened: the
   container tool's own start succeeds without a kernel, so the check reads the kernel's file instead.
2. **The plugin setting.** `container_service` in the plugin's `userConfig` reaches the server as an
   environment variable, and the stricter of it and the policy wins; the combination table is unit
   tested.
3. **The mod.** Accepted live in a CLI session: a stopped system, the question naming the kernel
   download, *Start it*, and the repeated run returned `ok`. Its tests reach the yes, no and failed-start
   paths, and fail with `register` removed. The plan expected the module to read the refusal from
   `next(e)` once; the probe showed `next(e)` may run twice, so the module repeats the call itself.
4. **Hard disk mode.** A 64 MiB hard run writing 200 MiB stopped at 61 MB with `enforced.disk: hard`,
   and `hdiutil info` listed no image under the data directory afterwards; the sweep detaches an image a
   dead host left. The plan's acceptance allowed `disk_limit` or a write error; only the write error
   happens, because the kernel stops the write with space still reported free, so the backend never
   infers `disk_limit` from free space. Two refusals came out of the final review: a hard run on a stage
   without an image, and any explicit `disk` on `macos-native`, which has no image to put the run on.
5. **Orchard labels.** The VM shows in Orchard as a sandbox owned by `explosive-sandbox`. The network
   label is the constant `none`, since the backend runs only `offline`; Orchard still displays the VM as
   egress-open, which is its display and not a leak.
   *Corrected 2026-12-22:* the value was the cause. Orchard accepts only `nat`, `host-only` and
   `allowlist`, and falls back to `nat` for anything else, so `none` read as open egress. The label is
   now `host-only`. The VM never had a network.

Every success criterion ran: `cargo test` and `cargo test --features integration`, the stopped-system
`refused`/`oom` pair above, both schemas listing the new keys, the hard-run check, and
`./scripts/check.sh` exiting `0`.

**What stays open.** The deferred minors recorded in the closed dossiers — among them that `setup`
ignores `containerService`, and that the sweep detaches a mount point outside the data directory — go to
the next plan. A graphical surface showing the run queue was expected in this milestone and never
entered the plan; it is the next plan's subject. A native disk ceiling (an image under the native
launcher's own data directory) is an experiment for later, not a commitment.

---

## Open questions

*None open.* Track 2's question — whether the module repeats the call itself — was answered by its probe:
`next(e)` may run twice, so it does (013 (closed dossier — `git show 376149e84f588db4930d383eac3dd1bd09f4ad65:project/tasks/013-track-2-the-mod-that-asks.md`)). The final review's question on an explicit
`disk` for `macos-native` was answered in the Decision Log.

## Related

- [Plan-001](./001-sandbox-verdict-milestone-1.md) — the two disk modes and the measured probe
  behind the hard one.

- Task dossiers closed and removed per the task lifecycle (`Planned → In Progress → Done → file removed, git history is the archive`):
  - `git show 376149e84f588db4930d383eac3dd1bd09f4ad65:project/tasks/010-track-1-container-service.md`
  - `git show 376149e84f588db4930d383eac3dd1bd09f4ad65:project/tasks/011-track-4-orchard-labels.md`
  - `git show 376149e84f588db4930d383eac3dd1bd09f4ad65:project/tasks/012-track-3-hard-disk-mode.md`
  - `git show 376149e84f588db4930d383eac3dd1bd09f4ad65:project/tasks/013-track-2-the-mod-that-asks.md`
