// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

@MainActor final class OrchardTests: XCTestCase {
  private let vm = "es-" + runName
  private var held: Entry { entry(backend: "apple-container", containerName: vm, startedAt: "2026-12-10T14:03:12Z") }

  /// Class: a program started to draw a view. Only a click asks `container`.
  func testItIsOfferedOnlyWhenAllHoldAndAsksNoProgram() {
    let vm = vm
    let asked = Locked(0)
    let running: @Sendable () -> Set<String>? = {
      asked.with { $0 += 1 }
      return [vm]
    }
    XCTAssertEqual(Orchard(hasApplication: { true }, running: running).offered(among: [held]), [runName])
    let start = "2026-12-10T14:03:12Z"
    let others = [
      entry(backend: "macos-native", containerName: vm, startedAt: start),
      entry(backend: "apple-container", startedAt: start),
      // It is prepared, and has no container yet.
      entry(backend: "apple-container", containerName: vm),
      entry(localName: "x/../stop?a", backend: "apple-container", containerName: "es-x/../stop?a", startedAt: start),
    ]
    XCTAssertEqual(Orchard(hasApplication: { true }, running: running).offered(among: others), [])
    XCTAssertEqual(Orchard(hasApplication: { false }, running: running).offered(among: [held]), [])
    XCTAssertEqual(asked.now, 0)
  }

  func testTheClickAsks() async {
    let running = Locked<Set<String>?>([vm])
    let orchard = Orchard(hasApplication: { true }, running: { running.now })
    let there = await orchard.answer(for: held)
    XCTAssertEqual(there, .address(URL(string: "orchard://container/\(vm)")!))
    running.with { $0 = [] }
    let gone = await orchard.answer(for: held)
    XCTAssertEqual(gone, .gone)
    running.with { $0 = nil }
    let unknown = await orchard.answer(for: held)
    XCTAssertEqual(unknown, .unavailable)
  }
}

final class ContainerProgramTests: XCTestCase {
  func testItIsTheOneTheCoreGivesWhateverThePathSays() throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
    try FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
    let path = String(cString: getenv("PATH"))
    defer {
      setenv("PATH", path, 1)
      try? FileManager.default.removeItem(atPath: root)
    }
    FileManager.default.createFile(
      atPath: "\(root)/container", contents: Data("#!/bin/sh\n".utf8), attributes: [.posixPermissions: 0o755])
    setenv("PATH", "\(root):\(path)", 1)
    XCTAssertEqual(ContainerProgram.installed(), try? containerProgram())
    XCTAssertNotEqual(ContainerProgram.installed(), "\(root)/container")
  }

  private func shell(_ script: String, within seconds: TimeInterval = 5, atMost: Int = 1 << 20) -> String? {
    ContainerProgram.output(of: "/bin/sh", ["-c", script], within: seconds, atMost: atMost)
      .map { String(decoding: $0, as: UTF8.self) }
  }

  func testItsOutputIsBoundedInTimeAndSize() {
    XCTAssertEqual(shell("printf 'a\\nb\\n'"), "a\nb\n")
    XCTAssertEqual(shell("head -c 300000 /dev/zero")?.utf8.count, 300_000)
    XCTAssertNil(shell("echo a; exit 1"))
    XCTAssertNil(shell("head -c 300000 /dev/zero", atMost: 100_000))
    XCTAssertNil(ContainerProgram.output(of: "/nonexistent", [], within: 1))
    // The second one ends, and leaves a process that keeps its output open.
    for script in ["trap '' TERM; echo a; while :; do sleep 0.1; done", "sleep 4 & echo a"] {
      let start = Date()
      XCTAssertNil(shell(script, within: 0.5), script)
      XCTAssertLessThan(Date().timeIntervalSince(start), 2, script)
    }
  }
}
