---
vibe-ops-template: task@3
---

# Task: Track 8 — release (local half)

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | Plan-001 (explosive-sandbox milestone 1), Track 8 |

---

## Context

Plan text: *"Plugin manifest (`mcpServers` pointing at `${CLAUDE_PLUGIN_ROOT}/bin/explosive-sandbox`,
state under `${CLAUDE_PLUGIN_DATA}`), a `setup` slash command, Developer ID signing and notarization in
the release workflow, the marketplace listing. Acceptance: install from the marketplace on a clean macOS
account, `setup`, and a verdict for the memory bomb."*

The maintainer's standing rule for this run: nothing is published, pushed, tagged or given a remote
until the final approval. This dossier covers the half that lands locally; the outward half — the
GitHub remote, the Developer ID identity and notarization credentials, the marketplace entry, the
install on a clean account — waits for the maintainer.

## Decisions taken for this track

- The plugin lives in this repository: `.claude-plugin/plugin.json` at the root, the binary and the
  unsigned launchers under `bin/` (built, not committed — the release workflow builds them).
- `mcpServers.explosive-sandbox` runs `${CLAUDE_PLUGIN_ROOT}/bin/explosive-sandbox mcp` with
  `EXPLOSIVE_SANDBOX_DATA=${CLAUDE_PLUGIN_DATA}`.
- A `setup` slash command runs `setup --launchers ${CLAUDE_PLUGIN_ROOT}/bin/launchers` with the same data
  directory and reports each line it prints.
- The release workflow (GitHub Actions, macOS runner) builds the release binary and the launchers,
  signs the binary with Developer ID and notarizes it, and assembles the plugin tree — written and
  linted, never run here. The launchers stay unsigned in the release: `setup` signs them on the user's
  machine (AGENTS.md invariant).

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `.claude-plugin/plugin.json` + `commands/setup.md` | S |
| 2 | P0 | `scripts/package-plugin.sh`: build and lay out `bin/` locally; a local install of the plugin tree reaches `setup` and a memory-bomb verdict through MCP | M |
| 3 | P0 | `.github/workflows/release.yml` — build, sign, notarize, assemble; secrets named, not set | M |
| 4 | P1 | README install section; docs of the plugin's data directory | S |

## Gate

`cargo test`; `cargo clippy --all-targets --features integration -- -D warnings`; `cargo fmt --check`;
`./scripts/check.sh`; `claude plugin validate .` if available; the local install check in item 2.

## Surprises & Discoveries

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
