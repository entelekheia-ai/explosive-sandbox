# Explosive Sandbox for Claude Code

This plugin is part of the Explosive Sandbox app and works from inside it. The app's window connects it to Claude Code; there
is nothing here to install by hand.

It gives Claude six tools. `sandbox_run` runs a command in a disposable sandbox under a memory ceiling and returns a typed
verdict of how it ended. `sandbox_validate` checks a request against your policy without running it. `sandbox_status` shows the
queue and the last runs. `sandbox_verify` compares what a run started from with a commit, and `sandbox_certificate_save` and
`sandbox_certificate_check` write and check a public declaration of a run that passed. Each call starts the app's own program, which ends with it: nothing keeps running between
calls, and one run that fails touches no other.

`/sandbox-status` opens a pane with the queue and the last runs beside the chat.

When a request needs your word, to use the network while it checks packages or to start Apple's container system, Claude Code
asks you. The app's settings can answer for you, always or never.
