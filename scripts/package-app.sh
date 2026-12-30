#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Make the released app, in steps, so that whoever signs can notarise between them. With no identity all is signed ad hoc, which this Mac runs and
# no other does.
#
#   scripts/package-app.sh app   <out>          the two steps below in one
#   scripts/package-app.sh build <out>          build and check <out>/Explosive Sandbox.app, and write what its launchers are entitled to
#   scripts/package-app.sh sign  <out>          sign it; nothing that was built is run, so a key can be near
#   scripts/package-app.sh image <out>          put it in <out>/Explosive-Sandbox-<version>.dmg, signed
#   scripts/package-app.sh feed  <out> <notes>  write <out>/appcast.xml for that image, signed, with the notes of a Markdown file
#
#   SIGN_IDENTITY       the Developer ID Application identity; ad hoc without it
#   SPARKLE_PUBLIC_KEY  for `build`: the public key of the updates. The app looks for none without it
#   SPARKLE_KEY_FILE    for `feed`: the file with the private one
#   SPARKLE_BIN         for `feed`: the folder of Sparkle's tools; the one that `build` fetched without it
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
STEP=${1:?a step: app, build, sign, image or feed}
mkdir -p "${2:?an output folder}"
OUT=$(cd "$2" && pwd)
IDENTITY=${SIGN_IDENTITY:--}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -n 1)
APP="$OUT/Explosive Sandbox.app"
IMAGE="$OUT/Explosive-Sandbox-$VERSION.dmg"
DERIVED="$ROOT/apps/macos/build"
SPARKLE=${SPARKLE_BIN:-$DERIVED/SourcePackages/artifacts/sparkle/Sparkle/bin}
ENTITLEMENTS="$OUT/entitlements"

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

build() {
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
  rm -rf "$APP" "$ENTITLEMENTS"
  ditto "$DERIVED/Build/Products/Release/Explosive Sandbox.app" "$APP"
  # Only an app in App Sandbox needs these.
  rm -rf "$APP/Contents/Frameworks/Sparkle.framework/Versions/B/XPCServices" "$APP/Contents/Frameworks/Sparkle.framework/XPCServices"

  mkdir "$ENTITLEMENTS"
  for launcher in "$APP/Contents/Helpers/launchers/"*; do
    name=$(basename "$launcher")
    "$APP/Contents/MacOS/explosive-sandbox" launcher-entitlements "$name" > "$ENTITLEMENTS/$name"
  done
  if otool -L "$APP/Contents/MacOS/Explosive Sandbox" | grep -q Sparkle; then fail "the command would load Sparkle"; fi
  [ "$(lipo -archs "$APP/Contents/MacOS/Explosive Sandbox")" = arm64 ] || fail "the app is not for Apple silicon alone"
  [ "$("$APP/Contents/MacOS/explosive-sandbox" --version)" = "explosive-sandbox $VERSION" ] || fail "the command is of another version"
  [ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist")" = "$VERSION" ] ||
    fail "the app says another version"
  if grep -rqaF "$HOME/" "$APP"; then fail "a path of this machine is in the app"; fi
  echo "built: $APP"
}

# From the inside out: what is signed covers the signatures of what it holds.
sign_app() {
  [ -d "$APP" ] && [ -d "$ENTITLEMENTS" ] || fail "no app in $OUT: run the step build first"
  framework="$APP/Contents/Frameworks/Sparkle.framework"
  sign --options runtime "$framework/Versions/B/Autoupdate"
  sign --options runtime "$framework/Versions/B/Updater.app"
  sign --options runtime "$framework"
  for launcher in "$APP/Contents/Helpers/launchers/"*; do
    name=$(basename "$launcher")
    sign --options runtime --identifier "local.explosive-sandbox.$name" --entitlements "$ENTITLEMENTS/$name" "$launcher"
  done
  if [ "$IDENTITY" = - ]; then
    # Without a team macOS does not take Sparkle for the app's own. A release has one, and nothing of this.
    adhoc=$(mktemp)
    trap 'rm -f "$adhoc"' EXIT
    echo '<plist version="1.0"><dict><key>com.apple.security.cs.disable-library-validation</key><true/></dict></plist>' > "$adhoc"
    sign --options runtime --entitlements "$adhoc" "$APP"
  else
    sign --options runtime "$APP"
  fi
  codesign --verify --deep --strict "$APP" || fail "the app's signature is not valid"
  echo "app: $APP"
}

case $STEP in
build) build ;;
sign) sign_app ;;
app)
  build
  sign_app
  ;;
image)
  codesign --verify --deep --strict "$APP" || fail "no app in $OUT whose signature is valid: run the step sign first"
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
  rm -f "$OUT/appcast.xml"
  mkdir "$OUT/feed"
  trap 'rm -rf "$OUT/feed"' EXIT
  cp "$IMAGE" "$OUT/feed/"
  cp "${3:?a file with the notes}" "$OUT/feed/Explosive-Sandbox-$VERSION.md"
  "$SPARKLE/generate_appcast" --ed-key-file "$SPARKLE_KEY_FILE" --embed-release-notes --maximum-deltas 0 \
    --download-url-prefix "${DOWNLOAD_PREFIX:-https://github.com/entelekheia-ai/explosive-sandbox/releases/download/v$VERSION/}" \
    -o "$OUT/appcast.xml" "$OUT/feed"
  # With a key that is not the app's it only warns, and leaves the image unsigned: no app would take that update.
  if ! grep -q 'sparkle:edSignature="' "$OUT/appcast.xml"; then
    rm "$OUT/appcast.xml"
    fail "the image is not signed in the feed: the private key is not that of the app's public one"
  fi
  echo "feed: $OUT/appcast.xml"
  ;;
*) fail "no such step: $STEP" ;;
esac
