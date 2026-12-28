#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Build what the Swift package in crates/ffi/swift is made of, into its generated/ directory: the core and the command
# line as a static library for Apple silicon in an XCFramework, and the Swift source UniFFI writes for it.
# Needs Xcode and the Rust target aarch64-apple-darwin.
#
#   scripts/build-xcframework.sh
set -eu

# UniFFI's generator reads crates/ffi/uniffi.toml through `cargo metadata`, which looks in the working directory.
cd "$(dirname "$0")/.."
OUT=crates/ffi/swift/generated
LIB=libexplosive_sandbox_ffi.a

# Set, it also reaches the proc macros, which rustc then cannot load. Rust's own floor for the target is
# older than the macOS 26 of the Swift package.
unset MACOSX_DEPLOYMENT_TARGET

# A panic names the file it is in. The app is not to say where it was built, so the folders of this machine go by names of their own.
sep=$(printf '\037')
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo${sep}--remap-path-prefix=$(rustc --print sysroot)=/rust${sep}--remap-path-prefix=$PWD=/source" \
  cargo build --release --locked -p explosive-sandbox-ffi --lib --target-dir target \
  --target aarch64-apple-darwin

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# The generator is a debug build: it runs once and is never shipped.
cargo run --locked -p explosive-sandbox-ffi --features bindgen --target-dir target --bin uniffi-bindgen -- \
  generate "target/aarch64-apple-darwin/release/$LIB" --language swift --out-dir "$work"

mkdir "$work/headers"
mv "$work/ExplosiveSandboxCoreFFI.h" "$work/headers/"
# The one name under which a compiler finds a module map by itself.
mv "$work/ExplosiveSandboxCoreFFI.modulemap" "$work/headers/module.modulemap"
cp crates/ffi/include/ExplosiveSandboxCommand.h "$work/headers/"
printf '\nmodule ExplosiveSandboxCommand {\n  header "ExplosiveSandboxCommand.h"\n  export *\n}\n' >> "$work/headers/module.modulemap"

rm -rf "$OUT"
mkdir -p "$OUT/ExplosiveSandboxCore"
mv "$work/ExplosiveSandboxCore.swift" "$OUT/ExplosiveSandboxCore/"
xcodebuild -create-xcframework -library "target/aarch64-apple-darwin/release/$LIB" -headers "$work/headers" \
  -output "$OUT/ExplosiveSandboxCoreFFI.xcframework"
