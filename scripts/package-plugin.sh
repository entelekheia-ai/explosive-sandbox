#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Lay out the release tarball's tree: manifest, commands, the release binary and the unsigned launchers.
# The release workflow runs the same script, then signs bin/explosive-sandbox with Developer ID. In the
# repository bin/explosive-sandbox is the shim that downloads this tree; here it is the real binary.
#
#   scripts/package-plugin.sh [out-dir]       # default: dist/plugin
#
# Set SKIP_CARGO_BUILD=1 to reuse an existing target/release/explosive-sandbox.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-$ROOT/dist/plugin}

if [ -z "${SKIP_CARGO_BUILD:-}" ]; then
  (cd "$ROOT" && cargo build --release --locked)
fi

rm -rf "$OUT"
mkdir -p "$OUT/.claude-plugin" "$OUT/commands" "$OUT/hooks" "$OUT/bin"
cp "$ROOT/.claude-plugin/plugin.json" "$OUT/.claude-plugin/plugin.json"
cp "$ROOT/commands/"*.md "$OUT/commands/"
# Every module but the tests: one that is imported and left out would keep the whole hooks module from loading.
cp "$ROOT/hooks/hooks.json" "$OUT/hooks/"
find "$ROOT/hooks" -maxdepth 1 \( -name '*.ts' -o -name '*.tsx' \) ! -name '*.test.*' -exec cp {} "$OUT/hooks/" \;
cp "$ROOT/LICENSE" "$ROOT/README.md" "$OUT/"
# The images the README shows, at the relative paths it names; the icon's sources stay out.
mkdir -p "$OUT/assets/icon"
cp "$ROOT/assets/icon/readme-light.png" "$ROOT/assets/icon/readme-dark.png" "$OUT/assets/icon/"
cp "$ROOT/target/release/explosive-sandbox" "$OUT/bin/explosive-sandbox"
"$ROOT/scripts/build-launchers.sh" "$OUT/bin/launchers"
# The Info.plist scratch files are build inputs, already embedded in each launcher.
rm -f "$OUT"/bin/launchers/*.Info.plist
echo "plugin tree: $OUT"
