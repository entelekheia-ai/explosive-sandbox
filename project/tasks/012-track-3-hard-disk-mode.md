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

# Task: Track 3 — the hard disk mode on apple-container

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-08 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-002](../plans/002-milestone-2.md), Track 3 |

---

## Context

The container backend's disk ceiling is soft: `DiskWatch` in `src/backend/container.rs` polls the run's
APFS clone (and the VM process's open-but-deleted files) and kills the run past `diskMiB` with verdict
`disk_limit`. A fast enough write outruns the poll. Plan-001 designed and measured the hard mode, quoted
here from its Decision Log: a per-run sparse APFS disk image (`hdiutil`, attached `-nobrowse` under the
data directory), the project copied into it with the policy's masks removed, and that mount bound into
the guest where the clone is bound today, so the kernel refuses writes past `diskMiB`. A 64 MiB sparse
image stopped a 200 MiB write at 61 MiB, 1.2 s to create and attach. A host that dies leaves the image
attached, so a start-of-run sweep must detach it.

Plan-002's design for this track (section "The hard disk mode"): the mode is the spec field
`limits.disk` (`soft` | `hard`) with a policy floor `disk`; only `apple-container` offers `hard`; the
stage gains a constructor beside `Stage::create_masked` that builds the masked copy inside the attached
image, and the AGENTS.md invariant on stage constructors gains it in the same commit; the soft watcher
keeps running in hard mode; the image is detached and deleted at the end of every run; the sweep acts
only on mount points under the data directory and never follows a path from inside a run directory.

### The contract commit (already on the branch — do not change it)

The contract commit `bb4bb50` froze what other surfaces consume:

- `crate::spec::DiskMode` (`Soft` < `Hard`, serde lowercase) and `Limits::disk: Option<DiskMode>`.
- `Policy::disk: DiskMode` (the floor, default `Soft`) and `ResolvedLimits::disk: DiskMode`.
- `policy::disk_mode` resolves the request against the floor; a softer request is `refused` keyed
  `disk`; `macos-native` refuses a resolved `Hard` keyed `disk`.
- **The stub this track replaces:** `invocations` in `src/backend/container.rs` refuses a `Hard` run
  keyed `disk` ("this build … enforces only soft"). Removing that refusal is this track's job, in the
  same commit that makes `hard` real.

Macro files: `src/spec.rs` (`DiskMode`, `Limits::disk`), `src/policy.rs` (`Policy::disk`,
`ResolvedLimits::disk`, `disk_mode`, the native refusal). Their shapes and the resolution rule are frozen;
the track may add code elsewhere in those files only if it does not change them.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | Disk image lifecycle: create sparse APFS image of `diskMiB`, attach `-nobrowse` under the data directory, detach and delete at run end whatever the verdict | M |
| 2 | P0 | The image-backed stage constructor (masked copy into the mounted image), and the AGENTS.md invariant line | M |
| 3 | P0 | The container backend: a hard run binds the image mount, `enforced.disk` is `hard` for that run, the stub refusal is gone | M |
| 4 | P0 | Start-of-run sweep: detach images left attached under the data directory by a dead host | M |
| 5 | P1 | README: `limits.disk`, the policy floor, the copy cost of `hard` | S |

## Implementation order

Owned by a track lead (Plan-002 Decision Log): it writes the micro design and red tests, dispatches the
implementer and the reviewers, and triages. The security review runs on the strongest model and
attacks at least: writes past the ceiling (plain, sparse, `fallocate`/`truncate`, many small files,
deleted-open files), a symlink or mount point planted in the project or created by the guest aimed at
making the sweep or the detach touch something outside the data directory, a host killed between attach
and detach, and two concurrent hard runs.

Files owned: `src/stage.rs`, `src/backend/container.rs`, `src/run.rs`, any new module under `src/`
for the image lifecycle, `tests/` (new files), `README.md`, `AGENTS.md` (the stage invariant line only).
Not owned: `hooks/`, `scripts/package-plugin.sh` (Track 2), the contract's frozen shapes.

- [ ] P0 — micro design and red tests
- [ ] P0 — items 1–4
- [ ] P1 — item 5
- [ ] Gate: `cargo test`, `cargo test --features integration` (container running, `alpine` pulled),
      `cargo clippy --all-targets -- -D warnings`, `./scripts/check.sh`

## Surprises & Discoveries

- Reviewed: 925fe21..4271572 (final review point, two reviewers split by concern: Rust backend under security+architecture, the mod under tests+product-claims).
- Observation: the container backend took `enforced.disk: hard` from the spec alone, so a hard run handed a plain stage ran on the host clone under a hard claim (reviewer probe). Fixed: `Stage::on_image` and a refusal at the top of `ContainerBackend::run`, test `a_hard_run_on_a_stage_without_an_image_is_refused` (red with the check removed).
- Deferred minor: the sweep detaches a dead run's image at its first mount point even when that mount point lies outside the data directory (run.rs:224-233); only that run's own volume is affected, but the plan says the sweep acts only on mount points under the data directory, and no test covers the branch.
- Ruling: `enforced.filesystem` stays `clone` on a hard run, read as "a disposable copy of the project" — the copy inside the image is as disposable as the clone, and a new value would change the macro vocabulary for no reader — a consumer reading `clone` literally as APFS clone would be wrong about how the copy was made.
- Deferred minor: `src/spec.rs` (contract commit) fails `cargo fmt --check` at line 80; `src/testkit.rs:13` warns `dead_code` under clippy with `--features integration` (predates the plan).
- Merged into the run branch at 6d67aed; full gate there: `cargo test` green, `--features integration` green (incl. Track 1's stopped-system test), clippy clean, check.sh exit 0.
- Ruling: `hdiutil create` gets the full `<run>/disk.sparseimage` path, not one without the extension — it appends the extension only when missing, and the run's `disk/` mount-point directory sits beside it — a probe made exactly that file — none, create verifies the file exists.
- Ruling: a failed `hdiutil create` is refused keyed `diskMiB` with hdiutil's stderr; attach and lookup failures are unkeyed — a create fails on size — a mis-keyed refusal on a non-size create failure.
- Ruling: `hdiutil create` is retried up to 4 more times and the post-attach `attached()` lookup up to 4 more times, 300 ms apart — runs of the hard tests in parallel showed an empty-stderr create failure and an attach not yet listed — a few hundred ms more on a failing host.
- Ruling: ENOSPC/EDQUOT on the inline writes is recognised by the error text ("No space left on device", "Disc quota exceeded") inside the refusal, because `write_nofollow` returns a `Refusal` — a smaller change than threading errno through shared code — a reworded libc message would lose the `diskMiB` key.
- Ruling: copied directories keep their permission bits plus owner rwx — so the host's mask pass and cleanup can still walk them — a directory copied without owner access is more accessible than in the source.
- Ruling: the mount is verified (`disk/` has another device than the run directory) before `project/` is made — a missing mount would put the project on the host's disk, unbounded — none.
- Ruling: one process-wide mutex serialises this process's `hdiutil` create/attach/detach — concurrent hdiutil calls failed intermittently — none beyond serialising within one process.
- Observation: under the parallel integration suite `hdiutil` itself is flaky for the frozen tests' own raw calls (1 in 5-10 runs of the `hard` filter): `hdiutil create` failing at src/run/hard_disk_tests.rs:156, and `hdiutil info` text missing a just-attached image at src/stage/hard_disk_tests.rs:243. Also `container_infinite_loop_times_out_from_the_host` (wall bound 20 s) took 22.5 s once under load. Evidence: runs captured in the track's session. Resolved for the hdiutil tests by 9ef3b74 (shared test lock, 5 s wait for `hdiutil info`): 10 runs out of 10 passed after it; the wall-time test is the deferred minor IMPL-2.
- Ruling: `remove_orphan_stages` keeps its two-argument form and calls `image::attached()` once for all dead runs; order is stop, detach, remove — existing tests unchanged — the unit test of it spawns `hdiutil info` when a dead directory exists.
- Ruling (lead): the image lifecycle lives in `src/stage/image.rs`, declared from `stage.rs` — `main.rs` holds the `mod` lines and is outside the track — a later move is a rename of a crate-private module.
- Ruling (lead): the image is exactly `diskMiB` and the project copy counts against it, as soft mode's baseline does — Plan-002 says "created … at diskMiB" — none.
- Ruling (lead): `disk_limit` is never inferred from free space; a workload the kernel stops with ENOSPC gets its own exit — measured: ENOSPC came with about 2 MiB still reported free, so any threshold is a guess and a verdict must not claim more than was enforced — a full-disk hard run reports its exit, not `disk_limit`.
- Ruling (lead): the hard-mode tests are files of their own (`src/stage/image/tests.rs`, `src/stage/hard_disk_tests.rs`, `src/run/hard_disk_tests.rs`, `src/backend/container/hard_disk_tests.rs`) — so a RED commit's test files can be frozen and diffed — none.
- Ruling (lead): the hdiutil integration tests share one lock (`stage::hard_disk_tests::serial`), and the sweep test gives `hdiutil info` 5 s to stop listing a detached image — before the lock, 1 run in 8 of the hard tests failed in parallel; a diagnostic build showed `attached()` and the detach both Ok on every run, so the listing lags a detach; after the fix, 10 runs out of 10 passed — a real detach failure that resolves within 5 s would pass the test.
- Ruling (lead): the sweep and the stage detach a mounted image by its mount point `<root>/<id>/disk`, which `hdiutil` resolves although it lies inside a run directory — the guest is bound only at `disk/project` and cannot reach `disk/` itself, every component of the path is made by the host, and `hdiutil detach` refuses a path that is not a mount point even with `-force` (review probe p1); a device number is reused at once — a host-side process that swaps `disk` could redirect the detach, and an image attached but not mounted is still detached by its device, so the reuse race remains for that case.
- Observation: the plan's acceptance check holds through the CLI: `run --spec` with `diskMiB` 64, `disk` hard, `dd` of 200 MiB returned `enforced.disk: hard`, wrote 61.4 MB before ENOSPC, `diskPeakMiB` 62, and `hdiutil info` listed no image under the data directory the moment the CLI exited. Evidence: lead's run on a72e274.
- Observation: device numbers of disk images are reused at once (review probe: after /dev/disk13 was detached, the next image took it), so the sweep and the stage detach a mounted image by its mount point; `hdiutil detach <path>` refuses a path that is not a mount point, even with `-force`. Evidence: review-1 probes p1, p2; fix a72e274.
- Observation: on a hard run, deleting files in `/work` frees no space during the run — virtiofs keeps the deleted files open. Evidence: review-1 probe p5, `df` at 97% after `rm` of 61 MiB.
- Deferred minor: F3 — any `hdiutil create` failure is refused keyed `diskMiB`, though 1 create in 48 failed with empty stderr across 4 concurrent processes; the key names something the caller cannot fix.
- Deferred minor: F4 — the hard copy differs from the clone: an unreadable file refuses the run, hardlinks are copied once per name, sparse files are written out in full, xattrs/ACLs are dropped, directories gain owner rwx; the README's copy-cost sentence does not name hardlinks or sparse files.
- Deferred minor: F5 — the README does not say that deleting in `/work` frees no space during a hard run.
- Deferred minor: F6 — when even `-force` detach fails in a long-lived MCP host, `Stage::drop` unlinks the backing file and the image stays attached until the host exits (the sweep converges after).
- Deferred minor: F7 — a comma in the data directory path reaches `--mount` (predates the track; `invocations` refuses it).
- Deferred minor: F8 — a reused pid keeps a dead run's image attached while that process lives, up to `diskMiB` of host disk.
- Deferred minor: F2c — no test makes a plain `hdiutil detach` fail, so the `-force` fallback is unguarded; and no test tells a mount-point detach in `DiskImage::drop` from a device detach (the race it prevents needs two hosts).
- Deferred minor: IMPL-2 — `container_infinite_loop_times_out_from_the_host` (20 s wall bound, a soft run, unchanged) took 20.8–22.5 s twice under the full integration suite.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
