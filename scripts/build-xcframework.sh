#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Build what the Swift package in crates/ffi/swift is made of, into its generated/ directory: the core as a
# static library for Apple silicon and Intel in one XCFramework, and the Swift source UniFFI writes for it.
# Needs Xcode and both Rust targets: rustup target add aarch64-apple-darwin x86_64-apple-darwin
#
#   scripts/build-xcframework.sh
set -eu

# UniFFI's generator reads crates/ffi/uniffi.toml through `cargo metadata`, which looks in the working directory.
cd "$(dirname "$0")/.."
OUT=crates/ffi/swift/generated
LIB=libexplosive_sandbox_ffi.a

# Set, it also reaches the proc macros, which rustc then cannot load. Rust's own floor for both targets is
# older than the macOS 13 of the Swift package.
unset MACOSX_DEPLOYMENT_TARGET

cargo build --release --locked -p explosive-sandbox-ffi --lib --target-dir target \
  --target aarch64-apple-darwin --target x86_64-apple-darwin

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# The generator is a debug build: it runs once and is never shipped.
cargo run --locked -p explosive-sandbox-ffi --features bindgen --target-dir target --bin uniffi-bindgen -- \
  generate "target/aarch64-apple-darwin/release/$LIB" --language swift --out-dir "$work"

mkdir "$work/headers"
mv "$work/ExplosiveSandboxCoreFFI.h" "$work/headers/"
# The one name under which a compiler finds a module map by itself.
mv "$work/ExplosiveSandboxCoreFFI.modulemap" "$work/headers/module.modulemap"
lipo -create "target/aarch64-apple-darwin/release/$LIB" "target/x86_64-apple-darwin/release/$LIB" \
  -output "$work/$LIB"

rm -rf "$OUT"
mkdir -p "$OUT/ExplosiveSandboxCore"
mv "$work/ExplosiveSandboxCore.swift" "$OUT/ExplosiveSandboxCore/"
xcodebuild -create-xcframework -library "$work/$LIB" -headers "$work/headers" \
  -output "$OUT/ExplosiveSandboxCoreFFI.xcframework"
