// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

@MainActor final class OrchardTests: XCTestCase {
  private let vm = "es-" + runName
  private var held: Entry { entry(backend: "apple-container", containerName: vm) }

  func testItIsOfferedOnlyWhenAllHold() async {
    let vm = vm
    let here = Orchard(hasApplication: { true }, running: { [vm, "es-other"] })
    let offered = await here.offered(among: [held])
    XCTAssertEqual(offered, [runName])

    let native = entry(backend: "macos-native", containerName: vm)
    let unnamed = entry(backend: "apple-container")
    let hostile = entry(localName: "x/../stop?a", backend: "apple-container", containerName: "es-x/../stop?a")
    let refused = await Orchard(hasApplication: { true }, running: { [vm, "es-x/../stop?a"] })
      .offered(among: [native, unnamed, hostile])
    XCTAssertEqual(refused, [])
    for orchard in [
      Orchard(hasApplication: { false }, running: { [vm] }),
      Orchard(hasApplication: { true }, running: { ["es-r1", vm + "x"] }),
      Orchard(hasApplication: { true }, running: { nil }),
    ] {
      let none = await orchard.offered(among: [held])
      XCTAssertEqual(none, [])
    }
  }

  func testTheClickAsksAgain() async {
    let running = Locked<Set<String>?>([vm])
    let orchard = Orchard(hasApplication: { true }, running: { running.now })
    _ = await orchard.offered(among: [held])
    let there = await orchard.answer(for: held)
    XCTAssertEqual(there, .address(URL(string: "orchard://container/\(vm)")!))
    running.with { $0 = [] }
    let gone = await orchard.answer(for: held)
    XCTAssertEqual(gone, .gone)
    running.with { $0 = nil }
    let unknown = await orchard.answer(for: held)
    XCTAssertEqual(unknown, .unavailable)
  }

  /// A program that does not answer holds one thread, whoever asks and how often.
  func testAskingOftenRunsTheProgramOnceAtATime() async {
    let calls = Locked(0)
    let gate = DispatchSemaphore(value: 0)
    let vm = vm
    let orchard = Orchard(
      hasApplication: { true },
      running: {
        calls.with { $0 += 1 }
        gate.wait()
        return [vm]
      })
    let held = held
    let asked = (0..<5).map { _ in Task { await orchard.offered(among: [held]) } }
    await within(2, for: "the first call") { calls.now == 1 }
    try? await Task.sleep(nanoseconds: 100_000_000)
    XCTAssertEqual(calls.now, 1)
    for _ in 0..<5 { gate.signal() }
    for task in asked {
      let offered = await task.value
      XCTAssertEqual(offered, [runName])
    }
  }

  func testNothingIsAskedForNoContainer() async {
    let calls = Locked(0)
    let orchard = Orchard(
      hasApplication: { true },
      running: {
        calls.with { $0 += 1 }
        return []
      })
    _ = await orchard.offered(among: [entry(backend: "macos-native")])
    XCTAssertEqual(calls.now, 0)
  }
}

final class ContainerProgramTests: XCTestCase {
  func testItIsLookedForInThePathAndThenInFixedPlaces() throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
    defer { try? FileManager.default.removeItem(atPath: root) }
    for (place, mode) in [("first", 0o644), ("second", 0o755), ("fixed", 0o755)] {
      try FileManager.default.createDirectory(atPath: "\(root)/\(place)", withIntermediateDirectories: true)
      FileManager.default.createFile(
        atPath: "\(root)/\(place)/container", contents: Data(), attributes: [.posixPermissions: mode])
    }
    try FileManager.default.createDirectory(atPath: "\(root)/dir/container", withIntermediateDirectories: true)
    let fixed = ["\(root)/fixed/container"]
    XCTAssertEqual(
      ContainerProgram.find(path: "\(root)/dir:\(root)/first:\(root)/second", fixed: fixed), "\(root)/second/container")
    XCTAssertEqual(ContainerProgram.find(path: "\(root)/none", fixed: fixed), fixed[0])
    XCTAssertEqual(ContainerProgram.find(path: nil, fixed: fixed), fixed[0])
    XCTAssertNil(ContainerProgram.find(path: "\(root)/first", fixed: []))
    // A directory that is not absolute is one of the working directory.
    let here = FileManager.default.currentDirectoryPath
    defer { FileManager.default.changeCurrentDirectoryPath(here) }
    FileManager.default.changeCurrentDirectoryPath(root)
    XCTAssertNil(ContainerProgram.find(path: "second::.", fixed: []))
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
