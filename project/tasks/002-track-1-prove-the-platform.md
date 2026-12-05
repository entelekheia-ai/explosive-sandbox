---
vibe-ops-template: task@3
---

# Task: Track 1 — prove the platform

| Field | Value |
|---|---|
| Status | Done |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | [Plan-001](../plans/001-sandbox-verdict-milestone-1.md) (explosive-sandbox milestone 1), Track 1 |

---

## Context

The apple-container backend makes claims a verdict repeats: no egress, an original folder nobody can
write, a hard memory ceiling, a process limit. Each claim rests on a behaviour of Apple `container`
that its help text either leaves undocumented or documents loosely. This track turns each one into a
line of a probe script, so the backend cites a measurement rather than a reading of the help.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `scripts/probe-container.sh`: one `PROBE <id> PASS/FAIL` line per fact, exit status = failures | M |
| 2 | P0 | The facts and their consequences in the plan's Decision Log | S |

### 1. Probe script — P0

**What:** network, mounts, rootfs, ulimit types, `nproc` for root and non-root, the guest cgroup,
the OOM path, a child cgroup's `pids.max`, guest memory size, boot time.
**Why:** a `container` release that changes one of them should turn a run red, not a verdict wrong.

### 2. Decision Log — P0

**What:** one entry naming each probe id beside the backend decision it supports.

## Implementation order

- [x] P0 — container service started (`--disable-kernel-install`; a kernel was already installed);
      `alpine`, `node:alpine`, `python:alpine` pulled
- [x] P0 — facts probed by hand, then encoded in the script; the script exits 0 with every line PASS
- [x] P0 — Decision Log entry written; the design's backend line now cites the probe instead of
      calling the network form unverified

## Surprises & Discoveries

- Observation: `--network none` exists in 1.7.1 and leaves the guest with `lo` alone and no route.
  Evidence: probe `net-none`; `ls /sys/class/net` prints `lo`, and `wget http://1.1.1.1` fails.
- Observation: `RLIMIT_NPROC` does not bind uid 0 inside the guest, so `--ulimit nproc` alone does
  not stop a fork bomb run as root.
  Evidence: probe `nproc-root` reached 103 processes under `nproc=32`; `nproc-user` refused the fork.
- Observation: a child cgroup's `pids.max` holds even a root workload, so the container backend can
  contain a fork bomb outright.
  Evidence: probe `cgroup-child-pids`: `pids.peak` 32, `pids.events` `max 1`.
- Observation: a bind mount source must be a directory; a file source is refused.
  Evidence: probe `mount-dir-only`: `Error: path '…' is not a directory`.
- Observation: the first `container run` on this machine fetched Apple's init image (about 66 MB)
  before starting; later runs did not.
  Evidence: the first run's progress lines `[4/6] Fetching init image … 66,2 MB`, 11.3 s wall time
  against about 0.5 s afterwards.
- Ruling: whether a host-only (`--internal`) network reaches the host's own ports was not measured —
  starting a listener on the host was refused by the run's permission classifier, and the
  question stopped mattering once `--network none` proved to block everything — cost if wrong: none
  for this milestone; an `--internal` profile, if ever wanted, needs that probe first.
- Ruling: `setup` should pull the init image and the chosen images ahead of the first run, so a
  sandbox run never downloads — cost if wrong: the first run of a fresh machine is slow and needs the
  network, which the offline profile forbids anyway.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
