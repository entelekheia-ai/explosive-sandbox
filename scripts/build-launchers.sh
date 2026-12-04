#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Build the three unsigned App Sandbox launchers, one per network profile, into <out>/<profile>.
# Each embeds its own Info.plist in the __TEXT,__info_plist section: without one, a sandboxed binary
# that is not inside an app bundle dies at start with exit 133 (SIGTRAP). Signing happens later, at
# `explosive-sandbox setup`, because the entitlements carry paths of the machine that runs it.
#
#   scripts/build-launchers.sh [out-dir]      # default: target/launchers
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-$ROOT/target/launchers}
PREFIX=local.explosive-sandbox
CC=${CC:-cc}

mkdir -p "$OUT"
for profile in offline net-client net-server; do
  plist="$OUT/$profile.Info.plist"
  cat > "$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>$PREFIX.$profile</string>
  <key>CFBundleName</key><string>explosive-sandbox-$profile</string>
</dict>
</plist>
EOF
  "$CC" -O2 -Wall -Wextra -Werror -o "$OUT/$profile" "$ROOT/launcher/launcher.c" \
    -Wl,-sectcreate,__TEXT,__info_plist,"$plist"
  echo "built $OUT/$profile ($PREFIX.$profile)"
done
