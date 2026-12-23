#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Build the spike app into build/Spike.app, universal, signed with SIGN_ID (default: ad-hoc).
set -eu
cd "$(dirname "$0")"
rm -rf build && mkdir -p build/gen build/Spike.app/Contents/MacOS
# No MACOSX_DEPLOYMENT_TARGET: set to 13.0 it also reaches the proc macros, which rustc then cannot load.
# Rust's own floor for both targets is older than the app's 13.0.
cargo build --release --lib --manifest-path rust/Cargo.toml \
  --target aarch64-apple-darwin --target x86_64-apple-darwin
lib=rust/target/aarch64-apple-darwin/release/libspike_core
cargo run --release --manifest-path rust/Cargo.toml --bin uniffi-bindgen -- \
  generate "$lib.dylib" --language swift --out-dir build/gen
lipo -create "$lib.a" rust/target/x86_64-apple-darwin/release/libspike_core.a -output build/libspike_core.a
for a in arm64 x86_64; do
  swiftc -O -target "$a-apple-macos13.0" main.swift build/gen/spike_core.swift \
    -Xcc -fmodule-map-file=build/gen/spike_coreFFI.modulemap -I build/gen \
    build/libspike_core.a -o "build/Spike-$a"
done
lipo -create build/Spike-arm64 build/Spike-x86_64 -output build/Spike.app/Contents/MacOS/Spike
sed "s/\$(PRODUCT_BUNDLE_IDENTIFIER)/local.explosive-sandbox.spike/" Info.plist > build/Spike.app/Contents/Info.plist
codesign -f -s "${SIGN_ID:--}" --options runtime --entitlements Spike.entitlements build/Spike.app
codesign -d --entitlements - build/Spike.app
