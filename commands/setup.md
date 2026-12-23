---
description: Prepare this machine for explosive-sandbox — download and verify the release, data directory, default policy, signed launchers, container image check
allowed-tools: Bash("${CLAUDE_PLUGIN_ROOT}/bin/explosive-sandbox" setup --adopt-policy-from "${CLAUDE_PLUGIN_DATA}")
---

Run the one-time setup of explosive-sandbox on this machine. The first run downloads the signed release
for this plugin's version and refuses it unless its checksum matches the one pinned in the plugin and
macOS accepts its signature and notarization. The launchers are then signed here, never at build time,
because their entitlements carry paths of this machine.

Run exactly this command:

```bash
"${CLAUDE_PLUGIN_ROOT}/bin/explosive-sandbox" setup --adopt-policy-from "${CLAUDE_PLUGIN_DATA}"
```

Report every line it prints, in order, without summarising. If a line says a step failed or was skipped,
quote it and say what it means for the user (for example: without a signed launcher the `macos-native`
backend stays unavailable; without Apple `container` the default backend refuses). If the policy line
says a different policy is NOT in use, tell the user that its limits and `masks` do not apply until they
copy them by hand. Do not edit the
policy file; tell the user where it is: the path on the policy line, by default
`~/Library/Application Support/explosive-sandbox/policy.json`.

The plugin uses the same data directory as the `explosive-sandbox` command. `--adopt-policy-from` names
the directory earlier versions of the plugin used, so that a policy edited there is copied once.
