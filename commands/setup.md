---
description: Prepare this machine for explosive-sandbox — data directory, default policy, signed launchers, container image check
allowed-tools: Bash(${CLAUDE_PLUGIN_ROOT}/bin/explosive-sandbox setup:*)
---

Run the one-time setup of explosive-sandbox on this machine. The launchers are signed here, never at
build time, because their entitlements carry paths of this machine.

Run exactly this command:

```bash
EXPLOSIVE_SANDBOX_DATA="${CLAUDE_PLUGIN_DATA}" "${CLAUDE_PLUGIN_ROOT}/bin/explosive-sandbox" setup --launchers "${CLAUDE_PLUGIN_ROOT}/bin/launchers"
```

Report every line it prints, in order, without summarising. If a line says a step failed or was skipped,
quote it and say what it means for the user (for example: without a signed launcher the `macos-native`
backend stays unavailable; without Apple `container` the default backend refuses). Do not edit the
policy file; tell the user where it is: `${CLAUDE_PLUGIN_DATA}/policy.json`.
