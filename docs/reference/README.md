# reference/

**Information-oriented** docs: precise, dry, complete descriptions of what exists — public APIs, schemas,
configuration, CLI flags. The reader already knows what they want; help them look it up fast. No tutorials,
no opinions. Mirror the code; when they diverge, the code wins.

- [Verifying a run](verify.md): what `verify` compares, what it asks of the network, what it lets through and what it does not prove.
- [Apple's container system](container-system.md): starting it, letting a run start it, and what is downloaded.
- [Connecting to Claude Code](connecting.md): what the app does on a click, what it reads back, a moved app, and coming from 0.2.0.
- [Data directory](data-directory.md): where the state lives, and moving a policy into it.
- [Disk ceiling](disk-ceiling.md): `soft` and `hard`, what each costs and which backend has it.
- [Journal](journal.md): what a run leaves on your disk, when it goes, and how to keep its text out.
- [What an agent needs your word for](permissions.md): a folder, a check on the network, the container system, a certificate, and the
  permissions that answer for you.
- [Queue and last runs](queue-and-status.md): what `status` and the pane show.
- [Stopping a run](stopping-a-run.md): the ways a run ends before its time, `stop`, and what the verdict then says.
