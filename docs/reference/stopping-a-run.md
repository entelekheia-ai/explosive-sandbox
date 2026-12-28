# Stopping a run

Each run is a process of its own, and ends in one of these ways before its time:

| Who asks | How |
|---|---|
| Whoever started it | `SIGTERM`, `SIGINT` (Ctrl-C) or `SIGHUP` to its process; in Claude Code, Escape; over MCP, a cancelled call |
| You, from anywhere | `explosive-sandbox stop <name>`, with the run's local name as `status` shows it |
| You, in the app | "Stop…" on a run at work or waiting, in the menu or in its view, and a yes |
| Nobody | the process that started it ended, for a run that the plugin or the MCP server started, or one with `--with-parent` |

A run whose command had started ends as `interrupted`: the verdict says who asked and has what the command had printed. One that
waited or was being prepared ends as `refused`, since it never ran. Both are in the journal, and no other run is touched. Only a
process asked in its first moments, before it has read what it is to run, just ends: nothing ran, and nothing is written. When the
container could not be seen to end the verdict says that too, and the next run stops it.

`nohup explosive-sandbox run …` goes on when its terminal closes.

`stop` waits until the run has left the queue and prints `{"ok": true, "run": "<name>"}`. Its exit code is 2, with the reason in
`refusal`, when

- no run of that name waits or is at work;
- the run is of a version up to 0.2.0, whose process can own other runs: it ends by itself, or with its session;
- its process is not proven to be the run's, by the time it started;
- it does not end within thirty seconds. It is not killed, which would leave its sandbox behind: its own timeout still
  ends it.

The app runs the same command, says the same reasons, and sends no signal itself.

A process that is killed outright (`SIGKILL`) ends no sandbox and writes no line. The next run removes what it left.
