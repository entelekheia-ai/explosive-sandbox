#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Runs the acceptance table on this Mac through the built binary, one row per line of output:
#   <row> <backend> verdict=<v> memory=<strength> peakMiB=<n> wallMs=<n> pressure=<worst level seen>
# Usage: scripts/acceptance.sh <binary> <fixture project dir> <scratch dir>
# The fixture project holds tiny.dylib and sample.tiny (a tree-sitter grammar built on
# the host). The scratch dir receives a data directory, set up with `setup`, and the spec files.
# Needs Apple `container` with `alpine`, `tree-sitter` under /opt/homebrew, and a C compiler.
set -eu

BIN=$1
PROJ=$(cd "$2" && pwd -P)
OUT=$(mkdir -p "$3" && cd "$3" && pwd -P)
export EXPLOSIVE_SANDBOX_DATA="$OUT/data"
HERE=$(cd "$(dirname "$0")" && pwd -P)

sh "$HERE/build-launchers.sh" "$OUT/launchers" >/dev/null
"$BIN" setup --launchers "$OUT/launchers" >/dev/null

cat >"$OUT/policy.json" <<EOF
{
  "memoryMiB": { "default": 512, "max": 1024 },
  "timeoutMs": { "default": 30000, "max": 120000 },
  "outputBytes": { "default": 65536, "max": 1048576 },
  "pids": { "default": 256, "max": 1024 },
  "cpus": { "default": 2, "max": 4 },
  "backends": { "default": "apple-container", "allowed": ["apple-container", "macos-native"] },
  "networks": ["offline"],
  "images": { "default": "alpine", "allowed": ["alpine"] },
  "projectPaths": ["$PROJ"],
  "nativePaths": ["$PROJ"],
  "masks": [],
  "queue": { "memoryBudgetMiB": 4096, "maxConcurrent": 1 }
}
EOF

# The worst memory-pressure level seen while a command runs: normal < warn < critical.
pressure_during() {
  log="$OUT/pressure.$$"
  : >"$log"
  ( while :; do memory_pressure -Q 2>/dev/null | head -1 >>"$log"; sleep 0.5; done ) &
  sampler=$!
  "$@"
  kill "$sampler" 2>/dev/null || true
  wait "$sampler" 2>/dev/null || true
  if grep -qi critical "$log"; then echo critical
  elif grep -qi warn "$log"; then echo warn
  else echo normal; fi
}

row() {
  name=$1 backend=$2 spec=$3
  printf '%s\n' "$spec" >"$OUT/$name-$backend.json"
  start=$(perl -MTime::HiRes=time -e 'printf "%d", time*1000')
  level=$(pressure_during sh -c "\"$BIN\" run --policy \"$OUT/policy.json\" --spec \"$OUT/$name-$backend.json\" >\"$OUT/$name-$backend.verdict\"")
  end=$(perl -MTime::HiRes=time -e 'printf "%d", time*1000')
  v=$(sed -n 's/.*"verdict": *"\([a-z_]*\)".*/\1/p' "$OUT/$name-$backend.verdict" | head -1)
  m=$(tr -d '\n ' <"$OUT/$name-$backend.verdict" | sed -n 's/.*"enforced":{"memory":"\([a-z-]*\)".*/\1/p')
  p=$(tr -d '\n ' <"$OUT/$name-$backend.verdict" | sed -n 's/.*"peakMiB":\([0-9]*\).*/\1/p')
  k=$(tr -d '\n ' <"$OUT/$name-$backend.verdict" | sed -n 's/.*"refusal":{"key":"\([A-Za-z.]*\)".*/\1/p')
  echo "$name $backend verdict=${v:-?} memory=${m:--} peakMiB=${p:--} wallMs=$((end - start)) pressure=$level${k:+ refusedKey=$k}"
}

BOMB='awk "BEGIN{s=\"x\"; while(1){ s=s s; system(\"sleep 0.2\") } }"'
# The memory bomb runs only where the ceiling is hard (repo guardrail): macos-native's is soft.
row memory-bomb apple-container "{\"argv\":[\"sh\",\"-c\",$(printf '%s' "$BOMB" | perl -MJSON::PP -e 'print JSON::PP->new->allow_nonref->encode(scalar <STDIN>)')],\"backend\":\"apple-container\",\"project\":\"$PROJ\",\"limits\":{\"memoryMiB\":512,\"timeoutMs\":60000}}"
for b in apple-container macos-native; do
  row infinite-loop "$b" "{\"argv\":[\"sh\",\"-c\",\"while :; do :; done\"],\"backend\":\"$b\",\"project\":\"$PROJ\",\"limits\":{\"timeoutMs\":3000}}"
  row offline-curl "$b" "{\"argv\":[\"sh\",\"-c\",\"(curl -sS -m 5 http://1.1.1.1 || wget -q -T 5 -O- http://1.1.1.1) >/dev/null 2>&1\"],\"backend\":\"$b\",\"project\":\"$PROJ\",\"limits\":{\"timeoutMs\":20000}}"
done
row fork-bomb apple-container "{\"argv\":[\"sh\",\"-c\",\"f(){ f|f& }; f; sleep 5\"],\"backend\":\"apple-container\",\"project\":\"$PROJ\",\"limits\":{\"pids\":64,\"timeoutMs\":20000}}"
# Refused before it runs: macos-native cannot enforce a process limit, so a spec asking one is refused.
row fork-bomb macos-native "{\"argv\":[\"sh\",\"-c\",\"f(){ f|f& }; f\"],\"backend\":\"macos-native\",\"project\":\"$PROJ\",\"limits\":{\"pids\":64,\"timeoutMs\":5000}}"
before=$(cd "$PROJ" && find . -type f -exec shasum {} + | sort | shasum)
# `tree-sitter fuzz` always recompiles the parser, and xcrun refuses to run inside App Sandbox, so the
# row proves its property — a macOS binary loading a .dylib grammar from the clone — with `parse`.
row tree-sitter-dylib macos-native "{\"argv\":[\"/opt/homebrew/bin/tree-sitter\",\"parse\",\"--lib-path\",\"./tiny.dylib\",\"--lang-name\",\"tiny\",\"sample.tiny\"],\"backend\":\"macos-native\",\"project\":\"$PROJ\",\"limits\":{\"timeoutMs\":60000}}"
after=$(cd "$PROJ" && find . -type f -exec shasum {} + | sort | shasum)
[ "$before" = "$after" ] && echo "original-untouched yes" || echo "original-untouched NO"
