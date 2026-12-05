# explosive-sandbox

Run untrusted code in a disposable, memory-capped sandbox and get back a typed verdict of how it ended.

Security tests, fuzzers and code a model just wrote can exhaust memory or reach the network. This tool
runs them in a throwaway environment — an Apple `container` VM with a hard memory ceiling, or a native
App Sandbox for code that needs macOS binaries — and answers with a verdict a caller can branch on:
`ok`, `exit_nonzero`, `oom`, `timeout`, `disk_limit`, `pid_limit` or `refused`, together with what the sandbox actually
enforced.

## Requirements

- macOS on Apple silicon.
- Apple `container` for the default backend, with the `alpine` image pulled.
- To build from source: Rust 1.89 or newer and a C compiler.

## Install

The CLI, from the latest signed and notarized release:

```bash
curl -fsSL https://raw.githubusercontent.com/entelekheia-ai/explosive-sandbox/main/install.sh | sh
```

It installs the shim described below into `~/.local/bin` and runs `setup`, which creates the data
directory and a default policy, signs the native launchers for this machine and checks that Apple
`container` and the `alpine` image are present, printing one line per step.

The Claude Code plugin, from the `entelekheia` marketplace:

```text
claude plugin marketplace add entelekheia-ai/skills
claude plugin install explosive-sandbox@entelekheia
```

Then run `/explosive-sandbox:setup` once, before the first sandbox call.

The default policy admits no project directory: until you list one under `projectPaths` in the data
directory's `policy.json` (see [Data directory](#data-directory)), a run whose spec names a `project` is
`refused`, and only code passed inline in the spec's `files` runs. For the plugin that file is
`~/.claude/plugins/data/explosive-sandbox-entelekheia/policy.json`.

To build from source instead:

```bash
cargo build --release
scripts/build-launchers.sh                      # unsigned launchers into target/launchers
target/release/explosive-sandbox --data "$HOME/sandbox-data" setup --launchers target/launchers
```

The repository's `bin/explosive-sandbox` is not a built binary but a shell shim. On first run it downloads
the release tarball for its `VERSION`, refuses it unless the tarball's sha256 is pinned in
`bin/release.sha256` and macOS accepts the binary's Developer ID signature and notarization (the first
check needs a network), then runs it. It refuses a version whose checksum and signing team are not
pinned. It serves two entry points:

- **Claude Code plugin** (`.claude-plugin/plugin.json`): starts the MCP server (`sandbox_run`,
  `sandbox_validate`) through the shim and adds a `/explosive-sandbox:setup` command that runs `setup`
  with the plugin's data directory. Run it before the first sandbox call: a first download inside the
  MCP server's startup can outlast the client's timeout.
- **CLI outside Claude Code**: `sh install.sh` from a checkout copies the shim and its checksums to
  `~/.local/share/explosive-sandbox`, links it into `~/.local/bin` and runs `setup`.

`scripts/package-plugin.sh [out-dir]` builds the release tree the shim downloads (default `dist/plugin`,
with the real binary and the unsigned launchers under `bin/`). Validate it with
`claude plugin validate <out-dir>`.

## Usage

```text
explosive-sandbox [--data <dir>] <command>

  schema <run-spec|verdict|policy>   print a document's JSON Schema
  validate --spec <file|->           check a run spec against the policy without running it
  run --spec <file|->                run a spec and print the verdict as JSON
  setup [--launchers <dir>] [--pull] prepare this machine
  mcp                                serve the sandbox tools over MCP on stdin/stdout
```

`explosive-sandbox schema run-spec` prints the shape of a spec. `run` exits 0 whatever the verdict says;
read the verdict, not the exit code. A request can only tighten the policy: a looser one comes back as
`refused`, naming the policy key.

### Data directory

All state lives in one directory: `--data <dir>`, else `EXPLOSIVE_SANDBOX_DATA`, else
`~/Library/Application Support/explosive-sandbox`. The plugin points it at `${CLAUDE_PLUGIN_DATA}`, which
survives plugin updates.

| Path | Holds |
|---|---|
| `policy.json` | The limits and allow-lists you set. Edit it to list your `projectPaths`; a request can only tighten it. |
| `release/<version>/` | The verified release the shim downloaded: the binary and the unsigned launchers. |
| `launchers/` | The launchers signed by `setup` for this machine. |
| `work/native/`, `work/container/` | Per-run working directories. |
| `queue/` | Runs waiting for the memory budget. |

## License

Apache-2.0 — see [LICENSE](LICENSE). Governance and decisions: [`project/`](project/), described in
[GOVERNANCE.md](GOVERNANCE.md).
