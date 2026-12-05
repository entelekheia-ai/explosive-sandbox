

## `launcher/`

- [`sweeping-a-sandbox-with-kill-minus-one.md`](sweeping-a-sandbox-with-kill-minus-one.md) — Replacing the
  launcher's process sweep with kill(-1, SIGKILL) looks safe because App Sandbox confines signals, but
  kill(-1, 0) succeeds from inside the sandbox and whether SIGKILL to -1 stays inside it was never tested.

## `src/`

- [`clearing-file-flags-before-removing-a-stage.md`](clearing-file-flags-before-removing-a-stage.md) —
  Clearing every BSD file flag so a hostile run's leftovers can be deleted corrupts APFS-compressed files;
  unprotect clears only UF_IMMUTABLE and UF_APPEND on purpose.
