# explosive-sandbox

Run untrusted code in a disposable, memory-capped sandbox and get back a typed verdict of how it ended.

Security tests, fuzzers and code a model just wrote can exhaust memory or reach the network. This tool
runs them in a throwaway environment — an Apple `container` VM with a hard memory ceiling, or a native
App Sandbox for code that needs macOS binaries — and answers with a verdict a caller can branch on:
`ok`, `exit_nonzero`, `oom`, `timeout`, `disk_limit`, `pid_limit` or `refused`, together with what the sandbox actually
enforced.

> Under construction: nothing is installable yet.

## Requirements

- macOS on Apple silicon.
- Rust 1.89 or newer to build.
- Apple `container` for the default backend.

## Development

```bash
cargo test
```

## License

Apache-2.0 — see [LICENSE](LICENSE). Governance and decisions: [`project/`](project/), described in
[GOVERNANCE.md](GOVERNANCE.md).
