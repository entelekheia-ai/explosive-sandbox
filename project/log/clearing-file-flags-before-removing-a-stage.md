---
vibe-ops-template: log@2
name: clearing-file-flags-before-removing-a-stage
description: Clearing every BSD file flag so a hostile run's leftovers can be deleted corrupts APFS-compressed files; unprotect clears only UF_IMMUTABLE and UF_APPEND on purpose.
kind: trap
path:
  - "src/stage.rs"
attempted: 2026-12-04
source: commit 3bf84e1 (hostile acceptance, second review follow-up)
---

# Clearing all file flags in unprotect corrupts compressed files

> **Not current truth.** This records what was attempted on 2026-12-04 and what happened then. Check it
> against the present state before acting on it.

## What was attempted

Making a run's stage removable after a workload froze entries in it (`chflags uchg`, `uappnd`, ACLs), by
clearing the file flags on each entry before deleting it.

## What happened

Clearing the whole flag word also clears `UF_COMPRESSED`, and a file whose data is stored compressed by
APFS reads back corrupted once that flag is gone. `unprotect` therefore clears only `UF_IMMUTABLE` and
`UF_APPEND` (and strips ACLs), on no-follow descriptors. A system-flagged survivor (`schg`) is left in
place and `setup` refuses, naming the path.

## The mechanism

`UF_COMPRESSED` tells the filesystem the file's data lives in a compressed resource; without it the raw
compressed bytes are read as content. That is the documented meaning of the flag; the corruption itself
was observed, not traced in the kernel.

## What to do instead

Mask the flags you intend to clear, `st_flags & !(UF_IMMUTABLE | UF_APPEND)`, never `fchflags(fd, 0)`.
Add a flag to that mask only after checking what it means for a file that carries it.
