---
vibe-ops-template: adr@2
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# ADR-0001: Launcher bundle ids under the `local.explosive-sandbox` prefix

| Field | Value |
|---|---|
| Status | Superseded by [ADR-0008](0008-containers-by-signer-emptied-by-the-app-itself.md) |
| Date | 2026-12-05 |
| Deciders | Danilo Borges |

---

## Context

The `macos-native` backend runs a workload through small launchers signed with App Sandbox at `setup`,
one per network profile. App Sandbox keys everything on the launcher's bundle id: each id gets its own
`~/Library/Containers/<id>/` directory, which the host process cannot move or delete once macOS has
created it. The project owns no internet domain, so the usual reverse-DNS form had nothing to stand on.

Three parts of the backend derive from the prefix (`BUNDLE_PREFIX` in `src/backend/native.rs`): the
bundle id of every launcher (`<prefix>.<profile>`), the per-user lock that serialises native runs and
the record of each container's original `Library` links (both under `~/Library/Caches/`, named with the
prefix), and the sweep that ends leftover processes by matching their container path.

## Decision

We will name every launcher `local.explosive-sandbox.<profile>`, and every file the native backend keeps
outside its data directory with the same prefix. The prefix does not change once released.

## Options considered

- **Option A — reverse DNS of a domain the project owns** — the conventional form; rejected because no
  domain is owned, and claiming one the project does not control invites a collision.
- **Option B — a per-install random prefix** — no collision with anything; rejected because the lock
  and the sweep would then depend on state written at `setup`, and a lost record would orphan
  containers the host cannot delete.
- **Option C (chosen) — the fixed `local.` prefix** — `local.` is the namespace macOS developers use for
  ids that are not published; stable across installs, so the lock, the sweep and the containers line up
  without any recorded state.

## Consequences

- A rename is a breaking change for every user: the old `~/Library/Containers/local.explosive-sandbox.*`
  directories stay behind and cannot be removed by the tool, and the sweep stops matching processes
  still running under the old ids. A rename therefore needs a migration that lists the old containers
  for the user to remove by hand.
- Another app that signs an id beginning with `local.explosive-sandbox.` would share the prefix; the
  sweep matches container paths by equality, not by prefix, so it never ends that app's processes.
- If the project later owns a domain, adopting it is a new ADR that supersedes this one and carries the
  migration above.

## Related

- Plan-001 (milestone 1), Track 5 — the native backend.
