# Journal

What each run leaves on your disk, for how long, and how to keep its text out.

**By default, the command of every run, its output and the files it changed are written to your disk**, the
output and contents up to the run's `outputBytes` limit.
Each verdict from `run` or `sandbox_run`, refusals included, adds one line of JSON to
`journal/runs.jsonl` in the data directory. The files are readable by your user only (unless the directory you
chose for the data passes an access control list on to them), and nothing is
redacted: a password on a command line or a token a program prints is stored as it is.

A line holds the run's identifier and start and end times, the entrance (`cli` or `mcp`), the command
(`argv`), what its caller said it was for (`description`), the project's path, the folder that was copied for the run (`folder`), that folder again as `allowedOnce` when you allowed it for this run alone, the limits the spec asked for, and the whole verdict: `stdout`, `stderr`,
the paths and contents of changed files, and the reason of a refusal. It says which files the run started
from too: the commit the project is at and what differs from it, each with its hash, which installed packages are
as they were published, and the names and hashes of the files the run
created, changed or deleted. For a run in a container it says whether Apple signed the `container` program that ran it
(`containerSignedByApple`). Nothing signs it, and it does not cover the project's own `.git`, whose hash is apart.
`explosive-sandbox schema journal-entry` prints its shape.

Lines are kept by count and size, not by age. When `runs.jsonl` holds 1000 lines, or the next line would
take it past 64 MiB, it becomes `runs.1.jsonl`, replacing the one before. A single line larger than
64 MiB, which a run that asks for a large `outputBytes` can produce even under the default policy, has a
file to itself. No line is longer than 256 MiB: a run that printed more is recorded as with `--secure`, without its text, and
says so on standard error. Delete the `journal/`
directory to erase what it stores. A run that got a [declaration](./certificate.md) has its whole line in `certificates/` too, which is not rotated: delete that one as well.

A line also has the image's name and digest, what the policy filled in, and a hash of the spec without the values of its environment variables, by which a
spec shown later can be told to be that run's.

To keep the text out, ask for it in any of these ways; one is enough, and none turns off another:

- `"secure": true` in the spec, which is also a parameter of `sandbox_run`, for that run;
- `--secure`, on `run`, or on `mcp` for every run that server takes;
- the plugin's `secure` setting (`false` or `true`, default `false`), for every run the plugin takes;
- the environment variable `EXPLOSIVE_SANDBOX_SECURE` set to anything but `false` or nothing.

A line then keeps none of the text: no
command, no output, no name of a file or hash of a single one, no commit, a refusal keeps the policy key but not its reason, and an
interrupted run keeps the kind but not what interrupted it.
It keeps the sizes of what was left out (`omitted`), one hash over all the files, by which two runs can be told
equal, the hash of the project's `.git` folder, how many files there were and changed, and also the identifier, which names the project, the
project's path, the limits, and how the run ended: verdict kind, exit code, durations, peaks and
`enforced`. Who has the project can compute the same hash from a clean checkout, and so tell which commit ran. The verdict you receive is complete either way, and earlier
lines are not rewritten. `verify` has no answer for such a run, and keeps no text of it. A spec that cannot be read is still heard when it holds the word `secure`.

A run that cannot be recorded says so on standard error, once per reason in an MCP server; its verdict and
exit code do not change. A run waits at most two seconds for another process that is writing the journal, and
a call refused because too many are pending, at most four.
