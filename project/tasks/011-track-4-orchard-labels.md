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

# Task: Track 4 — Orchard labels on the container backend's VMs

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-08 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-002](../plans/002-milestone-2.md), Track 4 |

---

## Context

Orchard, a container manager for Apple's container system, shows a container labelled
`com.orchard.sandbox=true` as a sandbox, with `com.orchard.sandbox.owner` and
`com.orchard.sandbox.network` beside it. The container backend's VMs carry no label today, so they look
like any other container. Plan-002 Track 4 adds the three labels to the start invocation in
`src/backend/container.rs`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The three `--label` pairs on the start invocation, with a unit test on the argument list | S |
| 2 | P0 | The maintainer sees a run's VM as a sandbox in Orchard | S |

## Implementation order

Main loop, per the plan's Decision Log.

- [x] P0 — labels and unit test (`start_is_a_detached_removable_init_container_with_no_network_and_headroom`)
- [x] P0 — visual check in Orchard by the maintainer (2026-12-08: listed under Sandboxes, managed by `explosive-sandbox`)

## Surprises & Discoveries

- Reviewed: 925fe21..4271572 (final review point, two reviewers split by concern: Rust backend under security+architecture, the mod under tests+product-claims).
- Ruling: the network label is the constant `none` — the backend refuses every profile but `offline` and
  always passes `--network none`, and `none` is one of the network words the installed Orchard binary
  carries (`strings` on `/Applications/Orchard.app`, beside `open`, `host`, `internet`). Cost if wrong:
  Orchard shows the network as unknown; the label is changed in one line.
- Ruling: the owner label is `explosive-sandbox`, the product's name, the same in the CLI and the plugin.
  Cost if wrong: one line.

- Observation: Orchard shows the backend's VM as "Egress open", network "NAT", although the VM has no
  network. It appears to derive egress from the container's network list and to read an empty list as
  the default NAT network; the `com.orchard.sandbox.network=none` label does not change that display.
  Evidence: on the run `es-r36000-…` (2026-12-08), `container inspect` reported `networks: []`, `ip addr`
  inside the guest listed only `lo`, and `wget -T 3 http://1.1.1.1` failed; Orchard 2.7.1 showed the same
  VM as "Egress open". The verdict's `enforced.network: blocked` is right; Orchard's display is not.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
