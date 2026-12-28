# Explosive Sandbox for Claude Code

This plugin is part of the Explosive Sandbox app and works from inside it. The app's window connects it to Claude Code; there
is nothing here to install by hand.

It gives Claude seven tools. `sandbox_run` runs a command in a disposable sandbox under a memory ceiling and returns a typed
verdict of how it ended. `sandbox_validate` checks a request against your policy without running it. `sandbox_status` shows the
queue and the last runs, and `sandbox_output` reads what a run left. `sandbox_verify` compares what a run started from with a commit, and `sandbox_certificate_save` and
`sandbox_certificate_check` write and check a public declaration of a run that passed. Each call starts the app's own program, which ends with it: nothing keeps running between
calls, and one run that fails touches no other.

`/explosive-sandbox-status` opens a pane with the queue and the last runs beside the chat.

Claude Code asks you before a run uses a folder that your policy does not admit, checks packages on the network, starts Apple's
container system or downloads its Linux kernel, and before a certificate is saved. The app's settings can answer some of these for you.

The skill `/explosive-sandbox:run` tells Claude how to use the tools well.
