---
vibe-ops-template: log@2
name: deleting-stages-in-the-background-band
description: Putting the deletion of ended stages in macOS's background band, so that it disturbs nothing, takes four to six times as long as nice 20 alone, which is slower than runs make stages, so the trash fills.
kind: trap
path:
  - "src/stage/trash.rs"
attempted: 2026-12-27
source: Plan-007, Track 3
---

# Deleting stages in the background band fills the trash

> **Not current truth.** This records what was attempted on 2026-12-27 and what happened then. Check it
> against the present state before acting on it.

## What was attempted

Giving the process that empties `work/trash/` the least of the machine: `nice` 20 and macOS's background band
(`PRIO_DARWIN_BG`) together.

## What happened

On a project of 17,000 files the deletion took 7 to 10 s with both, and 1.6 s with `nice` 20 alone. Runs one after
another make a stage every 1.3 to 2.4 s, so with the band the trash reaches its limit, and a run then waits for the
deletion as it did before there was a trash.

## The mechanism

Not established. The band also limits the disk, which `nice` does not, and that would explain it. Only the times were
measured.

## What to do instead

Keep `nice` 20 alone. Before lowering it further, time a loop of runs on a project of that size and look at how many
stages are in the trash.
