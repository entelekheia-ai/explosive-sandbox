// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

/// A folder with programs that stand in for the command, each of which writes its arguments in `log`, a line for each.
final class StandIn {
  let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
  init() throws { try FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true) }
  deinit { try? FileManager.default.removeItem(atPath: root) }

  func command(_ script: String) -> String {
    let path = "\(root)/\(UUID().uuidString)"
    FileManager.default.createFile(
      atPath: path, contents: Data("#!/bin/sh\nprintf '%s\\n' \"$@\" > '\(root)/log'\n\(script)\n".utf8),
      attributes: [.posixPermissions: 0o755])
    return path
  }

  var log: [String] { ((try? String(contentsOfFile: "\(root)/log", encoding: .utf8)) ?? "").split(separator: "\n").map(String.init) }
}

@MainActor final class VerifyModelTests: XCTestCase {
  private func target() throws -> RunFolder { try XCTUnwrap(RunFolder(ShownRun(endedRun()))) }

  /// Class: every way to a check. One that may ask the network has a person's yes to the notice behind it.
  func testNothingIsAskedOfTheNetworkBeforeTheNoticeWasAnswered() async throws {
    let target = try target()
    let asked = Locked<[Bool]>([])
    let preferences = Preferences()
    func model() -> VerifyModel {
      VerifyModel(preferences: preferences) { _, isOffline, _ in
        asked.with { $0.append(isOffline) }
        return nil
      }
    }
    let first = model()
    await first.answer(target, .registries)
    XCTAssertEqual(asked.now, [], "nothing was asked, so nothing was answered")
    XCTAssertNil(first.choice)
    await first.verify(target, isNever: false)
    XCTAssertEqual(first.states, [target.run: .asked])
    first.cancel(target.run)
    XCTAssertEqual(asked.now, [])
    // Under "never" there is nothing to ask, and with no choice it says offline itself.
    await first.verify(target, isNever: true)
    XCTAssertEqual(asked.now, [true])
    XCTAssertNil(first.choice)
    await first.verify(target, isNever: false)
    await first.answer(target, .offline)
    await first.verify(target, isNever: false)
    XCTAssertEqual(asked.now, [true, true, true])
    // Kept, and changed beside the button.
    let second = model()
    XCTAssertEqual(second.choice, .offline)
    second.choose(.registries)
    await second.verify(target, isNever: false)
    XCTAssertEqual(asked.now.last, false)
    // A preference this version does not know is no choice.
    preferences.set("everything", forKey: "verifyNetworkChoice")
    await model().verify(target, isNever: false)
    XCTAssertEqual(asked.now.count, 4)
  }

  func testARunIsCheckedOnceAtATimeAndSaysHowItEnded() async throws {
    let target = try target()
    let gate = DispatchSemaphore(value: 0)
    let count = Locked(0)
    let model = VerifyModel(preferences: Preferences()) { _, _, stopper in
      count.with { $0 += 1 }
      _ = gate.wait(timeout: .now() + 5)
      return stopper.isStopped ? "killed" : count.now == 1 ? "why" : nil
    }
    model.choose(.offline)
    let first = Task { await model.verify(target, isNever: false) }
    await within(2, for: "the check") { count.now == 1 }
    await model.verify(target, isNever: false)
    await model.answer(target, .registries)
    model.cancel(target.run)
    XCTAssertEqual(model.states, [target.run: .working])
    gate.signal()
    await first.value
    XCTAssertEqual(model.states, [target.run: .failed("why")])
    XCTAssertEqual(count.now, 1)
    gate.signal()
    await model.verify(target, isNever: false)
    XCTAssertEqual(model.states, [target.run: .ended])
    let third = Task { await model.verify(target, isNever: false) }
    await within(2, for: "the check") { count.now == 3 }
    model.stop(target.run)
    gate.signal()
    await third.value
    XCTAssertEqual(model.states, [:], "one that was stopped did not fail")
  }

  func testStoppingLeavesNothingBehind() async throws {
    let standIn = try StandIn()
    let command = standIn.command("sleep 300 & echo $! > '\(standIn.root)/child'; wait")
    let target = try target()
    let model = VerifyModel(preferences: Preferences()) { target, isOffline, stopper in
      VerifyModel.verify(target, command, dataDir: "/x", isOffline: isOffline, stopper: stopper, within: 10)
    }
    model.choose(.offline)
    let check = Task { await model.verify(target, isNever: false) }
    var child: pid_t = 0
    await within(5, for: "the child") {
      let text = try? String(contentsOfFile: "\(standIn.root)/child", encoding: .utf8)
      child = text.flatMap { pid_t($0.trimmingCharacters(in: .whitespacesAndNewlines)) } ?? 0
      return child > 0
    }
    let stopped = Date()
    model.stopAll()
    await check.value
    XCTAssertLessThan(Date().timeIntervalSince(stopped), 5, "what it started was left, and waited for")
    await within(2, for: "the end of the child") { kill(child, 0) != 0 }
    XCTAssertEqual(model.states, [:])
    // One that was stopped before it started does not go on.
    let stopper = Program.Stopper()
    stopper.stop()
    XCTAssertNil(Program.ask("/bin/sleep", ["5"], environment: [:], within: 10, stopper: stopper)?.status)
  }

  func testTheCommandIsGivenTheRunAndOnlyItsEndIsBelieved() async throws {
    let standIn = try StandIn()
    let target = try target()
    func said(_ script: String, isOffline: Bool = false) -> String? {
      VerifyModel.verify(
        target, standIn.command(script), dataDir: "/x y", isOffline: isOffline, stopper: Program.Stopper(), within: 5)
    }
    let given = ["--data", "/x y", "verify", "--run", runName, "--repo", "/p/handbook"]
    for code in [0, 1, 3] { XCTAssertNil(said("exit \(code)"), "\(code)") }
    XCTAssertEqual(standIn.log, given)
    XCTAssertNil(said("exit 0", isOffline: true))
    XCTAssertEqual(standIn.log, given + ["--offline"])
    // A report of more than is read, as one that lists many paths.
    XCTAssertNil(said("head -c 1200000 /dev/zero; exit 1"))
    XCTAssertEqual(
      said(#"echo '{"ok":false,"refusal":{"key":null,"reason":"the journal has no such run"}}'; exit 2"#),
      "the journal has no such run")
    XCTAssertTrue(said("echo 'journal: the answer is not kept: full' >&2")?.contains("not kept") == true)
    for script in ["exit 2", "kill -9 $$", "exit 127"] { XCTAssertNotNil(said(script), script) }
  }

  func testOnlyAnEndedRunWithAFolderCanBeChecked() {
    func folder(_ run: Run) -> RunFolder? { RunFolder(ShownRun(run)) }
    XCTAssertNotNil(folder(endedRun()))
    XCTAssertNil(folder(oneRun(entry(heldSince: "2026-12-10T14:03:12Z"))))
    XCTAssertNil(folder(endedRun(ran(noAnswer: "why"))))
    for path in ["p/handbook", "", "--commit", "/a\0b"] { XCTAssertNil(folder(endedRun(ran(project: path))), path) }
    var nameless = endedRun()
    nameless.entry.localName = "--help"
    XCTAssertNil(folder(nameless))
  }

  /// The policy as the file has it, not as an edit that was not saved.
  func testNeverIsReadFromTheFile() throws {
    func never(_ text: String) throws -> PolicyDraft { try XCTUnwrap(PolicyDraft(opened: text, applied: text)) }
    XCTAssertTrue(try never(#"{"verifyNetwork": "never"}"#).asksNoRegistry)
    var draft = try never("{}")
    draft.set(.verifyNetwork, to: .never)
    XCTAssertFalse(draft.asksNoRegistry)
  }
}
