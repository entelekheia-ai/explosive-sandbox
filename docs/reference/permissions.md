# What an agent needs your word for

Claude Code asks you in a window of its own. An agent cannot answer it, and no argument of a tool counts as a yes. With nobody to answer, as in `claude -p` or in another
harness, the answer is no.

| Before | You are shown | You can answer |
|---|---|---|
| a run in a folder that `projectPaths` does not admit | the folder, what the agent says the run is for, and whether it has network access | Allow once, Always allow, Don't allow |
| a check of packages on the network | the folder and what is sent | Allow once, Stay offline |
| a start of Apple's container system | why | Start, Don't start |
| a download of the Linux kernel | its size | Download and start, Don't download |
| a certificate | its two texts and the folder | Save, Don't save |

A text that cannot be shown whole and exactly is not shown: the answer is then no, and a notice says so. Once the run is in
the queue, the app and the pane show its command, unless it is secure.

## A folder

"Allow once" is for that folder, for that run, and for what is asked later about that run: its output, `verify` and its certificate. When the folder's path leads elsewhere by the
time the run starts, after a wait in the queue too, the run is refused.

"Always allow" adds the folder to `projectPaths` in `policy.json`. Later runs in it are not asked about, those with network access too, where the policy allows that. It is not offered for the root of the disk, your home, what holds it, and
what programs keep keys and settings in: `~/Library`, the hidden folders of your home, such as `~/.ssh`, and what is in them. Where a hidden file or folder of your home is a link, the place it leads to, and
the folders that hold that place, are left out too. When such a link cannot be read, or there are too many, "Always allow" is not offered at all; "Allow once" is. Take a folder out again in the app, under Permissions.

`macos-native` also needs the folder in `nativePaths`, which no question opens.

## The two permissions in the settings

Two of these have three choices in the app's settings under Permissions, and each is a key of `policy.json`.

| | "Ask me" | "Always allow" | "Never" |
|---|---|---|---|
| Check packages on the network, `verifyNetwork` | no key | `allow` | `never` |
| Start the container system, `containerService` | no key, or `refuse` | `start` | `never` |

- **Check packages on the network.** Comparing a run with the published packages sends the names and versions of its npm packages to
  `registry.npmjs.org`, those of its vendored crates to `crates.io`, and the address of each Swift package's repository to its own host, and downloads missing
  archives. Under "Ask me" Claude Code asks before
  each check. Where nobody can answer, the check stays offline and says so. A person who types the command has asked already, so on the command line only
  "Never" keeps it offline. See [Verifying a run](verify.md).
- **Start the container system.** Under "Ask me" Claude Code asks when a run finds it stopped. Where nobody can answer, the run is refused. The Linux
  kernel is always a question of its own. The app's Start button works under every choice: the click is a person's word. See [Apple's container system](container-system.md).

A choice is saved with the rest of the policy. One that allows more than the file does is listed and confirmed first.

## Open sessions of 0.2.0

Version 0.2.0 refuses every run under a policy that has `verifyNetwork`, that says `"containerService": "never"`, or that gives no
`queue.maxConcurrent`. When a save makes the policy one of these and sessions of 0.2.0 are open, the question of that save says how many. Their runs are
refused until they are opened again; nothing runs with less than was asked.
