#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Sign one native launcher with the identifier that `src/backend/native/launchers.rs` expects of who signs it: macOS names the launcher's
# container after it, and asks the person when another signer's program claims a container that exists. With a team the identifier has it.
#
#   scripts/sign-launcher.sh <identity, or - for ad hoc> <its entitlements> <launcher> [more arguments of codesign]
set -eu

identity=$1
entitlements=$2
launcher=$3
shift 3
name=$(basename "$launcher")

codesign --force --sign "$identity" --identifier "local.explosive-sandbox.$name" --options runtime \
  --entitlements "$entitlements" --timestamp=none "$launcher"
# Only a signature says the team of its identity.
team=$(codesign -dv "$launcher" 2>&1 | sed -n 's/^TeamIdentifier=//p')
case $team in
'' | 'not set') exit 0 ;;
esac
codesign --force --sign "$identity" --identifier "local.explosive-sandbox.$team.$name" --options runtime \
  --entitlements "$entitlements" "$@" "$launcher"
