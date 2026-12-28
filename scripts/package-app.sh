#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Make the released app, in steps, so that whoever signs can notarise between them. With no identity all is signed ad hoc, which this Mac runs and
# no other does.
#
#   scripts/package-app.sh app   <out>          build, sign and check <out>/Explosive Sandbox.app
#   scripts/package-app.sh image <out>          put it in <out>/Explosive-Sandbox-<version>.dmg, signed
#   scripts/package-app.sh feed  <out> <notes>  write <out>/appcast.xml for that image, signed, with the notes of a Markdown file
#
#   SIGN_IDENTITY       the Developer ID Application identity; ad hoc without it
#   SPARKLE_PUBLIC_KEY  for `app`: the public key of the updates. The app looks for none without it
#   SPARKLE_KEY_FILE    for `feed`: the file with the private one
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
STEP=${1:?a step: app, image or feed}
mkdir -p "${2:?an output folder}"
OUT=$(cd "$2" && pwd)
IDENTITY=${SIGN_IDENTITY:--}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -n 1)
APP="$OUT/Explosive Sandbox.app"
IMAGE="$OUT/Explosive-Sandbox-$VERSION.dmg"
DERIVED="$ROOT/apps/macos/build"
SPARKLE="$DERIVED/SourcePackages/artifacts/sparkle/Sparkle/bin"

fail() {
  echo "package-app: $1" >&2
  exit 1
}

# A signature that is not ad hoc carries the time, which notarisation asks for.
sign() {
  if [ "$IDENTITY" = - ]; then
    codesign --force --sign - "$@"
  else
    codesign --force --timestamp --sign "$IDENTITY" "$@"
  fi
}

case $STEP in
app)
  cd "$ROOT"
  # Of the commit and not of today, so that the same commit gives the same app.
  EXPLOSIVE_SANDBOX_BUILT=${EXPLOSIVE_SANDBOX_BUILT:-$(git log -1 --format=%cs)}
  export EXPLOSIVE_SANDBOX_BUILT
  scripts/build-xcframework.sh
  # `netrc`: Sparkle is public, and the keychain would ask the user for their password of github.com.
  xcodebuild -project apps/macos/ExplosiveSandbox.xcodeproj -scheme ExplosiveSandbox -configuration Release \
    -destination 'generic/platform=macOS' -derivedDataPath "$DERIVED" -onlyUsePackageVersionsFromResolvedFile \
    -packageAuthorizationProvider netrc \
    SPARKLE_PUBLIC_KEY="${SPARKLE_PUBLIC_KEY:-}" build
  rm -rf "$APP"
  ditto "$DERIVED/Build/Products/Release/Explosive Sandbox.app" "$APP"

  # From the inside out: what is signed covers the signatures of what it holds.
  framework="$APP/Contents/Frameworks/Sparkle.framework"
  # Only an app in App Sandbox needs these.
  rm -rf "$framework/Versions/B/XPCServices" "$framework/XPCServices"
  sign --options runtime "$framework/Versions/B/Autoupdate"
  sign --options runtime "$framework/Versions/B/Updater.app"
  sign --options runtime "$framework"
  entitlements=$(mktemp)
  trap 'rm -f "$entitlements"' EXIT
  for launcher in "$APP/Contents/Helpers/launchers/"*; do
    name=$(basename "$launcher")
    "$APP/Contents/MacOS/explosive-sandbox" launcher-entitlements "$name" > "$entitlements"
    sign --options runtime --identifier "local.explosive-sandbox.$name" --entitlements "$entitlements" "$launcher"
  done
  if [ "$IDENTITY" = - ]; then
    # Without a team macOS does not take Sparkle for the app's own. A release has one, and nothing of this.
    /usr/libexec/PlistBuddy -c 'Clear dict' -c 'Add :com.apple.security.cs.disable-library-validation bool true' "$entitlements" >/dev/null
    sign --options runtime --entitlements "$entitlements" "$APP"
  else
    sign --options runtime "$APP"
  fi

  codesign --verify --deep --strict "$APP" || fail "the app's signature is not valid"
  if otool -L "$APP/Contents/MacOS/Explosive Sandbox" | grep -q Sparkle; then fail "the command would load Sparkle"; fi
  [ "$(lipo -archs "$APP/Contents/MacOS/Explosive Sandbox")" = arm64 ] || fail "the app is not for Apple silicon alone"
  [ "$("$APP/Contents/MacOS/explosive-sandbox" --version)" = "explosive-sandbox $VERSION" ] || fail "the command is of another version"
  [ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist")" = "$VERSION" ] ||
    fail "the app says another version"
  if grep -rqaF "$HOME/" "$APP"; then fail "a path of this machine is in the app"; fi
  echo "app: $APP"
  ;;
image)
  [ -d "$APP" ] || fail "no app in $OUT: run the step app first"
  staged=$(mktemp -d)
  trap 'rm -rf "$staged"' EXIT
  ditto "$APP" "$staged/Explosive Sandbox.app"
  ln -s /Applications "$staged/Applications"
  rm -f "$IMAGE"
  hdiutil create -quiet -volname "Explosive Sandbox" -srcfolder "$staged" -fs APFS -format ULFO "$IMAGE"
  sign "$IMAGE"
  codesign --verify --strict "$IMAGE"
  echo "image: $IMAGE"
  ;;
feed)
  [ -f "$IMAGE" ] || fail "no image in $OUT: run the step image first"
  : "${SPARKLE_KEY_FILE:?the file with the private key}"
  mkdir "$OUT/feed"
  trap 'rm -rf "$OUT/feed"' EXIT
  cp "$IMAGE" "$OUT/feed/"
  cp "${3:?a file with the notes}" "$OUT/feed/Explosive-Sandbox-$VERSION.md"
  "$SPARKLE/generate_appcast" --ed-key-file "$SPARKLE_KEY_FILE" --embed-release-notes --maximum-deltas 0 \
    --download-url-prefix "${DOWNLOAD_PREFIX:-https://github.com/entelekheia-ai/explosive-sandbox/releases/download/v$VERSION/}" \
    -o "$OUT/appcast.xml" "$OUT/feed"
  echo "feed: $OUT/appcast.xml"
  ;;
*) fail "no such step: $STEP" ;;
esac
