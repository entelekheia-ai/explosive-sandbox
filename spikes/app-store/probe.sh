#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Run the experiments in the sandboxed app and, as a control, in a copy signed without App Sandbox.
set -eu
cd "$(dirname "$0")"
data="$HOME/Library/Application Support/explosive-sandbox"
sock=/tmp/explosive-spike.sock
python3 -I serve.py 47391 "$sock" & srv=$!
trap 'kill $srv; rm -f "$sock"' EXIT
sleep 1
rm -rf build/Control.app && cp -R build/Spike.app build/Control.app
codesign -f -s - -i local.explosive-sandbox.spike-control build/Control.app 2>/dev/null
for app in Control Spike; do
  echo "== $app"
  "build/$app.app/Contents/MacOS/Spike" probe "$data" 47391 "$sock"
done
