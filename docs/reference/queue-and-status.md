# Queue and last runs

What `status`, `sandbox_status` and the pane in Claude Code show.

`explosive-sandbox status`, and the MCP tool `sandbox_status`, answer with one JSON document: the memory
budget and slots, the runs that hold a slot, the runs that wait, and the last ended runs, newest first (20,
or `--recent <n>` up to 100). It covers every run that shares the data directory, whichever project or session started it.
What a run printed and changed is left out and its sizes are given; the [journal](journal.md) has the text, unless it was kept out.
In Claude Code the plugin's `/sandbox-status` command shows the queue and the last 10 runs in a pane beside the
chat, read again every two seconds until you close it. Outside the terminal, a run in a container has a button that
opens it in [Orchard](https://github.com/andrew-waters/orchard), if you have that app in `/Applications`.
`explosive-sandbox schema status` prints the document's shape. When the state cannot be read, the answer is
`{"ok": false, "refusal": …}` and the command exits 2.
