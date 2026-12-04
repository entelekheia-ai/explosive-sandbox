# explosive-sandbox

Run untrusted code in a disposable, memory-capped sandbox and get back a typed verdict of how it ended.

Security tests, fuzzers and code a model just wrote can exhaust memory or reach the network. This tool
runs them in a throwaway environment — an Apple `container` VM with a hard memory ceiling, or a native
App Sandbox for code that needs macOS binaries — and answers with a verdict a caller can branch on:
`ok`, `exit_nonzero`, `oom`, `timeout`, `disk_limit`, `pid_limit` or `refused`, together with what the sandbox actually
enforced.

> Under construction: the Claude Code plugin below is built and checked locally, but no release has been published yet.

## Requirements

- macOS on Apple silicon.
- Rust 1.89 or newer to build.
- Apple `container` for the default backend.

## Install as a Claude Code plugin

The plugin starts the MCP server (`sandbox_run`) from the released binary and adds a `/explosive-sandbox:setup`
command. Once a release is published and listed in a marketplace:

```text
/plugin install explosive-sandbox@<marketplace>
/explosive-sandbox:setup
```

`setup` downloads the release for the plugin's version and refuses it unless its sha256 matches the one
pinned in `bin/release.sha256` and macOS accepts its Developer ID signature and notarization (this first
check needs a network). It then creates the data directory and a default policy, signs the native
launchers for this machine and checks that Apple `container` and the `alpine` image are present; it prints
one line per step. Run it before the first sandbox call: the MCP server starts through the same shim,
and a first download there can outlast the client's startup timeout. The plugin's
`bin/explosive-sandbox` is that downloading shim: the repository carries no built binary.

For the CLI alone, outside Claude Code: `sh install.sh` from a checkout links the same shim into
`~/.local/bin` and runs `setup`, with its data in `~/Library/Application Support/explosive-sandbox`.

To build the release tree yourself (macOS, Rust, a C compiler): `scripts/package-plugin.sh [out-dir]`, which
writes `dist/plugin` by default with the binary and the unsigned launchers under `bin/`. Validate it with
`claude plugin validate <out-dir>`.

### Data directory

The plugin keeps all its state in `${CLAUDE_PLUGIN_DATA}`, which Claude Code hands to both the MCP server
and `setup` as `EXPLOSIVE_SANDBOX_DATA` and which survives plugin updates:

| Path | Holds |
|---|---|
| `policy.json` | The limits and allow-lists you set. Edit it to list your `projectPaths`; a request can only tighten it. |
| `release/<version>/` | The verified release the shim downloaded: the binary and the unsigned launchers. |
| `launchers/` | The launchers signed by `setup` for this machine. |
| `work/native/`, `work/container/` | Per-run working directories. |
| `queue/` | Runs waiting for the memory budget. |

Outside the plugin, the CLI uses `~/Library/Application Support/explosive-sandbox` unless
`EXPLOSIVE_SANDBOX_DATA` is set.

## Development

```bash
cargo test
```

## License

Apache-2.0 — see [LICENSE](LICENSE). Governance and decisions: [`project/`](project/), described in
[GOVERNANCE.md](GOVERNANCE.md).
