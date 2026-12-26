# Disk ceiling

How `limits.diskMiB` and `limits.disk` bound what a run writes, on each backend.

`limits.diskMiB` bounds what a run may write, and `limits.disk` says how it is enforced:

- `soft` (the default): the host watches the run's directory and ends the run past `diskMiB` with
  `disk_limit`. A fast enough write can outrun the watch.
- `hard`: the run works in a disk image of `diskMiB`, so the kernel refuses a write past its size and the
  verdict reports `enforced.disk: "hard"`. Only `apple-container` offers it.

`macos-native` enforces no disk ceiling (`enforced.disk: "none"`), so it refuses an explicit `disk` or
`diskMiB`, and a `hard` policy floor, rather than running without them.

The policy file's `disk` key is a floor, `soft` by default. A request can only tighten it: `hard` under a
`soft` floor runs hard, and `soft` under a `hard` floor is `refused`, naming `disk`.

A hard run costs more. The project is copied into the image rather than cloned, so the time and the space
grow with its size. It counts against `diskMiB` inside the image, and APFS keeps about 2 MiB of a small
image in reserve, so a very small `diskMiB` leaves little room.
Deleting files in `/work` during a hard run frees no space until the run ends: the share into the VM
keeps them open.
