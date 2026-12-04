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
| Plan | [Plan-001](../plans/001-sandbox-verdict-milestone-1.md) (explosive-sandbox milestone 1), Track 8 |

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

- Ruling: `setup.md` is a slash command in `commands/` that runs the binary through Bash with the data dir
  passed inline (`EXPLOSIVE_SANDBOX_DATA="${CLAUDE_PLUGIN_DATA}"`) — a command is not an MCP server, so the
  `env` block of `mcpServers` does not reach it — wrong cost: the command's `allowed-tools` pattern may need
  a tweak after a real install.
- Ruling: `plugin.json` carries `author` (Danilo Borges, from the dossier) — `claude plugin validate` warned
  without it — wrong cost: one field.
- Ruling: `bin/` is gitignored and `scripts/package-plugin.sh` writes `dist/plugin` by default (already
  ignored); the plugin tree is built, never committed — wrong cost: the marketplace must point at a built
  artifact, see the question in the report.
- Ruling: the workflow is triggered by a `v*` tag, checks tag == plugin.json == Cargo.toml version, signs only
  the binary, notarizes it (not stapled: a bare Mach-O cannot be) and publishes a tarball with `gh release
  create` — wrong cost: edit the workflow before the first run.
- Measured: local acceptance through the packaged tree over stdio MCP: `sandbox_run` memory bomb, 512 MiB,
  apple-container -> `verdict: oom`, `enforced.memory: hard`, `exitCode 137`, `peakMiB 512`, 6997 ms; no
  container left behind. `claude plugin validate` passes on the repo and on the built tree (icon and README
  install-line advice only).
- Ruling: the binary takes a global `--data <dir>` (in place of `EXPLOSIVE_SANDBOX_DATA`) and `/setup`
  passes `${CLAUDE_PLUGIN_DATA}` that way, so the command's `allowed-tools` can name the binary instead of
  an environment assignment that would admit any command; the shim reads the same leading flag and passes
  it on, so `/setup` works in the repository tree and in the release tree alike — wrong cost: none.
- Measured: `spctl --assess --type execute` rejects every bare command-line tool, Apple's own notarized
  `container` included ("does not seem to be an app"); `spctl --assess --type open --context
  context:primary-signature` accepts it (`source=Notarized Developer ID`) and rejects an ad-hoc `gh`. The
  shim uses the second. `TEAM_ID` in the shim, empty until the Developer ID exists, adds a `codesign -R`
  team requirement that holds offline.
- Ruling: the verified release is published as a symlink `release/<version>` to its tree, created with
  `ln -sh`; a plain `mv` onto an existing directory nests the tree inside it, which four concurrent first
  runs reproduced — wrong cost: none measured.
- Measured: through the shim with only spctl stubbed, `/setup`'s command line and then MCP `sandbox_run`
  of the memory bomb, 512 MiB, apple-container -> `oom`, exit 137, `peakMiB 512`, `enforced.memory: hard`;
  no container left behind. fmt, clippy `-D warnings` and `cargo test` green.
- Measured: shim refusals — no pin (126), wrong pin (126, staging removed), an unnotarized binary with the
  right pin (126, spctl, staging removed); with only spctl stubbed, install + `setup` (launchers of the
  release signed into the data dir) and four concurrent first runs leave one tree. `plugin-root-paths`
  re-armed: 69 checks, 0 failed, and it fails when `bin/explosive-sandbox` is removed.
- Reviewed: `07b5365..06d66ea`, security lens (third round, everything after round two). Four
  should-fix, three notes, all fixed but the empty `TEAM_ID`, which waits for the Developer ID:
  a path the kernel cut at 1024 bytes hid an open, unlinked file from the disk ceiling (reproduced end to
  end: 403 MiB written under a 64 MiB ceiling came back `ok`; now `disk_limit`, and paths of 768 bytes
  or more count); `curl | sh` took a local install when the working directory held a file named `sh`;
  `/setup`'s `allowed-tools` admitted any `--data`; the release job had no approval gate, could replace a
  pin and released a tag off the default branch; a stale `release/<version>` link never healed;
  `actions/checkout` was unpinned and left its token in `.git/config` during the build.
- Ruling: the release job runs in a `release` environment whose required reviewers and secrets are set
  in the repository settings, which is the maintainer's step — wrong cost: until set, the environment
  exists without protection the first time a tag references it.
- Ruling: the release workflow uses the secret names and the notarization scheme of the maintainer's
  other signed product (a base64 `.p12`, notarization by Apple ID and app-specific password), so the same
  values serve both and no App Store Connect API key is needed; the signing identity is found in the
  imported keychain by `TEAM_ID` instead of being a secret — wrong cost: an API key is the sturdier
  notarization credential, and switching back is three secrets and one step.
- Measured: `v0.1.0` released by its first run (approval through the `release` environment); the CI pin
  commit landed on `main`; the shim, unpatched, downloaded the release, passed the team requirement and
  `spctl` (`source=Notarized Developer ID`), `setup` signed the launchers, and the memory bomb through
  MCP returned `oom`, exit 137, `memory: hard`. `curl … install.sh | sh` into a scratch home did the same.
- Waits on the maintainer (outward half): GitHub remote and first push; the four secrets of the `release`
  environment, `MAC_CERTS`, `MAC_CERT_PASSWORD`, `APPLE_ID`, `APPLE_APP_SPECIFIC_PASSWORD`; the first tag `v0.1.0` and the release run; the marketplace entry in another
  repository; the install on a clean account; `claude plugin tag`; an icon (512-2048 px PNG) for the directory.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
