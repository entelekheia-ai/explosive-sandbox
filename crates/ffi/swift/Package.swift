// swift-tools-version:5.9
// SPDX-License-Identifier: Apache-2.0
import PackageDescription

// `generated/` is written by scripts/build-xcframework.sh; without it the package does not resolve.
let package = Package(
  name: "ExplosiveSandboxCore",
  platforms: [.macOS("26.0")],
  products: [
    .library(name: "ExplosiveSandboxCore", targets: ["ExplosiveSandboxCore"])
  ],
  targets: [
    .binaryTarget(
      name: "ExplosiveSandboxCoreFFI",
      path: "generated/ExplosiveSandboxCoreFFI.xcframework"
    ),
    .target(
      name: "ExplosiveSandboxCore",
      dependencies: ["ExplosiveSandboxCoreFFI"],
      path: "generated/ExplosiveSandboxCore"
    ),
    .testTarget(
      name: "ExplosiveSandboxCoreTests",
      dependencies: ["ExplosiveSandboxCore"]
    ),
  ]
)
