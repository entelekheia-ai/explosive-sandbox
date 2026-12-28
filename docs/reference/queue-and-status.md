# Queue and last runs

What `status`, `sandbox_status` and the pane in Claude Code show.

`explosive-sandbox status`, and the MCP tool `sandbox_status`, answer with one JSON document: the memory
budget and slots, the machine's memory, the runs that hold a slot and what they use, the runs that wait and for what, and the last ended runs,
newest first (20, or `--recent <n>` up to 100). It covers every run that shares the data directory, whichever project or session started it.
The command and the description of a run that is waiting or at work are left out too, since a model of another project may read it: the app and the pane show them.
What a run printed and changed is left out and its sizes are given; the [journal](journal.md) has the text, unless it was kept out.
In Claude Code the plugin's `/explosive-sandbox-status` command shows the queue and the last 10 runs in a pane beside the
chat until you close it. It looks at the files of the queue and the journal every two seconds, and asks again when one changed, or after ten seconds while a run is at
work or waits. With no run it does not ask again, and leaves out what it knew of the Mac's memory once that is ten seconds old. Outside the terminal, a run in a container has a button that
opens it in [Orchard](https://github.com/andrew-waters/orchard), if you have that app in `/Applications`.
`explosive-sandbox schema status` prints the document's shape. When the state cannot be read, the answer is
`{"ok": false, "refusal": …}` and the command exits 2.

## How many runs work at once

A run asks for a slot, and waits until there is room for it. Nothing decides that but the runs themselves: each reads the machine when it asks.

| | Rule |
|---|---|
| Nothing at work | It enters, unless macOS says that memory pressure is critical. |
| One or more at work | It enters when memory pressure is normal, and the memory available covers its ceiling and what the others may still take, and leaves a tenth of the machine. |
| At the most | Four, or half the processors when that is less, and never more than `queue.memoryBudgetMiB` holds. |

A run in a container counts 128 MiB beyond its ceiling, which its virtual machine is given. What the virtual machine of a run at work takes
already is no longer available, so only the rest is asked for; before the run has said what it uses, all of it is. The number is the one macOS
charges to the virtual machine, never one that the workload gives. A run on `macos-native` is always asked for whole, since its processes can share
memory that counts once for each. A run alone enters when its ceiling fits the budget without the 128 MiB. If
the Mac's memory cannot be read, runs go one at a time.

`queue.maxConcurrent` in the policy is a limit below that rule: with 1, runs go one at a time. Leave it out to have the rule alone. A version up
to 0.2.0 refuses every run under a policy that leaves it out, and one beside this version lets its own runs in by the number and the budget alone: it
heeds neither the memory pressure nor what is available, nor the 128 MiB. This version counts the runs of both.

Runs on `macos-native` go one at a time in any case, by a lock of the user that covers every data directory. A run waits for it before it has a slot,
so a run in a container can enter meanwhile.

A run that waited for as long as its timeout, and a minute at the least, is `refused`, and the reason says what it waited for.

## What the status says of memory

| Field | Meaning |
|---|---|
| `program` | The `version` that answered and the day it was `built`. `oldDays` is there from ninety days on: the app looks for a new version only while it is open, so the pane and the command say it. |
| `budget.maxConcurrent` | The most runs that can work at once on this machine and under this policy. `budget.automatic` is `true` when the policy gives no number. |
| `budget.heldMiB` | The ceilings of the runs at work: what they reserve, not what they use. |
| `machine` | `memoryMiB`, `availableMiB`, `pressure` (`normal`, `warning` or `critical`), and `roomFor`: how many more runs of the policy's default ceiling would enter now. Absent when the machine cannot be read. |
| `usage`, of a run at work | `memoryMiB`, what the workload uses, counted as `peakMiB` in its verdict; `hostMiB`, what the run takes of the Mac's memory; and `at`, when that was measured. Measured every two seconds, and absent when the last time is over ten seconds ago. |
| `waitsFor`, of a run that waits | `slot`, `budget`, `memory`, `pressure`, or `native` for the native run at work. |

## In the app and in the pane

| | What it says |
|---|---|
| Sandbox | how many runs are at work and how many at the most; what they take of the Mac's memory (`hostMiB`), "at least" while one has not said; and what they reserve, of the budget |
| Mac | its memory, the pressure (`warning` reads "high"), and how many more runs fit now |
| A run that waits | what it waits for |

What is reserved has the 128 MiB of each virtual machine, as the queue compares it with the budget, so it is more than `budget.heldMiB`. In the app a run's own view has what its
workload uses now, and one that ended has [what ran](verify.md#in-the-app).

The app reads the state again every two seconds while its menu or its window can be seen, and with it the last sample of each run, which is a file, and what `verify` answered of the run that is shown. With neither in sight it reads only
when a file of the queue or the journal changes, and never for a sample. It starts no program for any of this. Whether the container system runs is asked once each time the menu or a window comes into
sight, or the app to the front.
