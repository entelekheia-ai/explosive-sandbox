# The two permissions

Two things need a person's word before an agent's run does them. Each has three choices, in the app's settings under Permissions, and is a key of
`policy.json`.

| | "Ask me" | "Always allow" | "Never" |
|---|---|---|---|
| Check packages on the network, `verifyNetwork` | no key | `allow` | `never` |
| Start the container system, `containerService` | no key, or `refuse` | `start` | `never` |

- **Check packages on the network.** Comparing a run with the published packages sends the names and versions of its npm packages to
  `registry.npmjs.org`, those of its vendored crates to `crates.io`, and the address of each Swift package's repository to its own host, and downloads missing
  archives. Under "Ask me" Claude Code asks before
  each check. Where nobody can answer, the check stays offline and says so. A person who types the command has asked already, so on the command line only
  "Never" keeps it offline. See [Verifying a run](verify.md).
- **Start the container system.** Under "Ask me" Claude Code asks when a run finds it stopped. Where nobody can answer, the run is refused. No choice downloads
  a Linux kernel for a run. The app's Start button works under every choice: the click is a person's word. See [Apple's container system](container-system.md).

A choice is saved with the rest of the policy. One that allows more than the file does is listed and confirmed first.

## Open sessions of 0.2.0

Version 0.2.0 refuses every run under a policy that has `verifyNetwork`, that says `"containerService": "never"`, or that gives no
`queue.maxConcurrent`. When a save makes the policy one of these and sessions of 0.2.0 are open, the question of that save says how many. Their runs are
refused until they are opened again; nothing runs with less than was asked.
