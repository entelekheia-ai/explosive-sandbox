# Data directory

Where the policy, the queue and the journal live, and how to choose another place.

All state lives in one directory: `--data <dir>`, else `EXPLOSIVE_SANDBOX_DATA`, else
`~/Library/Application Support/explosive-sandbox`. The app, the command and the plugin use that same directory, so they
share one policy, queue and journal. If you set `EXPLOSIVE_SANDBOX_DATA`, set it where both see it: an app
opened from the Dock does not read your shell's profile. What decides it, `EXPLOSIVE_SANDBOX_DATA` and `HOME`, is trusted.

`setup --adopt-policy-from <dir>` copies `<dir>/policy.json` when the data directory has none, and never
changes one that is there: it names the old one when the two differ, and copying from it is then up to
you. A plain `setup` run first writes the default policy, so it leaves nothing to adopt. `<dir>` must be absolute. The source must be a regular file of yours, not a
link, writable by nobody else, at most 1 MiB and a valid policy; otherwise `setup` fails that step and
writes no default in its place.

| Path | Holds |
|---|---|
| `policy.json` | The limits and allow-lists you set. Edit it to list your `projectPaths`; a request can only tighten it. |
| `release/` | What 0.2.0 downloaded, the version before the app. Once no session of it is open you can delete it. |
| `launchers/` | The launchers signed by `setup` for this machine, and the hash of what each was made from. The app needs none for the usual data directory: it runs its own. |
| `work/native/`, `work/container/` | Per-run working directories. |
| `work/trash/` | The working directories of runs that ended, until they are deleted. |
| `queue/` | The runs at work and the runs that wait; see [Queue and last runs](queue-and-status.md). |
| `usage/` | What each run at work uses of the memory, until it ends. |
| `journal/` | One line for each run that ended; see [Journal](journal.md). |

## What happens to a working directory

A run answers before its working directory is deleted. When the run has ended, the directory is renamed into `work/trash/`, and once the verdict was
printed a process of the lowest priority empties that folder and ends. It deletes one directory after another, follows no link, and only one such
process works at a time. If it is killed, or the machine is shut down, the next run starts another.

There are at most four directories in the trash. While it is full a run deletes its own before it answers, and so does one whose working directory could
not be moved, or that left a process behind. Nothing reads what is in the trash, so you can delete it at any time.
A directory that cannot be deleted gets a name that starts with `stuck-`, and each run says on standard error where it is. There are four of
these at the most: past them, such a directory stays in the trash under its own name and takes the place of one that could be deleted later.

## When to run setup

The app runs it when you connect it to Claude Code. Run `explosive-sandbox setup` by hand for a data directory of your own, and again after an update of the
app: the native launchers of such a directory are signed for it on your Mac, and those of another version are refused.
