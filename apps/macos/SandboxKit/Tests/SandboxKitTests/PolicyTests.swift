// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

final class PolicyDraftTests: XCTestCase {
  /// It has a key no version knows, and lacks `queue.maxConcurrent` and `diskMiB`.
  private let opened = """
    { "timeoutMs": {"max": 600000, "default": 1500}, "outputBytes": {"default": 1000000, "max": 18446744073709551615},
      "later": {"a": [1, -2, 2.5, true, null, "x/y"]}, "queue": {"memoryBudgetMiB": 4096}, "nativePaths": [] }
    """
  private let applied = #"{"diskMiB": {"default": 2048, "max": 8192}, "containerService": "refuse"}"#

  private func draft() throws -> PolicyDraft { try XCTUnwrap(PolicyDraft(opened: opened, applied: applied)) }

  private func object(_ text: String) throws -> NSMutableDictionary {
    try XCTUnwrap(
      JSONSerialization.jsonObject(with: Data(text.utf8), options: .mutableContainers) as? NSMutableDictionary)
  }

  func testNothingEditedIsTheTextThatWasOpened() throws {
    var draft = try draft()
    XCTAssertFalse(draft.isEdited)
    XCTAssertEqual(draft.text, opened)
    draft.type("9", for: .budget)
    XCTAssertTrue(draft.isEdited)
    draft.type("4096", for: .budget)
    XCTAssertFalse(draft.isEdited)
    XCTAssertEqual(draft.text, opened)
  }

  func testOnlyWhatIsEditedChanges() throws {
    var draft = try draft()
    draft.type("2.5", for: .usual(.time))
    draft.set(.nativePaths, to: ["/a/b"])
    let expected = try object(opened)
    (expected["timeoutMs"] as? NSMutableDictionary)?["default"] = 2500
    expected["nativePaths"] = ["/a/b"]
    XCTAssertEqual(try object(draft.text), expected)
    XCTAssertTrue(draft.text.contains("18446744073709551615"), draft.text)
    XCTAssertTrue(draft.text.contains("\"/a/b\""), draft.text)
  }

  func testWhatTheFileLeavesOutReadsAsWhatAppliesAndComesInWhole() throws {
    var draft = try draft()
    XCTAssertEqual(draft.text(of: .most(.disk)), "8192")
    XCTAssertEqual(draft.word(of: .containerService), "refuse")
    XCTAssertFalse(draft.text.contains("diskMiB"))
    draft.type("4096", for: .most(.disk))
    XCTAssertEqual(try object(draft.text)["diskMiB"] as? NSDictionary, ["default": 2048, "max": 4096])
    XCTAssertNil(try object(draft.text)["containerService"])
  }

  func testAValueIsShownExactly() throws {
    let draft = try draft()
    XCTAssertEqual(draft.text(of: .usual(.time)), "1.5")
    for (number, value) in [
      (PolicyNumber.usual(.output), UInt64(1_000_000)), (.most(.output), .max), (.budget, .max), (.most(.time), 1),
    ] {
      XCTAssertEqual(number.value(of: number.text(of: value)), value, "\(number) \(value)")
    }
  }

  func testWhatIsNotANumberIsKeptAndNamed() throws {
    var draft = try draft()
    for text in ["", "x", "-1", "1,5", "1e3", "0.0001", "18446744073709551616", "+1", "1.", String(repeating: "9", count: 60)] {
      draft.type(text, for: .most(.time))
      XCTAssertEqual(draft.text(of: .most(.time)), text)
      XCTAssertEqual(draft.unreadable, [.most(.time)], text)
      XCTAssertTrue(draft.isEdited)
    }
    draft.type(" 600 ", for: .most(.time))
    XCTAssertEqual(draft.unreadable, [])
    XCTAssertFalse(draft.isEdited)
  }
}

@MainActor final class PolicyModelTests: XCTestCase {
  private var data: DataDirectory!
  private var file: URL { URL(fileURLWithPath: data.path + "/policy.json") }

  override func setUp() async throws { data = try DataDirectory() }

  private func opened() async throws -> PolicyModel {
    let model = PolicyModel(dataDir: data.path)
    await model.refresh()
    guard case .open = model.state else {
      XCTFail("\(model.state)")
      throw XCTSkip()
    }
    return model
  }

  private func write(_ text: String) throws {
    try Data(text.utf8).write(to: file)
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
  }

  func testAnEditIsSaved() async throws {
    let model = try await opened()
    XCTAssertFalse(model.canSave)
    model.edit { $0.type("3072", for: .most(.memory)) }
    XCTAssertFalse(model.canSave, "before the core answered")
    await within(2, for: "the check") { model.canSave }
    await model.save()
    XCTAssertFalse(model.isEdited)
    XCTAssertNil(model.refusal)
    let saved = try readPolicy(path: file.path)
    XCTAssertNil(saved.refusal)
    XCTAssertTrue(saved.text.contains("3072"))
    guard case .open(let draft) = model.state else { return XCTFail("\(model.state)") }
    XCTAssertEqual(draft.text(of: .most(.memory)), "3072")
  }

  func testAnInvalidEditIsRefusedInTheCoresWordsAndNotSaved() async throws {
    let before = try Data(contentsOf: file)
    let model = try await opened()
    model.edit { $0.type("1", for: .most(.memory)) }
    await within(2, for: "the refusal") { model.refusal != nil }
    XCTAssertTrue(model.refusal?.contains("memoryMiB") == true, model.refusal ?? "")
    XCTAssertFalse(model.canSave)
    await model.save()
    XCTAssertEqual(try Data(contentsOf: file), before)
    XCTAssertTrue(model.isEdited)
    // What is not a number is not sent, and not saved.
    model.edit { $0.type("x", for: .most(.memory)) }
    XCTAssertNil(model.refusal)
    XCTAssertFalse(model.canSave)
  }

  func testAFileChangedElsewhereIsAskedAboutEachTime() async throws {
    let first = try String(contentsOf: file, encoding: .utf8)
    let model = try await opened()
    model.edit { $0.type("3072", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    try write(first + "\n")
    await model.save()
    XCTAssertTrue(model.isChangedElsewhere)
    XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), first + "\n")
    // It changed again while the question stood.
    try write(first + "\n\n")
    await model.overwrite()
    XCTAssertTrue(model.isChangedElsewhere)
    XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), first + "\n\n")
    await model.overwrite()
    XCTAssertFalse(model.isChangedElsewhere)
    XCTAssertFalse(model.isEdited)
    XCTAssertTrue(try String(contentsOf: file, encoding: .utf8).contains("3072"))
  }

  func testAFileThatIsGoneIsNotMadeAgain() async throws {
    let model = try await opened()
    model.edit { $0.type("3072", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    try FileManager.default.removeItem(at: file)
    await model.save()
    XCTAssertNotNil(model.refusal)
    XCTAssertTrue(model.isEdited)
    XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
    await model.reopen()
    guard case .refused(let key, _) = model.state else { return XCTFail("\(model.state)") }
    XCTAssertEqual(key, "setup")
  }

  func testARefreshNeverLosesAnEdit() async throws {
    let model = try await opened()
    model.edit { $0.type("x", for: .most(.memory)) }
    await model.refresh()
    guard case .open(let draft) = model.state else { return XCTFail("\(model.state)") }
    XCTAssertEqual(draft.text(of: .most(.memory)), "x")
    await model.reopen()
    XCTAssertFalse(model.isEdited)
  }

  func testAnEditDuringARefreshIsKept() async throws {
    let gate = DispatchSemaphore(value: 0)
    let text = try String(contentsOf: file, encoding: .utf8)
    let reads = Locked(0)
    let model = PolicyModel(
      .init(
        read: {
          if reads.with({ $0 += 1; return $0 }) == 2 { gate.wait() }
          return PolicyText(text: text, refusal: nil)
        }, check: { $0 }, write: { _ in }))
    await model.refresh()
    let second = Task { await model.refresh() }
    await within(2, for: "the second read") { reads.now == 2 }
    model.edit { $0.type("7", for: .most(.memory)) }
    gate.signal()
    await second.value
    XCTAssertTrue(model.isEdited)
  }

  func testAFileThatIsNotAPolicyGetsNoForm() async throws {
    for text in ["{", "[]", "{\"cpus\":{},\"cpus\":{}}"] {
      try write(text)
      let model = PolicyModel(dataDir: data.path)
      await model.refresh()
      guard case .invalid(let reason) = model.state else { return XCTFail("\(text): \(model.state)") }
      XCTAssertFalse(reason.isEmpty)
    }
  }
}
