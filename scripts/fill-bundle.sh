#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Put into the app what Xcode does not: the link that makes its executable the command line, the native launchers, and the Claude Code
# plugin in its marketplace. Xcode runs it before it signs the app, whose signature covers all three. The launchers are signed here, with what the command itself says that each may do: for the usual
# data directory they run from the bundle, and `setup` signs copies for another.
#
#   scripts/fill-bundle.sh <the app's Contents>
set -eu

CONTENTS=$1
ROOT=$(cd "$(dirname "$0")/.." && pwd)
IDENTITY=${EXPANDED_CODE_SIGN_IDENTITY:--}

ln -sf "Explosive Sandbox" "$CONTENTS/MacOS/explosive-sandbox"

# Xcode links them with no signature and signs them after this script, and a Mac runs no code without one.
for program in "$CONTENTS/MacOS/"*; do
  [ -L "$program" ] || codesign --force --sign - "$program"
done

launchers=$CONTENTS/Helpers/launchers
"$ROOT/scripts/build-launchers.sh" "$launchers"
rm -f "$launchers"/*.Info.plist
entitlements=$(mktemp)
trap 'rm -f "$entitlements"' EXIT
for launcher in "$launchers"/*; do
  name=$(basename "$launcher")
  "$CONTENTS/MacOS/explosive-sandbox" launcher-entitlements "$name" > "$entitlements"
  codesign --force --options runtime ${TIMESTAMP:+--timestamp} --sign "${IDENTITY:--}" --identifier "local.explosive-sandbox.$name" \
    --entitlements "$entitlements" "$launcher"
done

# What is linked in, and under which licence.
mkdir -p "$CONTENTS/Resources"
PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH" /usr/bin/python3 "$ROOT/scripts/notices.py" > "$CONTENTS/Resources/Licenses.txt"

# All but the tests, which a session would load with the rest of the folder.
plugin=$CONTENTS/Resources/marketplace
rm -rf "$plugin"
cp -R "$ROOT/apps/macos/marketplace" "$plugin"
find "$plugin" -name '*.test.*' -delete
find "$plugin" -name .DS_Store -delete
