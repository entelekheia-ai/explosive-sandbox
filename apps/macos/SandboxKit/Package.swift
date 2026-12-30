// swift-tools-version:5.9
// SPDX-License-Identifier: Apache-2.0
import PackageDescription

// The binding's package is named by its directory, and resolves only after scripts/build-xcframework.sh.
let package = Package(
  name: "SandboxKit",
  platforms: [.macOS("26.0")],
  products: [
    .library(name: "SandboxKit", targets: ["SandboxKit"]),
    .library(name: "SandboxUI", targets: ["SandboxUI"]),
  ],
  dependencies: [
    .package(path: "../../../crates/ffi/swift")
  ],
  targets: [
    .target(
      name: "SandboxKit",
      dependencies: [.product(name: "ExplosiveSandboxCore", package: "swift")],
      swiftSettings: [.enableExperimentalFeature("StrictConcurrency")]
    ),
    // The views, each drawn from the values it is given.
    .target(
      name: "SandboxUI",
      dependencies: ["SandboxKit", .product(name: "ExplosiveSandboxCore", package: "swift")],
      swiftSettings: [.enableExperimentalFeature("StrictConcurrency")]
    ),
    .testTarget(
      name: "SandboxKitTests",
      dependencies: ["SandboxKit"]
    ),
    .testTarget(
      name: "SandboxUITests",
      dependencies: ["SandboxUI", "SandboxKit"]
    ),
  ]
)
