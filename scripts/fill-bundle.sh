#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Put into the app what Xcode does not: the link that makes its executable the command line, and the native launchers. Xcode runs it
# before it signs the app, whose signature covers both. The launchers are signed here because a bundle holds no unsigned code; `setup`
# signs the copy it uses with the entitlements of its data directory.
#
#   scripts/fill-bundle.sh <the app's Contents>
set -eu

CONTENTS=$1
ROOT=$(cd "$(dirname "$0")/.." && pwd)
IDENTITY=${EXPANDED_CODE_SIGN_IDENTITY:--}

ln -sf "Explosive Sandbox" "$CONTENTS/MacOS/explosive-sandbox"

launchers=$CONTENTS/Helpers/launchers
"$ROOT/scripts/build-launchers.sh" "$launchers"
rm -f "$launchers"/*.Info.plist
for launcher in "$launchers"/*; do
  codesign --force --options runtime --sign "${IDENTITY:--}" "$launcher"
done
