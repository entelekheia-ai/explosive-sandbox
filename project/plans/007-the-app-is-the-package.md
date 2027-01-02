---
vibe-ops-template: plan@3
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# Plan-007: The app is the package — one executable, no idle process, one process per run

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Depends on | [Plan-005](./shipped/005-the-app-and-the-store-spike.md) (Tracks 2, 3 and 6), [Plan-006](./shipped/006-run-provenance.md) |
| Related | [ADR-0001](../adr/0001-launcher-bundle-ids-under-local-explosive-sandbox.md); ADR-0003 is reserved for this plan |

---

## Summary

Today the product is three pieces that are installed and updated apart: a Claude Code plugin with a shell shim,
a binary the shim downloads, and a macOS app that only reads the data directory. This plan makes the app the one
package. It carries the plugin, the command line and the MCP server, and all of them are one executable. In
Claude Code nothing stays running between runs, and every run is a process of its own, so what falls takes one
run with it. The plan also removes the waste that was measured on the way: the answer that waits for a copy to
be deleted, half a processor core spent watching a quiet disk, and a queue that never looks at the machine's
memory. Runs work with the app closed.

## Goals

1. One download, `Explosive Sandbox.app`, gives the app, the plugin, the command line and the MCP server, at one
   version. The shim, its pins and the separate binary are gone.
2. In Claude Code no process of the product exists while no run does. Ending one run, by any means, changes no
   other.
3. A run answers before its copy is deleted, and an idle run costs at most 5% of a core on the host.
4. How many runs work at once follows the machine's memory, and the app shows what the sandbox uses of it.
5. The app connects itself to Claude Code after one click that says what it will do, and moves a user of the
   plugin that downloads its binary (0.2.0, the only one published) over without losing the policy, the history
   or the plugin's options.
6. The app shows a run's certificate, and the word "verified" appears only as the answer of `verify`.
7. The app updates itself, and the next run of every client uses the new version.

## Scope

### In scope

- The single executable, the bundle's layout, and the app as a Developer ID release: signed, notarised, updated.
- The plugin's tools served by its hooks module, one process per run, cancellation and stopping.
- The cost of a run outside its command, admission by memory, and the usage the app shows.
- Connecting to Claude Code, the command on the terminal's path, and the migration from the versions before the
  app.
- The certificate screen, and `verify` from the app.
- From Plan-005: the app's setup (part of its Track 4), and its Tracks 5 and 7. See "What moves from Plan-005".

### Out of scope

- A server without a graphical interface, and CI: no binary is published on its own any more. The command works
  over a remote shell on a Mac that has the app.
- An MCP server over HTTP. It can be added later, for a harness that takes nothing else or for another machine.
- Configuring other harnesses by a button. The app shows the command to register; the button is for Claude Code.
- Reusing or keeping warm a virtual machine, and keeping hashes between runs. Both are rejected below.
- Intel Macs. Apple's `container` needs Apple silicon, and no release was ever built for another processor.
- Homebrew. A cask can come later: its `binary` stanza links the command.
- `run --verify` and keeping its answer, which Plan-006 does. The types come from there.
- Launch at login.

## Design

### What was measured

On 2026-12-23, on an Apple silicon Mac with 12 cores and 24 GB, `container` 1.8.0, Claude Code 2.1.354 and the
code of Plan-006 at `788251c`. The project has 16,837 files and 227 MB. "Footprint" is what macOS charges to a
process, compressed memory included.

| What | Measured |
|---|---|
| The MCP server of 0.2.0, idle | 2.2 MB and 14 threads, one per open session; 14 were open, 8 of them still 0.1.0 |
| The least a stdio process can cost | 1.1 MB, 1 thread |
| The app, no window seen | 46 MB; a menu-bar app with nothing in it is 15 MB |
| The app on disk | 34 MB, of which 30 MB the executable for two processors and 5.6 MB the icon's catalogue |
| The binary, as built today | 12.8 MB; stripped 10.4; with LTO and one codegen unit 8.3; the same at `opt-level=s` 6.7 |
| The same at `opt-level=z`, with the crates that hash and inflate at `3` | 5.0 MB, as fast as `s`: 0.75 s of hashing against 0.76, mean of three each |
| Rust code inside the app, one processor | 6.5 MB, the core a second time |
| A command inside an executable that links SwiftUI | 1.8 ms and 0.5 MB more than in one that does not |
| A virtual machine that does nothing | 206 MB with a ceiling of 256 MB, 228 with 512, 269 with 2 GB |
| A virtual machine that used 500 MB and freed them | 766 MB, until it ends |
| Starting, running `true` and removing a container | 0.5 s |
| The process of a run, at its peak | 24 to 28 MB |

A run of `sleep 0`, mean of three:

| Phase | Today | After this plan |
|---|---|---|
| Asking `container` whether it is ready, twice | 0.30 s | 0.05 s |
| Clone, hashes, packages, composition | 1.13 s | 1.13 s |
| The virtual machine, from start to stop | 0.97 s | 0.97 s |
| Deleting the clone | 2.13 s | after the answer |
| **Until the answer** | **4.6 s** | **2.2 s, estimated** |

A run of `sleep 10` used 4.9 s of processor more than one of `sleep 0`: the soft disk limit walks the whole
clone again 100 ms after each walk (`DISK_POLL`, `src/backend/container.rs`). Version 0.2.0 does the same, with
5.0 s.

### What is worth centralising

Almost nothing needs a process that lives. The gains come from having no idle process and from doing less in
each run, and both hold with the app closed.

| Candidate | Gain | Cost, and with the app closed | Verdict |
|---|---|---|---|
| Tools served by the plugin's hooks module, a process per run | all of it: 34 MB and 196 threads with 14 sessions | needs a Claude Code that loads such modules; works | **chosen for Claude Code** |
| A small stdio process that forwards | half: 1.1 MB a session | works | rejected: an idle process that does nothing |
| MCP over HTTP from the app | the same as the first | an open port, a secret, and no tools | rejected |
| One executable for app and command | the second copy of the core, some 6 MB | 1.8 ms a run; works | **chosen** |
| The core as a shared library | the same | one more thing to sign, and an interface between two versions | rejected |
| The app without the core, reading through the command | the same | a process for each reading | rejected: the single executable gives it for nothing |
| Hashes kept between runs | 0.7 s of 4.6 s | a kept hash was already recorded wrong once (Plan-006) | rejected |
| A virtual machine reused or kept warm | about 0.5 s | 206 to 766 MB held, and one run sees what another left | rejected |
| A lower ceiling | 63 MB between 256 MB and 2 GB | none | rejected as a saving: what is touched is what costs |
| Admission by free memory | several runs where there is room, none where there is not | works | **chosen** |
| One observer of the virtual machine: the run itself | the app's `container list` every 2 s | works | **chosen** |

### One executable

```text
Explosive Sandbox.app/Contents/
  MacOS/Explosive Sandbox         the only product executable, Apple silicon
  MacOS/explosive-sandbox         a relative symlink to it
  Helpers/launchers/              the three native launchers, signed by the release
  Resources/marketplace/<plugin>/ the one plugin, in a Claude Code marketplace of its own
  Frameworks/Sparkle.framework    without its XPC services, which only a sandboxed app needs
```

The entry point looks at the name it was started by. `explosive-sandbox` goes to the command line, before any
AppKit or SwiftUI call; any other name starts the app. The binary's package gains a library whose one function
takes the arguments and returns the exit code, and the static library that the app already links exports it
beside the UniFFI interface. `cargo build` still makes a plain binary for development and tests; no release
publishes it.

The release profile is `opt-level = "z"` with the crates that hash and inflate at `3`, fat LTO, one codegen unit
and stripped symbols. `panic` stays `unwind`: with `abort` a panic would leave a virtual machine running and no
line in the journal, and in the app it would close the app. The package is 12 MB after Track 1, where the app
and the binary were 47: 6.4 MB of executable and 5.6 of icon catalogue. Sparkle adds 2.6.

Rust's runtime ignores `SIGPIPE` before `main`, and here Swift owns `main`: the library's function does it
itself, or a closed pipe would kill a run in the middle of its cleaning.

`current_exe`, with its links resolved, gives the place of the launchers, so `setup` needs no `--launchers`.
`container` is taken from the two places its installers put it, `/usr/local/bin` and `/opt/homebrew/bin`, by one
function of the core that the command, the app and the plugin use. The `PATH` is not asked: `npm run` puts a
project's own folder of programs first in it, and what is found there would run on the host.

### The tools in Claude Code

A Claude Code plugin can hold a hooks module, code that runs inside Claude Code itself; this plugin has one for
its pane. The module registers `sandbox_run`, `sandbox_validate` and `sandbox_status` with `$.tool.register`,
and serves each from `tool.run`, which fires after the permission check, by starting the app's executable with
`$.process.spawn`. The plugin declares no MCP server.

**Which executable.** The module starts one path and no other: `../../../MacOS/explosive-sandbox` from its own
folder in the bundle. It takes none from `PATH`, a setting or the environment. Tried with a marketplace inside a
bundle, the module's root is the folder in the bundle, not Claude Code's copy, and the path starts. The module
checks no signature: it is in the same bundle as the executable, so who can replace one can replace the other.
The signature is checked where the bundle comes in: by macOS at the first start, by Sparkle at an update, and by
Connect, which refuses a bundle that `codesign --verify --deep --strict` does not accept or that another team
signed. That takes the place of the shim's check at each download. When the app was moved or removed the start
fails, and the tool's error says to open the app, which repairs the path. When it was updated, the new
executable is the one that runs.

The names, descriptions and schemas come from the executable (`explosive-sandbox tools`), which the MCP server
uses too. So the app defines what the plugin offers, and an open session that holds an older definition still
calls the new executable. For that the command line keeps accepting what the previous release's plugin passes.

The plugin's option `secure` reaches a run through the module, which gets it when it is registered and passes
`--secure`. Today the manifest gives it to the MCP server. The other option, `container_service`, goes: see
"Asking the person". Lost on the way, `secure` would start writing commands and output to the disk of someone
who asked for neither.

**The pane** starts the binary every two seconds while it is open, and falls back on the MCP server. Now the
module looks at the size and date of the files under `queue/` and `journal/` with `$.fs.stat`, which starts no
process, and asks the executable for the status when one changed. That does not show a run whose process was
killed: only the lock on its slot goes, and no file changes. So while the last answer had a run in it, at work
or waiting, the module also asks every ten seconds. The folders to look at come in the answer of
`explosive-sandbox tools`, so the data directory keeps its one resolver. The fallback goes.

A throwaway module proved what the design rests on: calls of 75, 345 and 660 s ended well, the last being about
the longest legitimate one, five minutes in the queue and five of command with its preparation; a subagent sees
the tool; when a `claude -p` was interrupted its child got `SIGTERM`, had the ten seconds it took to clean, and
was not killed; the child of a Claude Code that is itself killed goes on. Escape in an interactive session ended
its run in 0.4 s, and killing Claude Code in 0.7 s, while other runs went on (Track 2). `$.process.run` does not
serve: it ends at ten minutes. The answer of a registered tool must be text, so the verdict goes as its JSON.

The tools' names change to `mcp__explosive-sandbox__sandbox_run` and the like, so a permission given to the old
name must be given again. The module does not load where an organisation allows only its own, in the desktop
app's sessions over SSH, or in an older Claude Code: hooks modules need 2.1.287, and what was tried ran on
2.1.354. The manifest's `engines` names the oldest version that Track 2 tries, so that Claude Code itself knows.
There, and in every other harness, `explosive-sandbox mcp` over stdio is registered by hand. It is the same
server as today on a single-threaded runtime, 3 threads in place of 15, and it too starts a process for each
run.

### Asking the person

Two things need a person's word: letting an agent's `verify` use the network, and starting a stopped container
system. Both get the same three choices, in one place.

| In the app's settings | An agent asks for it in Claude Code | Nobody can answer, or another harness |
|---|---|---|
| Ask (the default) | the module asks: for `verify` before the run, for the container system after its refusal | `verify` stays offline and says so; a stopped system is `refused` |
| Always allow | goes on | goes on |
| Never | `verify` stays offline and says so; a stopped system is `refused`, with no question | the same |

**One place.** The choice is a key of `policy.json`, which the app writes through the binding's `write_policy`,
and which the executable reads and enforces. The module never parses the policy: before a run that asks for the
network it calls `validate`, whose answer says what needs a yes. If that cannot be read, it asks. After a yes
for this run, it passes a flag that says so. The executable obeys the flag only under "ask", so no flag passes a
"never", and without it "ask" means offline. The network's key is Plan-006's `verifyNetwork`: `ask`, `allow` or
`never`.

**"Ask" is for tools.** A person who types the command has already asked, so on the command line only "never"
stops the network. What a tool asks for goes through the command `tool`, and there "ask" needs the flag.

**The model cannot approve itself.** The flag is no field of the tool's schema, whose unknown fields are
refused. The module writes it on every call from its own answer, and takes nothing for it from what the model
sent. The MCP server takes no approval at all: under "ask" it is always offline.

The flag, `--network-approved`, is new here and proves nothing by itself: it is the module's word that a person
was asked. An agent that may run commands on the host can write it too, and could as well ask the registry
without this product. What keeps an agent from that is the harness's own permission for its shell. The flag
exists so that a request through the tool, the one way the module guards, is never approved by the one who makes
it.

**The container system.** `containerService` keeps its values, `refuse` meaning "ask" and `start` "always
allow", and gains `never`. The plugin's `container_service` goes, since two settings would decide one thing;
until now both had to say `start`, so Connect takes to the policy the stricter of the two, which is what holds
today.

**The question** names the project and says what goes out: names and versions of npm packages to
`registry.npmjs.org`, with missing archives downloaded from there. Its answers are "Allow this time" and "Stay
offline". It comes before the run, which then holds no slot while it waits, and a dismissed question means
offline. The question about the container system stays where it is, after the refusal, and both use one function
of the module. Before it asks, the module looks in `validate` for what needs a yes, so a refusal under "never"
is not taken for one under "ask".

**What the person does in the app asks nothing.** The three choices are about what a run or an agent wants. The
app's Start button starts the container system at one click, also under "never". Downloading the kernel, some
680 MB, is a choice of its own, off until it is chosen, and the module follows it: its "Start it" no longer
brings the kernel along, and when none is installed the question says so and offers "Start it and download the
kernel" as another answer. "Always allow" never downloads it.

**A setting that allows more is confirmed.** The two permissions are keys of the policy, so they are saved as
Plan-005's editor saves: a change that allows more than the file does lists all that changed and asks. "Always
allow" is one, and so is taking away a fixed number of slots. The list and the notice about open sessions of
older versions are one question, not two.

The policy, like the flag, holds against requests through the tool: an agent with a shell on the host can edit
it, as it can any file of the user.

### A run is a process, and can be ended

Today a call cancelled after its command started goes on to its end, and a server that dies takes up to four
runs with it and leaves no line in the journal. With a process per run, that process has to end its own run
well.

```mermaid
flowchart TD
    A["Caller interrupts: SIGTERM, SIGINT, SIGHUP"] --> E
    B["explosive-sandbox stop: SIGUSR1"] --> E
    C["The parent process ended"] --> E
    E{"Has the command started?"}
    E -- no --> R["refused: it never ran"]
    E -- yes --> K["End the workload as a timeout does"]
    K --> I["interrupted, with who asked and the output so far"]
    R --> J["Journal"]
    I --> J
    J --> F["Release the slot, answer, exit"]
```

- The handlers are in place before the entry is written in the queue, since the entry says that its owner takes
  the signal.
- A handler only sets a flag; `watch` and `wait_watching`, which look at the run on every turn, act on it.
  Before the command, the flag is the `cancelled` that `drive` already asks.
- The end of the parent is seen by asking for the parent's pid on every turn, and only when the caller asks for
  it with a flag: a run started in a terminal and left alone keeps going.
- `container` runs in a process group of its own, so Ctrl-C in a terminal reaches the run alone, which still has
  its container to end.
- Unloading the module ends its processes, and their runs as `interrupted`. `/reload-plugins` does not do that
  to a run at work: Claude Code queues it until the turn ends. An update of the app reloads nothing.
- The command `tool <name>` takes a tool's arguments as they came, on standard input, and answers as the tool
  does. The MCP server's runs and every tool of the module that can take long go through it, and the journal
  then says that a tool asked. It is one place for what a model sends, and text chosen by a model is never an
  argument of a command.
- The mutex around `hdiutil` becomes a file lock, since the runs it separates are now in different processes.
- The bound of four pending runs per session stays, in the hooks module and in the MCP server.

**Stopping from the app or the terminal.** Plan-005 chose a request file, because one server owned up to four
runs and a signal would end them all. That reason is gone. `explosive-sandbox stop <localName>` signals the
process of the run. There is no file to plant and nothing to poll. The app uses the same command.

- **Whose pid it is.** `stop` holds `queue.lock` from the reading to the signal. It asks for two proofs: the
  lock on the run's slot, or on its waiting file, is held; and the pid's start, as the kernel gives it, equals
  the one the entry has in its new field `ownerStart`. The two are compared for equality and never with the
  clock, which can be set back.
- **An entry with no `ownerStart`** is of the version before the app, 0.2.0, whose process may own other runs
  and has no handler. `stop` refuses it, and says that the run ends with its session.
- **A run that waits, or is being prepared**, leaves the queue and is `refused`, since it never ran. No virtual
  machine is started after the signal: the flag is asked once more right before `container run`.
- **A run at work** ends as a timeout does, and its verdict is `interrupted` only after `container` no longer
  lists its virtual machine, or the sweep found no process of a native one. When that cannot be shown, the
  reason says so, and the next run's sweep takes what is left, as it does today.
- **A process that does not answer** is never killed: that would leave the virtual machine alive and no line in
  the journal. `stop` waits thirty seconds for the entry to go, then fails and says that the run did not stop
  and when its timeout ends it. The app shows the same.
- **A run that ends by itself first** keeps its verdict.

### The cost of a run

- **The answer comes first.** After the virtual machine or the last process of the run is gone, the stage is
  renamed into `work/trash/`, the slot is released, the line is written, the verdict printed. Then a process
  with low priority, in a session of its own and with no output open, so that nobody waits for it, deletes what
  is in the trash, one at a time under a lock. The next run and the app start another when something was left.
  The trash has a limit, since runs side by side make copies faster than one process deletes them: with four
  stages in it, a run deletes its own before it releases its slot, as today, and answers after. It deletes with
  the stage's own helpers, which follow no link. The slot is free sooner too: today it is held through the
  deletion.
- **One probe.** `container system status` is asked before the queue, and again only when the image is found
  missing. The image is looked for right before `container run` too, waited or not: `container run` fetches one
  that is not there, which no user asked for. `image ls -q` takes 0.02 s where `image ls` takes 0.12.
- **The disk is walked when something may have changed.** This was built ahead of this plan (`Pace`,
  `src/backend/container.rs`). Every 100 ms the run asks the kernel what the virtual machine's process wrote
  (`ri_logical_writes` of `proc_pid_rusage`) and what is free on the volume. A walk is due when the first moved
  at all, when the second moved by more than the run had left under its ceiling, and at an interval in any case.
  How much was written is not used: a guest that reserves space hardly moves that count, so waiting twenty times
  the last walk after a small step, as this plan first had it, would have let a run pass its ceiling unseen.
  FSEvents was tried and does not serve: a file held open raises an event when it is created and when it is
  closed, and none while it grows.
- **The signature of `container` is checked once by each process.** It takes 0.1 s, and 0.2 for one that Apple
  did not sign. One server used to pay it once for many runs; with a process for each run, every run pays it,
  and so does the start of a session, for the path that `tools` gives. Track 3 measures it with the rest and
  says whether it can be done beside other work, never whether to skip it.
- **The journal is read from its end.** The status reads the whole file at every change, and with Plan-006 a
  line can have 190 KB.

### How many runs at once

The default is one slot and the machine is never asked. The rule becomes:

1. The first run enters unless macOS reports critical memory pressure, level 4.
2. Another enters when macOS reports normal pressure, level 1, and the memory available covers the ceilings of
   the runs at work and its own, with 128 MB more for each, and a tenth of the machine left over.
3. Never more than four, or than the processors allow, and never past `queue.memoryBudgetMiB`, which now counts
   the 128 MB each virtual machine is given beyond its ceiling. A run alone whose ceiling fits the budget still
   enters, so that no policy written before stops working.

Under a warning, level 2, runs go one at a time. That is the maintainer's choice, made twice. On the Mac
measured, a few readings on two days all gave a warning, with 32 to 44% of the memory available. One reading a
minute for two hours, in an evening, then gave normal pressure in 107 of 120, with 41 to 56% available, and a
warning in 13. So the rule leaves room for several runs, and holds at one for a part of the time. Another 209
readings, one a minute on a Sunday from the afternoon into the evening, all gave normal pressure, with 58 to 71%
available. They say nothing of a working day, and the rule does not wait for one.

**Native runs go one at a time**, by a lock of the user that a run takes today after its slot. Three of them
would hold the slots that container runs could use. The lock is now taken before the slot, by every run in that
order, and a run that waits for it holds none.

`queue.maxConcurrent` in the policy becomes optional: absent means this rule, a number is a limit below it. A
new policy omits it. An existing one keeps its number, since the policy is the user's, and the app offers
"automatic". Pressure comes from `kern.memorystatus_vm_pressure_level` and availability from
`kern.memorystatus_level`; the binary reads them and hands the numbers to the core, which stays free of macOS. A
run that waits says what for, and one that waited too long is `refused` naming memory.

### What the sandbox uses

The process of a run publishes, by rename, a small file beside the queue every two seconds: the memory of the
workload as Plan-005 defined it, and the footprint of the virtual machine on the host, which the call that
counts its writes also returns. The file is in `usage/` and not in `queue/`, which the app watches: a file there
would have it read the whole status every two seconds for each run. The first number comes from one `container
exec` that stays and prints it. One `exec` for each sample writes in the virtual machine each time, and then the
whole clone is walked to measure it: on 60,000 files that took a run from some 2.5% of a core to as much as 9. The status document adds it, with the machine's memory, pressure and how many more
fit. The app no longer asks `container list` at intervals; it asks once, at the click that opens Orchard.

```text
Sandbox   2 runs · 510 MB in use · 1.3 GB reserved
Mac       24 GB · memory pressure normal · room for 2 more
Waiting   1 · for memory
```

The app itself has to shrink. What its 46 MB hold beyond the 15 MB of an empty one is not known; Track 6 finds
out, and the aim is 25 MB with no window open.

| At rest and at work | Today | After |
|---|---|---|
| 14 Claude Code sessions, no run | 34 MB, 196 threads | nothing |
| Each session of another harness | 2.2 MB | 2.1 MB |
| The app | 46 MB | 25 MB, the aim |
| Host memory of a run that does nothing | some 230 MB of virtual machine, 7 to 21 of runtime, 25 of its process | the same |
| Processor of a run that does nothing, this project | half a core | 5% of a core at most |
| On disk | 47 MB | 12 MB, and 2.6 more with Sparkle |

### Connecting to Claude Code

The app never configures itself unasked. "Connect to Claude Code" lists the steps, and does them after a click:

1. Refuse, with an offer to move the app, when it runs from a disk image or from the temporary place macOS gives
   a quarantined app: the path would not last.
2. `claude plugin marketplace add` of the folder in the bundle. The marketplace is
   `entelekheia-explosive-sandbox`. It cannot be `entelekheia`, the public one: a second marketplace of a name
   replaces the first, and in a test another plugin of that one stopped loading. For the same reason it is not a
   name for several apps.
3. Read the old plugin's options with `claude plugin configure --json`, from the version before the app or from
   the notice; `claude plugin install` with them; read them back; and only then `uninstall`
   `explosive-sandbox@entelekheia`, which deletes its values. Where the options cannot be read, or come back
   different, Connect stops and says so, and removes nothing: a lost `secure` would write what was asked to be
   kept out. The old one has to go, since with two plugins of one name only one's hooks load.
4. Look for rules that name the old tools, `mcp__plugin_explosive-sandbox_explosive-sandbox__*`, among those of
   `allow`, `ask` and `deny` and in the matchers of hooks, in the settings of the user. Connect lists them with
   the new name beside each and changes none. A `deny` that names the old tool stops nothing any more, so it
   comes first. Projects' own settings are not searched, and the release's notes say so.
5. `setup`, and the link `~/.local/bin/explosive-sandbox` to the command, with the line to add when that folder
   is not in the path. `setup` here starts nothing and downloads nothing. A stopped container system has the
   Start button beside it, and a missing image the command that pulls it, as in the policy editor.
6. Say that sessions already open keep the old version until they are opened again.

Every step goes through the `claude` command, found in its known places or chosen by the user, and its JSON
answer; the app edits no file of Claude Code. With no `claude` at hand it shows the two commands to paste in a
session. At each start the app compares the registered folder with its own and offers to repair it, since a
moved app stops the plugin from loading. Claude Code loads the plugin from the bundle and wrote nothing there:
the files and the signature were the same after every plugin command and after a session that loaded the module
without a turn. Track 5 repeats it with an interactive one.

For other harnesses the app shows what to register, `explosive-sandbox mcp`, with a button to copy it.

### Who has a version before the app

One published version of the plugin downloads its binary: 0.2.0. There is none between it and the app: what
other plans added since comes out with the app, in one release.


- **The data** stay where they are, in the same format: policy, journal, launchers.
- **The public marketplace** `entelekheia` goes on, with its other plugins. This repository's root, which its
  entry reads from the default branch, becomes, at the app's own version, a plugin with no tool, which says that
  the product is now an app and where to get it. Its manifest keeps both options of the plugin before it: Claude
  Code shows a value only while the installed manifest declares it. The app's plugin lives in a folder of its
  own. So the change reaches the default branch with the release that has the app, and never before it.
- **The network of `verify`**: 0.2.0 does not know the key. Absent means `ask`, so nothing is written for it.
- **`container_service`** is taken to the policy by Connect, before the old plugin is removed, and only when it
  is the stricter: a policy with `start` and an option of `refuse` becomes `refuse`, a value both know.
- **A policy it cannot read.** It shares the file, and refuses every run over a key or a value it does not know,
  or without `queue.maxConcurrent`. Tried with the published 0.2.0: `verifyNetwork`, `containerService: never`
  and no `maxConcurrent`. So Connect and `setup` write none of them to a policy that exists: every default of
  this plan is the meaning of an absent key, and a number of slots already there stays. Only the user's change
  of a setting writes one. Before that the app looks for processes that run from `release/` in the data
  directory, and says, in the question that a save may ask anyway, how many open sessions will refuse runs until
  they are opened again. An old session that is missed refuses, with the policy named, and runs nothing with
  less than was asked.
- **Its processes** go on until their sessions close. They share the queue, and their entries are read.
- **What is left over**, `release/` in the data directory and the old plugin's own directory, is named in the
  release's notes, to be removed by hand. There are no users to build a screen for.
- `bin/explosive-sandbox`, `bin/release.sha256`, `install.sh` and `scripts/package-plugin.sh` are removed.

### The certificate

A run's view answers two questions apart, as Plan-006 has them: what happened, and what ran.

```text
WHAT HAPPENED   ok · 4.1 s · peak 180 MB
WHAT RAN        commit 2d00fbf and 3 files that differ
  Packages      711 the same as npm's cache
                1 changed · 47 not checked yet
  Changed       1 created · 1 deleted
                                              [Verify…]
```

- Packages have one line for each package manager. "The same as npm's cache" is
  `data.packages.<manager>.intact`, and is never called proof. What vouches for them is in the answer,
  `vouched`, by manager and step: `signed` by the registry, `published` as crates.io says, or `locked` by the
  commit's lockfile (ADR-0007). Each step is shown by its own words, a step the app does not know by its name,
  and none is called better than it is. `unconfirmed` reads "not checked yet" and has no warning colour: it
  includes packages that only the lockfile vouches for, and with pnpm all are there before `verify`.
- Names, the answer's summary and the paths in its reasons hold text of the project, and are drawn as the app
  draws all untrusted text. A result or a reason that the app does not know is shown by its name with a neutral
  mark, never as a success.
- A `secure` run, one that never reached a stage, one with no commit and one whose files were not read whole say
  why they cannot be verified.
- **An answer that exists is shown** with its date and commit, and the button then reads "Verify again".
  Plan-006 keeps the answers of `verify` and adds `run --verify`; the app reads what it keeps, and has no store
  of its own. Which answer stands for a run is the core's to say, never the app's. A run nobody checked says
  "not checked yet". One that was checked only against a commit chosen by hand, having none of its own, has
  answers and none that stands for it, and says that. The lists of runs show the result alone.
- **Verify** runs `explosive-sandbox verify` against the run's own commit in the project's folder, so its answer
  is kept the same way. Beside the button, before its first use, the app says that names and versions of
  packages go to `registry.npmjs.org`, and those of vendored crates to crates.io, and that missing archives are
  downloaded from there, with a choice to stay offline.
- The answer is `verified`, `unconfirmed`, `differs`, or `none` with the reason there is none, and says whether
  it was made offline. Its reasons come first, each with its count and places, then how many packages have each
  step. What a verified run lets through is named in the first line, as `verify` does. The screen shows what the
  kept answer holds; the whole report, file by file, is the command's.

### Packaging and updating

The release builds the app for Apple silicon, signs from the inside out (launchers with their own entitlements,
Sparkle, the app), notarises it, staples the ticket and publishes one disk image. The app updates itself with
Sparkle 2, which reads a feed attached to the latest GitHub release, so there is no server. The feed is signed
with a key of its own, which joins the secrets of the release environment; if it is lost, an update signed with
the same Developer ID can bring a new one, which Sparkle calls key rotation; both cannot change at once.

The launchers are signed in advance with an exception relative to the home directory, as Plan-005 has them. For
the default data directory they run from the bundle, where they are always of the app's version, and `setup`
copies nothing: a copy would stay old after an update, since nothing runs `setup` then and `check_launcher`
looks at the signature and not at the version. For a custom data directory `setup` signs on the machine, as
today, and writes the hash of the bundle's launcher beside each; a native run compares it, and refuses naming
`setup` when it is of another version. Track 7 first proves that a launcher inside a bundle isolates as the
copied one does. If it does not, a copy is compared with the bundle's at each native run, and made again under
the native lock.

**The app updates only while it is open.** Runs work with it closed, so a version can stay for long. The status
says the version and the date it was built, and the pane and the command say so when it is older than ninety
days. Nothing asks the network for that.

An update replaces the bundle. Runs at work keep the executable they started with, and the next run is of the
new version. The plugin's own text and hooks change at the next session. One version is written in `Cargo.toml`,
the plugin's manifest and the app, and the tag must match them.

**The picture in `README.md`.** The app's window takes the place of the icon at the top, in the `<picture>` that
is there, in a light and a dark version. It shows the main window with the list of runs, `ok`, `oom` and
`timeout` among their verdicts, and one run open. The runs are made for it, in a data directory of its own, from
invented projects such as `demo`: no real name, path with a user in it, command or output is in the picture.

### What moves from Plan-005

| Track | Stays there | Comes here |
|---|---|---|
| 4 | the policy editor, starting the container system | setup from the app, which needs the executable in the bundle |
| 5 | nothing | the launchers signed by the release: only the app's release has a place for them |
| 7 | nothing | stopping a run, by signal in place of a request file; memory while it works, with the host's side added |

Plan-005 is not edited from here. Plans 005 and 006 close and reach the default branch together, and this plan
starts from there.

## Tracks

The order is 1, 2, 3, 4, 5, 6, 7, one at a time. Track 1 is in before Plan-008 opens its Track 2. Track 3 comes
after the first track of the plan for a shared statement of a run (its number is 009), which writes in
`src/stage.rs`, `src/compose.rs` and `src/verify.rs` too. Tracks 2, 3 and 4 write in `src/backend/` and the
queue. Track 5 shows what Track 4 adds to the status. Tracks 5 and 6 both write in the app's run view and
settings. Only the second half of Track 6, finding out what the app's memory holds, can run beside Tracks 3 and
4, since it changes nothing.

Until Track 7 the plugin at the repository's root, which is its manifest, `hooks/`, `commands/` and `bin/`, is
not touched: the public marketplace serves it from the default branch. Track 2 makes the app's plugin in a
folder of its own, from a copy of those files, and Track 7 puts the notice in the place of the old one.

- [x] **Track 1 — One executable.** (dossier (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/055-one-executable.md`)) The binary's library, the two
  modes, the release profile, the bundle's layout, the core's one search for `container`; the icon's catalogue
  was to shrink, and Xcode has no way to do it that keeps the drawing. At the end, the command inside the bundle
  passes the binary's integration tests; it starts within 5 ms of the plain binary; a run whose reader closed
  its pipe still cleans up; the app opens as before; the bundle is for Apple silicon only; and its size is
  recorded.
- [x] **Track 2 — A process per run, that ends well.** (dossier (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/056-a-process-per-run.md`)) The
  signals, the end of the parent, `stop`, the MCP server that starts a process per run, the app's plugin with
  the tools in its hooks module, and both sides of "Asking the person": in the core, `never` for the container
  system, `ask` for an absent `verifyNetwork`, what `validate` says needs a yes and `--network-approved`; in the
  module, the one function that asks. At the end, on each backend, an interrupted run ends as `interrupted` with
  its output and a line in the journal, its virtual machine or processes gone; Escape in an interactive session
  and killing Claude Code do the same, and touch no run of another session; of four runs, killing one process
  leaves three; `stop` refuses a run of 0.2.0, a name that is not alive and a pid whose start is not the
  entry's; it ends one that waits as `refused`; and it fails, killing nothing, when the process is suspended;
  with `secure` on, no text of a run is in the queue or the journal; each choice of "Asking the person" does
  what its table says, in a session, in `claude -p`, over MCP and on the command line; no answer but the one
  that names the kernel downloads it; a model that sends the approval as an argument gets none, in Claude Code
  and over MCP;  a run killed outright leaves the pane within ten seconds; and with a session and its pane open
  and no run, no process of the product exists. It writes ADR-0003: no process at rest, one for each run, which
  executable the module starts and what vouches for it. A security review on the strongest model reads it before
  it merges.
- [x] **Track 3 — What a run costs.** (dossier (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/057-what-a-run-costs.md`)) The trash and its limit, the
  single probe, the journal read from its end, and the doubt that is missing on a link to another version. The
  disk watch is fixed before this plan starts, by the rule under "The cost of a run". At the end, on a project
  of some 17,000 files, a run answers in some half of the time of before (it came to 52% for a container, of
  which 1 s is the start of its machine and the command, and to 42% for a native run), measured on the same
  machine; an idle run uses at most 5% of a core, with that fix in; a deletion that was killed is finished by
  the next run; four runs in a loop for ten minutes never leave more than four stages in the trash; a link to
  another version than the lockfile's leaves a doubt in the record; and a link planted in a stage is not
  followed by the deletion. A security review on the strongest model reads it before it merges.
- [x] **Track 4 — Admission and usage.** (dossier (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/058-admission-and-usage.md`)) The rule, the optional
  `maxConcurrent`, the published sample, the status document. At the end, with room, four container runs work at
  once and a fifth waits; native runs waiting for each other hold no slot, and a container run enters beside
  them; with too little memory for it a second waits and says so, and so does it under a warning, whatever is
  available; an existing policy with `maxConcurrent: 1` still means one; and the usage shown is within 10% of
  what macOS reports for the virtual machines.
- [x] **Track 5 — The app, setup and Claude Code.** (dossier (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/059-the-app-connects.md`)) The usage
  panel, stopping, the two permissions in the settings, setup, Connect, the repair of the path, the migration.
  At the end, an account with 0.2.0 and one that already has the notice connect with one click and keep their
  policy, history and options; options that cannot be read stop it with nothing removed; a `deny` of the old
  name is shown; a session of 0.2.0 left open still runs; changing a setting that one cannot read warns first;
  the other plugins of the public marketplace still load; after an interactive session `codesign --verify --deep
  --strict` accepts the bundle; a moved app is repaired from the app; the Start button works under "never"; and
  a permission changed to "always allow" is listed and confirmed.
- [x] **Track 6 — The certificate, and the app's memory.** (dossier (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/060-what-ran-in-the-app.md`)) The
  screen, the button, and what the 46 MB are. At the end, a run verified from the terminal shows its answer in
  the app without a click; a run of each kind reads as the design says; "verified" is on screen only after
  `verify` answered it; nothing is asked of the network before the notice was seen; and the app's memory with no
  window open is recorded against the aim. The aim of 25 MB is met until a window is opened, by a setting of the system's allocator in the
  app's `Info.plist`: 15 MB at rest, 23 after the menu, 29 to 34 after the window. Nothing of the app's own was worth 1 MB.
- [x] **Track 7 — The release.** (dossier (closed dossier — `git show 44e6607ba4ead449e2d50a4b4ca8b999960a18f8:project/tasks/061-the-release.md`), and that of the native runs (closed dossier — `git show 44e6607ba4ead449e2d50a4b4ca8b999960a18f8:project/tasks/063-native-runs-with-the-released-signature.md`)) Launchers signed in advance,
      notarisation, the disk image, Sparkle, the notice in the public marketplace, the removal of the shim,
      `README.md` with the app's picture, and `AGENTS.md`. At the end, a notarised build runs on a clean account
      a command of each backend without `codesign` having been called there to sign; a custom data directory
      still gets launchers signed on the machine; it updates itself to a second build while a run works, which
      ends well, and the next native run uses the second build's launcher; the notice loads from the public
      marketplace; and `README.md` shows the released app in light and in dark, with invented projects only. A
      security review on the strongest model reads it before it merges.

      The code is ready, packaged ad hoc and reviewed. On 2026-12-28 and 29 the maintainer had a build of it installed, and these passed: the
      questions about a folder, the network and a certificate; stopping a run from the app, which came back as `interrupted`, "the
      user stopped it"; a real session of Claude Code with the app connected, after which the app's seal is whole;
      quitting with changes that were not saved; "Save as…" through the system's panel; and
      `tests/container_service.rs`, which stops the container system. The key of the updates is made and stored in the repository's settings.
      On 2027-01-02 0.3.0 was released from the release workflow on GitHub, signed with the Developer ID, notarised and stapled, as a
      draft that the maintainer tried and then published. Before that run passed, five changes made the tests hold on the runner, which is
      slower than this Mac and has three cores: the tests' own git runs no maintenance in the background, the tests of a question use
      their fake `container`, a hold outlasts what it holds, and two counts follow the machine they run on. With the published app
      installed, `scripts/prove-signed-app.sh` passed, the feed served at the latest release is the draft's, signed with the key of
      the updates, and the public marketplace serves 0.3.0. The clean account was not tried, and it goes to "After 0.3.0".

      What the first use asked for came in here too, before the release (dossier (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/062-what-the-first-use-asked-for.md`)): a folder that the
      policy does not admit is asked about, once or for good; a run has a description, which a model has to give; a tool reads what a run left; what was cut, and
      a disk ceiling that is `soft`, are said; the plugin has a short skill; and a certificate that a model asks for waits for a person's yes.
- [x] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file itself is
      kept. Stays unchecked until the plan is actually closed; a track list that is otherwise complete but has
      this box open is not finished.

## Carried from the plans before

Debts and conditions found while Plans 005 and 006 ran, each with the track that meets its place in the code. A
track either settles its items or says why not.

- **Track 2.** Asking for a slot, and reading the queue, wait for `queue.lock` with no limit
  (`crates/core/src/queue.rs`): a process suspended while it holds that lock stops every run. A run's start is
  written only when the queue is free within 250 ms and is not tried again, so a run at work can stay
  "preparing".
- **Track 3.** A link to another signed version than the lockfile's is `verified` with no doubt recorded: the
  doubts are of package folders alone (`doubt`, `src/packages.rs`). It is mended here, before Track 6 shows a
  certificate. Reading the journal takes a line whole, whatever its length (`crates/core/src/journal.rs`). The
  debt in `src/repo.rs`, on pack entries that yield nothing, goes to Plan-008, which changes that file while
  this plan runs.
- **Track 5.** A `container` killed at its deadline can leave a process it started (`ContainerProgram.ask`). A
  process killed between a new policy file and its rename leaves `.policy.json.<pid>.<nanos>`, which nothing
  removes. Edits of the policy that were not saved are lost when the app quits, with no question. No test holds
  that a folder chosen in the panel joins the list as it is by then, or that Save is off while a text is typed
  and not added.
- **Track 6.** A member can hold characters that reverse the direction of text, so the certificate's screen
  shows them as the app's other text does.
- **Track 7.** No workflow builds the XCFramework or runs the Swift tests. The app names only UniFFI, which is
  under MPL-2.0, and the other crates in the library ask for notices of their own. The built app holds paths of
  the machine that built it, from Rust and from Swift. Its version is 0.0.0.

## After 0.3.0

Kept for later:

- **The app's experience.** The windows are approved for this release as they are. What a person meets in them is to be looked at as a whole.
- **`sandbox_run` with neither `project` nor `files`.** A command alone is refused today, and is to be accepted.

Smaller debts that the tracks left:

- A run with a large ceiling can be passed over by small ones, since there is no order of arrival, and is refused when its wait ends.
- A native run that is suspended while it waits keeps the lock of native runs, and the others are refused for as long.
- A cancelled run is not asked about while one lockfile is read: 0.8 s for one of 22 MB.
- `stop` prints `ok` also when the container could not be seen to end. The verdict says it.
- "Open in app", in the pane, opens the app in `/Applications` alone.
- The lists of the app do not say that a command of more than 32 arguments is cut.
- The workflow runs no test that draws a window: they run before the tag.
- The proof on a clean account of a Mac: the app's image, "Connect to Claude Code" and one request, with nothing typed in a terminal.
- A look at a project whose git is doing its maintenance at that moment gives up, and what it would have found is `unconfirmed`.
- Three tests fail only on a machine much slower than the runner: a reader's bound of processor time, a read of references that overruns its
  deadline, and a slot of the queue read at every moment.
- The tag of a release is checked to be on the default branch only by the workflow that the tag brings; the approval of the `release` environment
  is the gate.
- The emptying of containers for launchers signed ad hoc, and that of the native root, run in the command with no limit of time; a mounted volume
  whose server no longer answers can hold the emptying past its time, and the lock it holds keeps away the runs of this program alone.

## Success criteria

- On a clean account of a Mac with `container`, its kernel and the default image, the app's disk image, "Connect
  to Claude Code" and one request in a new session give a verdict, with nothing typed in a terminal. Where one
  of the three is missing the app says which, and what to do.
- With that session open and no run, `pgrep -f explosive-sandbox` prints nothing once the app is closed, and a
  run asked then works.
- `/usr/bin/time -l` of a run of `sleep 10` shows at most 0.5 s of processor more than one of `sleep 0`.
- `cargo test --workspace`, `cargo test --features integration`, `claude plugin test` on the plugin's folder and
  the Swift packages' tests pass.
- `codesign --verify --deep --strict` and `spctl --assess` accept the released app, and `lipo -archs` prints
  `arm64`.
- `git grep -n release.sha256` finds only records under `project/`.
- `./scripts/check.sh; echo $?` prints `0`.

---

## Decision Log

- Decision: the app is required. It defines the plugin's functions, and the download of a separate binary ends.
  The app can configure itself in the harness, what falls takes only its own run, and the user sees how much of
  the machine the sandbox uses.
  Rationale: the maintainer's ruling, with less waste as its aim: nothing is spent twice because there is memory
  for it.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: in Claude Code the tools are served by the plugin's hooks module, with no process at rest. MCP
  stays, over stdio, for the other harnesses. No HTTP.
  Rationale: the maintainer asked whether HTTP was worth it and accepted the answer: with Claude Code served
  otherwise it would save some 2 MB for each session of another harness, against a port, a secret and no tools
  while the app is closed.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: the separate binary is no longer published; the app gives the command to the terminal. Servers and
  CI without the app are not supported.
  Rationale: the maintainer's ruling. One way to install, sign and update.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: runs at once follow the machine's memory, up to four, in place of a fixed one.
  Rationale: the maintainer's choice. A fixed number waits with memory free and starts under pressure.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: the app updates itself with Sparkle.
  Rationale: the maintainer's choice over a notice with a link and over Homebrew alone. Of 14 processes found
  open, 8 were of an old version.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: the plugin in the public marketplace becomes a notice that points to the app. The app's own
  marketplace has another name, `entelekheia-explosive-sandbox`.
  Rationale: the maintainer's choice, over freezing 0.2.0 and over removing the entry, knowing that there are no
  users today. Two names were offered; the other, one for all apps, would have each app replace the one before.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: `verify` runs from the app only at a click, with the notice about the network beside it.
  Rationale: the maintainer's choice over running it after every run, which would use the network and may take
  minutes.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: `run --verify`, and the answer kept, belong to Plan-006; this plan reads it.
  Rationale: the maintainer's ruling, so that there is one path and one store.
  Date / Author: 2026-12-23 / Danilo Borges, relayed by the coordinating session

- Decision: an agent may ask for a `verify` that uses the network. The plugin's module asks for approval when it
  catches the call, and a setting of the app approves by itself.
  Rationale: the maintainer's ruling.
  Date / Author: 2026-12-23 / Danilo Borges, relayed by the coordinating session

- Decision: that setting is a key of the policy with three values, the start of the container system takes the
  same form, and where nobody can answer the strict answer holds.
  Rationale: one place to write and one to enforce. Other harnesses, where nothing asks, get the network only
  with "always allow".
  Date / Author: 2026-12-23 / the session writing this plan, revertible by the maintainer

- Decision: coordinator ruling 25, revertible by the maintainer. One key with three values in `policy.json`;
  "ask" is for tools and not for the command line; the approval stays out of the tool's schema; another harness
  under "ask" stays offline.
  Rationale: typing the command is asking, and an approval the model could send would be its own.
  Date / Author: 2026-12-23 / the coordinating session

- Decision: under "ask", where nobody can answer, `verify` stays offline and says so in its answer.
  Rationale: the maintainer's ruling. Nothing leaves the machine without a yes, and "always allow" opens those
  cases.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: who does the work. The main session does Tracks 1, 2 and 7. A subagent does each of Tracks 3, 4, 5
  and 6, behind the acceptance of its track. A reviewer of its own, on the strongest model, reads Tracks 2, 3
  and 7 for security.
  Rationale: the maintainer's ruling. An error in the first three reaches every other track or the user; the
  other four have an acceptance that a gate can judge.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: Apple silicon only.
  Rationale: `container` needs it, `README.md` says it and no release was built for another processor. The app
  stops carrying the second half of its executable.
  Date / Author: 2026-12-23 / the session writing this plan, told to the maintainer, who can revert it

- Decision: one executable with two modes, `opt-level = "z"` with the hashing crates at `3`, `panic` kept as
  `unwind`.
  Rationale: the measurements under Design. The two modes cost 1.8 ms.
  Date / Author: 2026-12-23 / the session writing this plan, revertible by the maintainer

- Decision: a run is stopped by a signal to its own process. Replaces the request file of Plan-005.
  Rationale: the reason against a signal was one process that owned four runs.
  Date / Author: 2026-12-23 / the session writing this plan, revertible by the maintainer

- Decision: coordinator ruling 21, revertible by the maintainer. Plan-005 keeps its Track 3 and a smaller Track
  4, the policy editor and starting the container system. The setup in the app, the launchers signed in advance
  (its Track 5) and stopping a run with its live memory (its Track 7) come here. Plans 005 and 006 are merged
  together, and this plan starts from there. The shim leaves the default branch only with the app's release.
  Rationale: what moved needs the executable in the bundle, the app's release, or one process per run.
  Date / Author: 2026-12-23 / the coordinating session

- Decision: coordinator ruling 22, revertible by the maintainer. The disk watch is fixed ahead of this plan,
  once Plan-006 is in the default branch, as a change of its own. Its tests are a fast writer, a file held open
  while it grows and space reserved without writing, none of which passes the limit by more than today, and a
  security review reads it.
  Rationale: version 0.2.0 has the cost too, and the fix is small and touches no format, policy or queue.
  Date / Author: 2026-12-23 / the coordinating session

- Decision: the app's window takes the place of the icon at the top of `README.md`. By coordinator ruling 28,
  revertible by the maintainer, it comes with the app's release.
  Rationale: the picture is the maintainer's request. Before the release a reader could not install what it
  shows, and the certificate's screen is still to change.
  Date / Author: 2026-12-23 / Danilo Borges, relayed by the coordinating session; the moment is that session's

- Decision: the app's Start button starts the container system at one click, and only the kernel's download is a
  separate choice, off by default. A save of the policy that allows more asks, and lists all that changed. The
  images are suggested from those on the Mac, and a missing one shows the command that pulls it.
  Rationale: the maintainer's rulings while trying the policy editor of Plan-005. What follows for the module's
  question, the two permissions and the setup here is this session's reading of them.
  Date / Author: 2026-12-25 / Danilo Borges, relayed by the coordinating session

- Decision: under a warning of memory pressure runs stay one at a time. The rule by available memory alone is
  not adopted.
  Rationale: the maintainer's ruling, asked again after the review said that a warning would hold the queue at
  one.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: the wait for the queue's lock has a limit and keeps its order: a thread takes the system's own wait,
  and is given up on in time.
  Rationale: trying again and again has a limit too, but whoever reads the status in a loop then keeps every run
  out; the queue's own test showed it.
  Date / Author: 2026-12-26 / the session running this plan

- Decision: the end of the parent is asked for on every turn, in place of `kqueue`, and `container` gets a
  process group of its own.
  Rationale: the loops that act on a stop turn every 10 to 50 ms already, and a client ended by the same Ctrl-C
  as its run was a race for each call.
  Date / Author: 2026-12-26 / the session running this plan

- Decision: `container` comes from two fixed places and never from the `PATH`. By the coordinating session,
  revertible by the maintainer.
  Rationale: a project can put a program of that name in the `PATH`, by a relative folder or by the one `npm
  run` adds.
  Date / Author: 2026-12-26 / the coordinating session

- Decision: the app needs macOS 26 or later.
  Rationale: the maintainer's ruling. Apple's `container` is made for it. The reason given with the question,
  3.1 MB less in the icon's catalogue, did not hold: Xcode 27.3 puts the flat drawings in for macOS 26 too, and
  no option of its compiler leaves them out. The maintainer was told.
  Date / Author: 2026-12-26 / Danilo Borges, relayed by the coordinating session

- Decision: an adversarial review of this plan, asked by the maintainer, found no blocker, eight major points
  and four minor ones. All were checked and all are taken into the text: the options that the notice would hide,
  the pane that would keep a killed run, the admission that a level of warning would hold at one, old launchers
  after an update, rules that name the old tools, which executable the module trusts, a trash with no limit, the
  order with Plan-008, native runs that hold slots, the doubt missing on a link, the app that updates only while
  open, and Sparkle's key.
  Rationale: checked against the code, the command line of Claude Code in a configuration apart, and Sparkle's
  documentation. The doubt on a link was read in the code and not reproduced.
  Date / Author: 2026-12-25 / the session writing this plan

- Decision: the app is the next release. No version comes out between 0.2.0 and it, and this branch is where the
  work of Plans 009 and 010 meets it.
  Rationale: the maintainer decided it on 2026-12-27. A version between would have made one more migration, from
  a plugin with a server to one without, for nobody.
  Date / Author: 2026-12-27, Danilo Borges.
- Decision: what a tool asks for goes through one command, `tool`, with the model's arguments on standard input,
  and `run` loses its hidden flags for that.
  Rationale: a declaration has text that a model chooses. As an argument it can fail to start the process, by
  its length or a null character, and the module would have had to know every field of every tool. Now the
  program alone reads them.
  Date / Author: 2026-12-27, Claude Opus 5.6.
- Decision: up to four runs at once, by the memory that is free, is the default, and is not looked at again.
  Rationale: the maintainer's word. It ends the sampling of a working day that Track 4 was to bring first.
  Date / Author: 2026-12-27, Danilo Borges.
- Decision: the app saves the declaration of a run too, in the run's repository or in a folder the person picks,
  always as `.explosive-sandbox/journal/` in it. The command does the writing, with a new `--to`, and so does
  its tool, there only under `projectPaths`. The page beside it is the usual one in the root of the run's
  repository, and elsewhere says that its declarations come from a project tested in another place, without its
  name.
  Rationale: the maintainer's, who wants the app to do what the command does. The app writes no public text by
  itself: it asks for both, and says that they are public.
  Date / Author: 2026-12-27, Danilo Borges.
- Decision: a folder that `projectPaths` does not admit is asked about: once, always or no. "Always" writes it in the
  policy, by a hidden command that the plugin starts after the yes, and is not offered for the home, what contains it,
  or its hidden folders. With nobody to ask the run is refused, as before. The question shows the folder, the
  description, and that the run has the network when it has it.
  Rationale: the maintainer's ruling, after the first real use. A yes is no argument of a tool, so a model cannot give it.
  Date / Author: 2026-12-28, Danilo Borges.
- Decision: a model has to say what a run is for. The description is shown as the model's text, in the lists beside the
  command itself, and none is kept with `secure`.
  Rationale: the maintainer's ruling: a list of commands does not tell what they were for.
  Date / Author: 2026-12-28, Danilo Borges.
- Decision: a model reads the output and the files of a run by its name only when the policy admits its project or a
  person allowed it for that run. A run with no project is read by the session that made it.
  Rationale: the journal has the runs of every session.
  Date / Author: 2026-12-28, the session running this plan.
- Decision: the pane opens with `/explosive-sandbox-status`, and the old name is not kept.
  Rationale: the maintainer's ruling.
  Date / Author: 2026-12-28, Danilo Borges.

## Outcomes & Retrospective

Shipped as 0.3.0 on 2027-01-02, all seven tracks. Against the goals:

1. **One download.** Met. The app carries the plugin, the command line and the MCP server in one executable at one version, and the
   shim, its pins, `install.sh` and the separate binary are gone; `git grep -n release.sha256` finds only records under `project/`.
2. **No process at rest.** Met. With a session of Claude Code open and no run, `pgrep -f explosive-sandbox` printed nothing on
   2027-01-02, and each run is a process of its own ([ADR-0003](../adr/0003-a-process-for-each-run-and-none-at-rest.md)).
3. **A run answers before its copy is deleted; an idle run is cheap.** Met. On the released app, `/usr/bin/time -l` of a run of
   `sleep 10` spent 0.36 s of processor against 0.29 s for `sleep 0`, where the aim allowed 0.5 s more.
4. **Runs follow the machine's memory.** Met by Track 4's rule, at most half the processors and never more than four.
5. **The app connects itself and moves a user of 0.2.0 over.** Met on the maintainer's own account, where a session of 0.2.0 was
   moved with its policy, history and options. **Not met as the success criterion asks**: the run on a clean account, with nothing
   typed in a terminal, was never made. It is the first item of "After 0.3.0".
6. **"Verified" only as the answer of `verify`.** Met by Track 6, with tests.
7. **The app updates itself.** Met on this Mac over a feed of its own, with a throwaway key: a run at work ended well and the next
   run was the new version's. The first update over the published feed will come with the next version.

The success criteria, run on 2027-01-02 on the released app: `codesign --verify --deep --strict` and `spctl --assess` accept it
(notarised, Developer ID), `lipo -archs` prints `arm64` for both executables, `./scripts/check.sh` exits `0`, and the release
workflow passed `cargo test --workspace`, the Swift tests of the binding and of SandboxKit. The clean account is the one left.

What the plan did not predict: the release was the longest track. A build signed with a team showed that macOS treats the containers
of a team's launchers otherwise than ad hoc signatures, which no gate until then could see
([ADR-0008](../adr/0008-containers-by-signer-emptied-by-the-app-itself.md)); and the runner, slower than this Mac, found tests that
held on it only by its speed.

---

## Related

- [Plan-005](./shipped/005-the-app-and-the-store-spike.md) — the app, and the tracks this plan takes over.
- [Plan-006](./shipped/006-run-provenance.md) — the certificate and `verify`.

- Task dossiers closed and removed per the task lifecycle (`Planned → In Progress → Done → file removed, git history is the archive`):
  - `git show 44e6607ba4ead449e2d50a4b4ca8b999960a18f8:project/tasks/061-the-release.md`
  - `git show 44e6607ba4ead449e2d50a4b4ca8b999960a18f8:project/tasks/063-native-runs-with-the-released-signature.md`
