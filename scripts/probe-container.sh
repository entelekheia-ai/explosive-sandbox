#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Probe the Apple `container` facts the apple-container backend relies on. Each fact prints one line,
#
#   PROBE <id> <PASS|FAIL> <observed>
#
# and the backend's code cites the <id> next to the assumption it rests on. Exit status is the number
# of FAIL lines, so a `container` release that changes one of them shows up as a non-zero run.
#
# Needs: `container` on PATH with its system service started, and the `alpine` image pulled.
# Runs only harmless workloads: the memory bomb is capped by --memory, the process flood by limits.
set -u

IMAGE=${PROBE_IMAGE:-alpine}
fails=0

report() { # id pass|fail observed
  if [ "$2" = pass ]; then echo "PROBE $1 PASS $3"; else echo "PROBE $1 FAIL $3"; fails=$((fails + 1)); fi
}

# `container run` prints progress lines ("[1/6] Fetching image") on its own output; drop them.
crun() { container run --rm "$@" 2>&1 | grep -v '^\['; }

command -v container >/dev/null 2>&1 || { echo "PROBE setup FAIL container not on PATH"; exit 1; }
container system status >/dev/null 2>&1 || { echo "PROBE setup FAIL container system service not running"; exit 1; }
echo "PROBE version INFO $(container --version 2>&1)"

WORK=$(mktemp -d "${TMPDIR:-/tmp}/es-probe.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

# net-none: --network none leaves loopback only, so neither a name nor a bare IP leaves the guest.
out=$(crun --network none "$IMAGE" sh -c 'ls /sys/class/net | tr "\n" " "; wget -q -T 4 -O- http://1.1.1.1 >/dev/null 2>&1 && echo IP-OPEN || echo IP-BLOCKED')
case "$out" in "lo IP-BLOCKED") report net-none pass "interfaces: lo; egress by IP blocked" ;; *) report net-none fail "$out" ;; esac

# mount-dir-only: a bind mount source must be a directory; a file is refused.
touch "$WORK/file"
out=$(crun --network none --mount "type=bind,source=$WORK/file,target=/f,readonly" "$IMAGE" true)
case "$out" in *"is not a directory"*) report mount-dir-only pass "file source refused" ;; *) report mount-dir-only fail "$out" ;; esac

# mount-readonly: a readonly bind mount reads, and refuses both a write and a create.
mkdir -p "$WORK/ro" && echo original > "$WORK/ro/f.txt"
out=$(crun --network none --mount "type=bind,source=$WORK/ro,target=/w,readonly" "$IMAGE" sh -c \
  'cat /w/f.txt; (echo x > /w/f.txt) 2>/dev/null && echo WRITE-OK || echo WRITE-REFUSED; touch /w/new 2>/dev/null && echo CREATE-OK || echo CREATE-REFUSED')
host=$(cat "$WORK/ro/f.txt"); extra=0
for f in "$WORK"/ro/*; do [ "$f" = "$WORK/ro/f.txt" ] || extra=$((extra + 1)); done
if [ "$out" = "original
WRITE-REFUSED
CREATE-REFUSED" ] && [ "$host" = original ] && [ "$extra" -eq 0 ]; then
  report mount-readonly pass "read ok; write and create refused; host file unchanged"
else report mount-readonly fail "$(echo "$out" | tr '\n' ' ')host=$host extra=$extra"; fi

# rootfs-readonly: --read-only refuses writes to the image, --tmpfs gives a writable scratch dir.
out=$(crun --network none --read-only --tmpfs /work "$IMAGE" sh -c \
  'touch /etc/x 2>/dev/null && echo ROOT-WRITE-OK || echo ROOT-REFUSED; echo hi > /work/a && echo TMPFS-OK')
case "$out" in "ROOT-REFUSED
TMPFS-OK") report rootfs-readonly pass "image refused, tmpfs writable" ;; *) report rootfs-readonly fail "$out" ;; esac

# ulimit-types: every type but `as` is accepted; `as` is refused by name.
accepted=""; refused=""
for t in core cpu data fsize memlock nofile nproc rss stack as; do
  if crun --network none --ulimit "$t=64:64" "$IMAGE" true | grep -q 'unsupported ulimit type'; then
    refused="$refused $t"; else accepted="$accepted $t"; fi
done
if [ "$refused" = " as" ]; then report ulimit-types pass "accepted:$accepted; refused:$refused"
else report ulimit-types fail "accepted:$accepted; refused:$refused"; fi

# nproc-root: RLIMIT_NPROC does not bind uid 0, so a root workload outgrows it.
flood='i=0; while [ $i -lt 100 ]; do (sleep 6) 2>/dev/null & i=$((i+1)); done 2>/dev/null; sleep 1; ls -d /proc/[0-9]* | wc -l'
n=$(crun --network none --ulimit nproc=32:32 "$IMAGE" sh -c "$flood" | tail -1 | tr -d ' ')
if [ "${n:-0}" -gt 32 ]; then report nproc-root pass "uid 0 reached $n processes under nproc=32"
else report nproc-root fail "uid 0 held at ${n:-?}"; fi

# nproc-user: the same limit binds a non-root uid; its fork fails with EAGAIN.
out=$(crun --network none --user 1000:1000 --ulimit nproc=32:32 "$IMAGE" sh -c \
  'i=0; while [ $i -lt 100 ]; do (sleep 6) & i=$((i+1)); done; echo ALL-FORKED')
case "$out" in *"can't fork"*) report nproc-user pass "uid 1000 refused a fork under nproc=32" ;; *) report nproc-user fail "$out" ;; esac

# cgroup-root: the guest's root cgroup is v2 and carries --memory as memory.max, plus the
# memory and pids interface files the verdict reads.
out=$(crun --network none --memory 256M "$IMAGE" sh -c \
  'mount | grep -c "type cgroup2"; cat /sys/fs/cgroup/memory.max; for f in memory.peak memory.events pids.max pids.peak; do [ -e /sys/fs/cgroup/$f ] && echo $f; done')
case "$out" in "1
268435456
memory.peak
memory.events
pids.max
pids.peak") report cgroup-root pass "cgroup2; memory.max=268435456 for --memory 256M; peak/events/pids present" ;;
  *) report cgroup-root fail "$(echo "$out" | tr '\n' ' ')" ;; esac

# oom-kill: a memory bomb under --memory dies with 137 and memory.events counts it.
out=$(crun --network none --memory 256M "$IMAGE" sh -c \
  'tail /dev/zero; echo exit=$?; grep oom_kill /sys/fs/cgroup/memory.events | head -1; echo peak=$(cat /sys/fs/cgroup/memory.peak)')
case "$out" in *"exit=137"*"oom_kill 1"*"peak=268435456"*) report oom-kill pass "exit 137; oom_kill 1; peak 268435456" ;;
  *) report oom-kill fail "$(echo "$out" | tr '\n' ' ')" ;; esac

# cgroup-child-pids: a child cgroup with pids.max holds even a root workload. The supervisor shell
# moves itself to a sibling leaf first, since a cgroup with processes cannot delegate controllers.
mkdir -p "$WORK/cg"
cat > "$WORK/cg/run.sh" <<'EOF'
cd /sys/fs/cgroup || exit 1
mkdir supervisor work && echo $$ > supervisor/cgroup.procs || exit 1
echo "+memory +pids" > cgroup.subtree_control || exit 1
echo 32 > work/pids.max
sh -c 'echo $$ > /sys/fs/cgroup/work/cgroup.procs; i=0; while [ $i -lt 100 ]; do (sleep 6) 2>/dev/null & i=$((i+1)); done 2>/dev/null; sleep 1' 2>/dev/null
echo "peak=$(cat work/pids.peak) $(cat work/pids.events)"
EOF
out=$(crun --network none --memory 256M --mount "type=bind,source=$WORK/cg,target=/p,readonly" "$IMAGE" sh /p/run.sh)
case "$out" in "peak=32 max "[1-9]*) report cgroup-child-pids pass "uid 0 held at 32 by pids.max ($out)" ;;
  *) report cgroup-child-pids fail "$out" ;; esac

# vm-memtotal: the guest VM is sized above --memory; the cgroup, not the VM, holds the ceiling.
out=$(crun --network none --memory 256M "$IMAGE" sh -c "awk '/MemTotal/{print int(\$2/1024)}' /proc/meminfo")
echo "PROBE vm-memtotal INFO guest MemTotal ${out} MiB for --memory 256M"

# boot-ms: wall time of `container run --rm <image> true`, five runs, informational.
times=""
for _ in 1 2 3 4 5; do
  s=$(perl -MTime::HiRes=time -e 'printf "%d", time*1000')
  container run --rm --network none "$IMAGE" true >/dev/null 2>&1
  e=$(perl -MTime::HiRes=time -e 'printf "%d", time*1000')
  times="$times $((e - s))"
done
echo "PROBE boot-ms INFO$times"

exit "$fails"
