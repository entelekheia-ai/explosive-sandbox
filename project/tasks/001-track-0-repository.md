---
vibe-ops-template: task@3
---

# Task: Track 0 — the repository

| Field | Value |
|---|---|
| Status | Done |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | [Plan-001](../plans/001-sandbox-verdict-milestone-1.md) (explosive-sandbox milestone 1), Track 0 |

---

## Context

The plan's first track brings a new repository to the baseline before any code lands: the
governance skeleton, a licence, the agent map, the commit gate and knowledge-graph coverage. Every later
track commits through the gate this one installs.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | Baseline: `project/`, rules bridge, `docs/`, `AGENTS.md`, `CLAUDE.md`, README, licence, crate skeleton | M |
| 2 | P0 | Norm promulgated and merged; managed `vibeops.config.json` written | S |
| 3 | P0 | Commit gate: `scripts/check.sh`, `scripts/checks/_run.sh`, `.githooks/pre-commit` | S |
| 4 | P1 | Knowledge-graph coverage: hooks wired, first subgraph extracted | S |

### 1. Baseline — P0

**What:** `/vibe-ops:setup repo` for a single Rust crate (`cargo init`, edition 2024, `rust-version`
1.89), Apache-2.0 with the holder "The explosive-sandbox Authors".
**Why:** every later track records its work under `project/` and commits through the gate.
**Change:** template copy, placeholder substitution, `AGENTS.md` through `authoring-agents-md`, guardrail
rule naming where a hostile workload may run.

### 2. Norm — P0

**What:** `vibe-ops harness sync --accept-boundary 3`, then a `--no-ff` merge of `vibe-ops/norm-3`.
**Why:** without the managed layer, nothing records which template versions were applied.

### 3. Gate — P0

**What:** `/vibe-ops:setup harness`, `core.hooksPath` set to `.githooks`.
**Why:** the repository has no remote, so the commit gate is its only enforcement.

### 4. Graph — P1

**What:** the graphify installer, then one `graphify extract .` on the local means.

## Implementation order

- [x] P0 — baseline committed (`5bfdb7e`); `vibe-ops check .` 69 checks, 0 failed
- [x] P0 — norm promulgated (`36c54f8`) and merged (`ccee5cc`); `harness status` up to date
- [x] P0 — gate committed (`17fa519`) through its own hook; self-test passed; moving `scripts/checks/`
      away makes `check.sh` exit 1
- [x] P1 — first subgraph extracted on the local means: 34 nodes, 24 edges

## Surprises & Discoveries

- Ruling: the scaffolder agent was not dispatched; Steps 2 and 3 of setup ran inline — the copy list
  was short and every destination was new — cost if wrong: none, the Step 7 check is the verifier either
  way.
- Ruling: README authoring through `authoring-readme` deferred to the plugin track, when there is
  something to install — cost if wrong: a README that describes nothing installable until then, which its
  status line already says.
- Ruling: the licence text was copied from the vibe-ops licence package and its sha256 checked against
  that package's `SOURCES.tsv`, because `get-license.sh` reported it could not find the licence texts —
  cost if wrong: none observable; the text differs from the pinned one only in the holder line.
- Ruling: `vibeops.config.mjs` declares an empty exposure ledger — the inherited config switched the
  `file-path` exposure check off with a reason true only of a directory above this repository, and this repository is
  meant to be published — cost if wrong: a machine path in a draft becomes a red commit.
- Observation: `vibe-ops harness sync` has no `--confirm` flag; the setup skill's Step 7 names one.
  Evidence: `vibe-ops harness sync --dry-run --confirm` → `error: Unknown option '--confirm'` (vibe-ops
  plugin 0.10.0, 2026-12-04).
- Observation: a fresh repository with only Markdown and a Rust skeleton needs a semantic backend to
  extract at all.
  Evidence: `graphify extract .` → `error: no LLM API key found (19 doc/paper/image file(s) need semantic
  extraction)`.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
