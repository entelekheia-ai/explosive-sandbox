// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

@MainActor final class StopModelTests: XCTestCase {
  func testItIsAskedOnceAndDoneOnce() async {
    let stopped = Locked<[String]>([])
    let gate = DispatchSemaphore(value: 0)
    let model = StopModel { name in
      stopped.with { $0.append(name) }
      gate.wait()
      return nil
    }
    await model.confirm(runName)
    XCTAssertEqual(stopped.now, [], "nobody was asked")
    model.ask(runName)
    XCTAssertEqual(model.states, [runName: .asked])
    model.cancel(runName)
    await model.confirm(runName)
    XCTAssertEqual(stopped.now, [])
    model.ask(runName)
    let first = Task { await model.confirm(runName) }
    await within(2, for: "the command") { stopped.now.count == 1 }
    // A second click, another question and a status without it change nothing while it works.
    await model.confirm(runName)
    model.ask(runName)
    model.cancel(runName)
    model.saw(emptyStatus())
    XCTAssertEqual(model.states, [runName: .stopping])
    gate.signal()
    await first.value
    XCTAssertEqual(model.states, [:])
    XCTAssertEqual(stopped.now, [runName])
  }

  func testARefusalStandsWhileTheRunLives() async {
    let model = StopModel { _ in "it is of an older version" }
    model.ask(runName)
    await model.confirm(runName)
    XCTAssertEqual(model.states, [runName: .refused("it is of an older version")])
    model.saw(emptyStatus(waiters: [entry()]))
    XCTAssertEqual(model.states.count, 1)
    model.saw(emptyStatus())
    XCTAssertEqual(model.states, [:])
  }

  /// Class: a text of another process that becomes an argument.
  func testOnlyANameOfARunIsPassed() async throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
    try FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(atPath: root) }
    func command(_ script: String) -> String {
      let path = "\(root)/\(UUID().uuidString)"
      FileManager.default.createFile(
        atPath: path, contents: Data("#!/bin/sh\necho \"$*\" >> '\(root)/log'\n\(script)\n".utf8),
        attributes: [.posixPermissions: 0o755])
      return path
    }
    let works = command(#"echo '{"ok":true,"run":"x"}'"#)
    let model = StopModel { StopModel.stop($0, works, dataDir: "/x y") }
    for name in ["", "--help", "r1", "../\(runName)", "\(runName)\n", "\(runName) -x"] {
      model.ask(name)
      XCTAssertEqual(model.states, [:], name)
      XCTAssertNotNil(StopModel.stop(name, works, dataDir: "/x"))
    }
    XCTAssertFalse(FileManager.default.fileExists(atPath: "\(root)/log"))
    XCTAssertNil(StopModel.stop(runName, works, dataDir: "/x y"))
    XCTAssertEqual(try String(contentsOfFile: "\(root)/log", encoding: .utf8), "--data /x y stop \(runName)\n")
    let refused = command(#"echo '{"ok":false,"refusal":{"key":null,"reason":"it did not stop within 30 s"}}'; exit 2"#)
    XCTAssertEqual(StopModel.stop(runName, refused, dataDir: "/x"), "it did not stop within 30 s")
    for script in ["", "exit 1", "echo no", "exec sleep 5", #"echo '{"ok":true}'; exit 1"#] {
      XCTAssertNotNil(StopModel.stop(runName, command(script), dataDir: "/x", within: 0.5), script)
    }
  }

  /// Over the binary: what no longer lives is refused in its words.
  func testTheRealCommandAnswers() throws {
    let data = try DataDirectory()
    let binary = try data.binary(["--version"])
    let program = try XCTUnwrap(binary.executableURL?.path)
    let refusal = StopModel.stop(runName, program, dataDir: data.path)
    XCTAssertTrue(refusal?.contains("no run named") == true, refusal ?? "")
  }
}

final class UseTests: XCTestCase {
  private func holder(_ backend: String?, host: UInt64?, id: String? = "ref:folder:x") -> Entry {
    var holder = entry(id: id, backend: backend)
    holder.usage = host.map { Usage(memoryMib: nil, hostMib: $0, at: "2026-12-10T14:03:12Z") }
    return holder
  }

  func testWhatIsUsedIsTheMacsAndWhatIsNotKnownIsSaid() {
    XCTAssertEqual(Shown.inUse([holder("a", host: 400), holder("b", host: 110)]), "510 MiB in use")
    XCTAssertEqual(Shown.inUse([holder("a", host: 1331), holder("b", host: nil)]), "at least 1.2 GiB in use")
    XCTAssertEqual(Shown.inUse([holder("a", host: nil)]), "use not measured yet")
    XCTAssertFalse(Shown.inUse([holder("a", host: .max), holder("b", host: .max)]).isEmpty)
  }

  func testWhatIsReservedIsWhatTheQueueCompares() {
    var status = emptyStatus(holders: [
      holder("apple-container", host: nil), holder("macos-native", host: nil), holder(nil, host: nil),
      holder(nil, host: nil, id: nil),
    ])
    status.budget.heldMib = 1000
    XCTAssertEqual(Shown.reserved(status), 1256)
    status.budget.heldMib = .max
    XCTAssertEqual(Shown.reserved(status), .max)
  }

  func testTheMacIsSaidInWords() {
    XCTAssertEqual(
      Shown.mac(.init(memoryMib: 24_576, availableMib: 1, pressure: .normal, roomFor: 2)),
      "24 GiB · memory pressure normal · room for 2 more")
    XCTAssertTrue(
      Shown.mac(.init(memoryMib: 24_576, availableMib: 1, pressure: .warning, roomFor: 0)).hasSuffix(
        "high · no room for another run now"))
    XCTAssertTrue(Shown.mac(nil).contains("one at a time"))
    var waiting = entry()
    XCTAssertEqual(Shown.waitsFor(waiting), "")
    for what in [WaitsFor.slot, .budget, .memory, .pressure, .native] {
      waiting.waitsFor = what
      XCTAssertTrue(Shown.waitsFor(waiting).hasPrefix("for "))
    }
  }
}
