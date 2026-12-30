#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# The proof before a tag: native runs through an app signed with a Developer ID, which tests signed ad hoc cannot stand in for.
#
#   scripts/prove-signed-app.sh "/Applications/Explosive Sandbox.app"
#
# Run it from a terminal and once more from Claude Code, since macOS can treat the two otherwise. It uses the usual data directory, the one the app's
# launchers serve, so its runs show in the history; it has a policy of its own and changes no setting. It fails, and says for what, when a run is not `ok`, when one is as slow as
# a run that waits for a window of macOS, when something that a run left reaches the next, or when the app's seal is broken. Look at the screen
# meanwhile: no window may appear.
set -eu

APP=${1:?the path of the app}
BIN=$APP/Contents/MacOS/explosive-sandbox
RUNS=10
SLOW_S=5

fail() {
  echo "NOT PROVED: $*" >&2
  exit 1
}

unset EXPLOSIVE_SANDBOX_DATA
codesign --verify --deep --strict "$APP" || fail "the app's signature is not valid"
team=$(codesign -dv "$APP" 2>&1 | sed -n 's/^TeamIdentifier=//p')
case $team in
'' | 'not set') fail "the app is signed ad hoc, which proves nothing of a release" ;;
esac
for name in offline net-client net-server; do
  codesign -dv "$APP/Contents/Helpers/launchers/$name" 2>&1 | grep -qx "Identifier=local.explosive-sandbox.$team.$name" ||
    fail "the $name launcher has not the identifier of its signer"
done

T=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "$T"' EXIT
mkdir "$T/project"
echo hello >"$T/project/file"
cat >"$T/policy.json" <<EOF
{
  "memoryMiB": { "default": 256, "max": 512 },
  "timeoutMs": { "default": 30000, "max": 60000 },
  "outputBytes": { "default": 65536, "max": 1048576 },
  "pids": { "default": 256, "max": 1024 },
  "cpus": { "default": 1, "max": 2 },
  "backends": { "default": "macos-native", "allowed": ["macos-native"] },
  "networks": ["offline"],
  "images": { "default": "alpine", "allowed": ["alpine"] },
  "projectPaths": ["$T/project"],
  "nativePaths": ["$T/project"],
  "masks": [],
  "queue": { "memoryBudgetMiB": 1024, "maxConcurrent": 1 }
}
EOF

# native <what it is for> <shell script>: runs it, checks that it is `ok` and quick, and leaves what it printed in $said.
native() {
  # The scripts below have neither a quote nor a backslash.
  printf '{"backend":"macos-native","project":"%s","argv":["/bin/sh","-c","%s"]}' "$T/project" "$2" >"$T/spec.json"
  since=$(date +%s)
  "$BIN" run --policy "$T/policy.json" --spec "$T/spec.json" --description "$1" >"$T/verdict.json" || fail "$1: the command failed"
  took=$(($(date +%s) - since))
  verdict=$(plutil -extract verdict raw -o - "$T/verdict.json") || fail "$1: no verdict"
  [ "$verdict" = ok ] || fail "$1: $(cat "$T/verdict.json")"
  [ "$took" -lt "$SLOW_S" ] || fail "$1: it took $took s. Did macOS ask something?"
  said=$(plutil -extract stdout raw -o - "$T/verdict.json")
}

i=1
while [ "$i" -le "$RUNS" ]; do
  native "Proof of the signed app, $i of $RUNS" "echo alive"
  [ "$said" = alive ] || fail "run $i printed: $said"
  i=$((i + 1))
done
echo "$RUNS runs in a row: ok"

# shellcheck disable=SC2016
places='$(getconf DARWIN_USER_TEMP_DIR) $(getconf DARWIN_USER_CACHE_DIR) $(getconf DARWIN_USER_DIR)'
native "Proof of the signed app: leaves a mark" "for d in $places; do echo mark > \$d/left || exit 1; cat \$d/left; done"
[ "$(echo "$said" | grep -c mark)" = 3 ] || fail "the marks were not written: $said"
native "Proof of the signed app: finds no mark" "for d in $places; do cat \$d/left; done 2>/dev/null; true"
[ -z "$said" ] || fail "what a run left reached the next: $said"
echo "nothing of a run reached the next: ok"

codesign --verify --deep --strict "$APP" || fail "the runs broke the app's seal"
echo "PROVED: $("$BIN" --version), team $team"
