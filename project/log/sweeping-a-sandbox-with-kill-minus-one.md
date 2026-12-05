---
vibe-ops-template: log@2
name: sweeping-a-sandbox-with-kill-minus-one
description: Replacing the launcher's process sweep with kill(-1, SIGKILL) looks safe because App Sandbox confines signals, but kill(-1, 0) succeeds from inside the sandbox and whether SIGKILL to -1 stays inside it was never tested.
kind: trap
path:
  - "launcher/launcher.c"
attempted: 2026-12-04
source: commit f7b5cc1 (native backend, review follow-up)
---

# Sending SIGKILL to -1 from a sandboxed launcher may kill the user's whole session

> **Not current truth.** This records what was attempted on 2026-12-04 and what happened then. Check it
> against the present state before acting on it.

## What was attempted

Probing whether App Sandbox confines signals well enough that the launcher could end every process of a
run with one `kill(-1, SIGKILL)` instead of walking and signalling the tree it started.

## What happened

A sandboxed `kill -0 <pid>` against an unsandboxed process fails with `Operation not permitted`, and a
sibling in the same sandbox can be signalled. But `kill(-1, 0)` from a lone sandboxed process returns 0.
No real signal was sent to -1, so the outcome of `kill(-1, SIGKILL)` is unknown.

## The mechanism

Not established. A `0` from `kill(-1, 0)` means at least one process was reachable; it does not say
which, so it cannot show that the broadcast stays inside the sandbox.

## What to do instead

Keep the sweep explicit: `kill(0, SIGKILL)` on the launcher's own process group and signals to pids the
launcher itself recorded. Test a broadcast only in a disposable user account, never on a machine whose
session matters.
