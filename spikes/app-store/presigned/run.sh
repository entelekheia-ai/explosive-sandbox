#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Which launchers can be signed before they reach the user? Builds, signs ad-hoc and runs four cases.
set -eu
cd "$(dirname "$0")"
ID=local.explosive-sandbox.presigned; O=../build/presigned; A=$O/Host.app/Contents; X=$A/XPCServices/$ID.runner.xpc/Contents
REL="Library/Application Support/explosive-spike-work"; W="$HOME/$REL"; OUT="$HOME/Library/Application Support/explosive-spike-outside"
rm -rf "$O"; mkdir -p "$A/MacOS" "$A/Resources" "$X/MacOS" "$W" "$OUT"
python3 -I ../serve.py 47392 /tmp/explosive-presigned.sock & srv=$!
trap 'kill $srv; rm -rf /tmp/explosive-presigned.sock "$W" "$OUT"' EXIT
plist() { # file id executable type
  printf '<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>%s</string><key>CFBundleName</key><string>%s</string><key>CFBundleExecutable</key><string>%s</string><key>CFBundlePackageType</key><string>%s</string><key>CFBundleVersion</key><string>1</string>%s</dict></plist>' "$2" "$3" "$3" "$4" "${5:-}" > "$1"; }
ent() { # file, then keys
  f=$1; shift; { printf '<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>com.apple.security.app-sandbox</key><true/>'; for k; do printf '%s' "$k"; done; printf '</dict></plist>'; } > "$f"; }
cc -O2 -o "$A/Resources/tool" tool.c; cp try.sh "$A/Resources/"
plist "$O/l.plist" "$ID.launcher" launcher APPL
for n in inherit own; do plist "$O/$n.plist" "$ID.$n" "$n" APPL; cc -O2 -o "$A/MacOS/$n" exec.c -Wl,-sectcreate,__TEXT,__info_plist,"$O/$n.plist"; done
cc -O2 -o "$O/launcher" exec.c -Wl,-sectcreate,__TEXT,__info_plist,"$O/l.plist"
swiftc -O -module-name Host main.swift proto.swift -o "$A/MacOS/Host" & 
mkdir -p "$O/svc"; cp service.swift "$O/svc/main.swift"; swiftc -O -module-name Svc "$O/svc/main.swift" proto.swift -o "$X/MacOS/runner"; wait $!
plist "$A/Info.plist" "$ID" Host APPL
plist "$X/Info.plist" "$ID.runner" runner 'XPC!' '<key>XPCService</key><dict><key>ServiceType</key><string>Application</string></dict>'
ent "$O/home.ent" "<key>com.apple.security.temporary-exception.files.home-relative-path.read-write</key><array><string>/$REL/</string></array>" '<key>com.apple.security.temporary-exception.files.absolute-path.read-only</key><array><string>/opt/homebrew/</string></array>'
ent "$O/host.ent" '<key>com.apple.security.network.client</key><true/>'
ent "$O/inherit.ent" '<key>com.apple.security.inherit</key><true/>'
ent "$O/plain.ent"
s() { codesign -f -s - --entitlements "$1" "$2" 2>/dev/null; }
s "$O/home.ent" "$O/launcher"; codesign -f -s - "$A/Resources/tool" 2>/dev/null
s "$O/inherit.ent" "$A/MacOS/inherit"; s "$O/plain.ent" "$A/MacOS/own"
s "$O/plain.ent" "$A/XPCServices/$ID.runner.xpc"; s "$O/host.ent" "$O/Host.app"
echo "home-relative: launcher signed in advance, no machine path, started from outside any sandbox"
P=$(cd "$A" && pwd)
"$O/launcher" /bin/sh "$P/Resources/try.sh" "$W" 47392 "$HOME/Library/Containers/$ID/Data/Library/Preferences" "$P/Resources/tool" "$OUT" || echo "  exit $?"
cp "$O/launcher" "$O/today"
ent "$O/abs.ent" "<key>com.apple.security.temporary-exception.files.absolute-path.read-write</key><array><string>$W/</string></array>" '<key>com.apple.security.temporary-exception.files.absolute-path.read-only</key><array><string>/opt/homebrew/</string></array>'
s "$O/abs.ent" "$O/today"
echo "today: the same launcher signed on this machine with the absolute path"
"$O/today" /bin/sh "$P/Resources/try.sh" "$W" 47392 "$HOME/Library/Containers/$ID/Data/Library/Preferences" "$P/Resources/tool" "$OUT" || echo "  exit $?"
"$P/MacOS/Host" 47392 "$OUT"
