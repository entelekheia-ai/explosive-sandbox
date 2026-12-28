# Apple's container system

The default backend, `apple-container`, needs Apple's container system running, and it stops at every logout and restart.
Start it once per login session:

```bash
container system start
```

Or let a run do it: set `"containerService": "start"` in `policy.json` (the default is `"refuse"`, and
a stopped system then comes back as `refused`, naming `containerService`). A run then starts a stopped
system with `container system start --disable-kernel-install` and never downloads the kernel: on a
machine without one the run is `refused`, naming `setup`. With `"never"` a stopped system is `refused` too,
and Claude Code does not ask to start it. The app's settings have the three as [a permission](permissions.md). The plugin of version 0.2.0 mirrors the key as its
`container_service` setting (`refuse` or `start`, default `refuse`), passed to the server as
`EXPLOSIVE_SANDBOX_CONTAINER_SERVICE`; the stricter of the two wins, so `start` needs both, and any other
value in the variable is refused naming it.

The first start on an account asks to install a Linux kernel: the download is about 680 MB, of which
about 15 MB stays in `~/Library/Application Support/com.apple.container/kernels/`. Then run
`explosive-sandbox setup --pull` to fetch the `alpine` image and the init image the VMs boot from. Until
the system runs, every run on that backend is `refused`: naming `containerService` when the system is
stopped, and `setup` when the kernel or the image is missing.

## Which `container` is started

`container` is started from where it is installed: `/usr/local/bin/container`, where Apple's installer puts it, else
`/opt/homebrew/bin/container`, where Homebrew does. `PATH` is not consulted. Its signature must be valid; that is checked
before the first use, and again when the file has changed. A run is `refused`, naming `setup`, and `setup` reports a failed
step, when neither place has it or when the signature of the one found is not valid.

Homebrew builds `container` from source, so its signature is valid but not Apple's, and says only that the file is as it
was built. It is used all the same: `setup` prints which file is used and whether Apple signed it, and the
[journal](journal.md) says so of each run. The plugin and the macOS app start `container` by the same rule.

## In Claude Code

When a run is refused with a refusal naming `containerService` — the container system is stopped and
the policy says neither `start` nor `never` — the plugin asks in the session whether to start it. On a yes it starts the system without a kernel and repeats the run. When the
system then has no Linux kernel, that is a question of its own, since it is a download of about 680 MB. With `never`, and in a
session where nobody can answer, such as `claude -p`, the refusal arrives as it is, naming the command.
