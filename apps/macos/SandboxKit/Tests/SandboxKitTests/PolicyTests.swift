// SPDX-License-Identifier: Apache-2.0
import Combine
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
    let untouched = draft
    draft.type("8192", for: .most(.disk))
    XCTAssertEqual(draft, untouched, "what the field already holds is no edit")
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

  /// Class: a key or a value that an open session of 0.2.0 does not know, written where it need not be.
  func testAPermissionIsWrittenOnlyWhenItIsNotWhatAppliesAnyway() throws {
    func draft(_ text: String) throws -> PolicyDraft { try XCTUnwrap(PolicyDraft(opened: text, applied: applied)) }
    var asks = try draft("{}")
    for permission in PolicyPermission.allCases {
      XCTAssertEqual(asks.choice(of: permission), .ask)
      asks.set(permission, to: .ask)
      XCTAssertFalse(asks.isEdited)
      asks.set(permission, to: .never)
      XCTAssertEqual(asks.choice(of: permission), .never)
      XCTAssertTrue(OldPolicy.refuses(asks.text))
      asks.set(permission, to: .ask)
      XCTAssertFalse(asks.isEdited, "a choice taken back is no edit")
    }
    let words = #"{"verifyNetwork": "never", "containerService": "start"}"#
    var said = try XCTUnwrap(PolicyDraft(opened: words, applied: words))
    XCTAssertEqual(said.choice(of: .verifyNetwork), .never)
    XCTAssertEqual(said.choice(of: .containerService), .allow)
    for permission in PolicyPermission.allCases { said.set(permission, to: .ask) }
    XCTAssertEqual(try object(said.text), ["containerService": "refuse"])
    XCTAssertEqual(PolicyPermission.allCases.map(said.choice), [.ask, .ask])
    said.set(.verifyNetwork, to: .allow)
    said.set(.containerService, to: .allow)
    XCTAssertEqual(try object(said.text), ["containerService": "start", "verifyNetwork": "allow"])
  }

  /// The Start button is offered by what runs use, and a click is the person's word whatever a run may do.
  func testNeverTakesNoStartButtonAway() throws {
    let text = #"{"containerService": "never", "backends": {"default": "apple-container", "allowed": ["apple-container"]}}"#
    XCTAssertTrue(try XCTUnwrap(PolicyDraft(opened: text, applied: text)).usesContainers)
  }

  func testAutomaticIsNoNumber() throws {
    let text = #"{"queue": {"memoryBudgetMiB": 4096, "maxConcurrent": 2}}"#
    var draft = try XCTUnwrap(PolicyDraft(opened: text, applied: text))
    XCTAssertEqual(draft.mostAtOnce, 2)
    XCTAssertFalse(OldPolicy.refuses(draft.text))
    draft.setMostAtOnce(nil)
    XCTAssertNil(draft.mostAtOnce)
    XCTAssertEqual(try object(draft.text), ["queue": ["memoryBudgetMiB": 4096]])
    XCTAssertTrue(OldPolicy.refuses(draft.text))
    draft.setMostAtOnce(3)
    XCTAssertEqual(try object(draft.text), ["queue": ["memoryBudgetMiB": 4096, "maxConcurrent": 3]])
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

final class PolicyLooseningTests: XCTestCase {
  private let base = """
    { "memoryMiB": {"default": 1, "max": 10}, "timeoutMs": {"default": 1, "max": 10},
      "outputBytes": {"default": 1, "max": 10}, "pids": {"default": 1, "max": 10}, "cpus": {"default": 1, "max": 10},
      "diskMiB": {"default": 1, "max": 10}, "queue": {"memoryBudgetMiB": 10, "maxConcurrent": 2},
      "backends": {"default": "a", "allowed": ["a", "b"]}, "images": {"default": "a", "allowed": ["a", "b"]},
      "networks": ["a", "b"], "projectPaths": ["/a", "/b"], "nativePaths": ["/a", "/b"], "masks": ["a", "b"],
      "containerService": "refuse", "disk": "hard", "verifyNetwork": "never" }
    """

  /// Each key of the policy, made looser and then tighter. A key added to the policy later is one to add here.
  func testEachKeyIsFoundInOneDirectionOnly() throws {
    let base = try XCTUnwrap(JSON(text: base))
    guard case .object(let keys) = base else { return XCTFail() }
    var seen: Set<String> = []
    func check(_ path: [String], _ value: JSON?, _ expected: PolicyLoosening, line: UInt = #line) {
      var looser = base
      looser[path] = value
      XCTAssertEqual(PolicyLoosening.all(from: base, to: looser), [expected], line: line)
      XCTAssertEqual(PolicyLoosening.all(from: looser, to: base), [], line: line)
      seen.insert(path[0])
    }
    for number in PolicyNumber.Limit.allCases.map(PolicyNumber.most) + [.budget] {
      check(number.path, .unsigned(11), .more(number, from: 10, to: 11))
    }
    check(["queue", "maxConcurrent"], .unsigned(3), .moreAtOnce(from: 2, to: 3))
    check(["queue", "maxConcurrent"], nil, .moreAtOnce(from: 2, to: nil))
    // Four is the most there is, with a number and without.
    let four = try [UInt64(4), 9].map { try XCTUnwrap(JSON(text: "{\"queue\": {\"maxConcurrent\": \($0)}}")) }
    let absent = try XCTUnwrap(JSON(text: "{\"queue\": {}}"))
    for (before, after) in [(four[0], four[1]), (four[0], absent), (absent, four[1]), (four[1], absent)] {
      XCTAssertEqual(PolicyLoosening.all(from: before, to: after), [])
    }
    for list in [PolicyList.backends, .networks, .images, .projectPaths, .nativePaths] {
      let old = try XCTUnwrap(base[list.path]?.words)
      check(list.path, .array((["c"] + old.reversed()).map(JSON.string)), .added(list, ["c"]))
    }
    check(["masks"], .array([.string("b")]), .unmasked(["a"]))
    check(["containerService"], .string("start"), .startsContainers)
    var never = base
    never[["containerService"]] = .string("never")
    for (word, more) in [("refuse", .asksToStart), ("start", .startsContainers)] as [(Exact, PolicyLoosening)] {
      var after = base
      after[["containerService"]] = .string(word)
      XCTAssertEqual(PolicyLoosening.all(from: never, to: after), [more])
      XCTAssertEqual(PolicyLoosening.all(from: after, to: never), [])
    }
    check(["disk"], .string("soft"), .softDisk)
    for word in [JSON.string("ask"), nil] { check(["verifyNetwork"], word, .asksRegistry) }
    check(["verifyNetwork"], .string("allow"), .usesRegistry)
    var asks = base
    asks[["verifyNetwork"]] = nil
    var allows = base
    allows[["verifyNetwork"]] = .string("allow")
    XCTAssertEqual(PolicyLoosening.all(from: asks, to: allows), [.usesRegistry])
    check(["backends", "default"], .string("macos-native"), .usualBackend("macos-native"))
    XCTAssertEqual(seen, Set(keys.keys))
    XCTAssertEqual(PolicyLoosening.all(from: base, to: base), [])
  }

  func testWhatOpensMacosNativeIsNamedWhicheverKeyDidIt() throws {
    func policy(_ backends: String, _ disk: String, _ project: String, _ native: String) throws -> JSON {
      try XCTUnwrap(
        JSON(
          text: """
            {"backends": {"allowed": [\(backends)]}, "disk": "\(disk)", "projectPaths": [\(project)],
              "nativePaths": [\(native)]}
            """))
    }
    let both = "\"apple-container\", \"macos-native\""
    let open = try policy(both, "soft", #""/a""#, #""/a/b/", "/ab""#)
    func opened(_ before: JSON, _ after: JSON) -> [Exact]? {
      PolicyLoosening.all(from: before, to: after).lazy.compactMap {
        if case .opensNative(let folders) = $0 { return folders } else { return nil }
      }.first
    }
    XCTAssertEqual(opened(try policy(both, "hard", #""/a""#, #""/a/b/", "/ab""#), open), ["/a/b/"])
    XCTAssertEqual(opened(try policy(both, "soft", "", #""/a/b/", "/ab""#), open), ["/a/b/"])
    XCTAssertEqual(opened(try policy(#""apple-container""#, "soft", #""/a""#, #""/a/b/""#), open), ["/a/b/"])
    // A project folder inside a native one is what both allow.
    XCTAssertEqual(opened(open, try policy(both, "soft", #""/a", "/ab/c""#, #""/a/b", "/ab""#)), ["/ab/c"])
    XCTAssertNil(opened(open, try policy(both, "soft", #""/a""#, #""/a/b/c""#)))
    XCTAssertNil(opened(open, open))
  }

  /// The core compares where the folders are, and not how they are written.
  func testWhatOpensMacosNativeIsFoundThroughALinkAndAnotherSpelling() throws {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
    try FileManager.default.createDirectory(atPath: root + "/work/caf\u{E9}", withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(atPath: root) }
    try FileManager.default.createSymbolicLink(atPath: root + "/link", withDestinationPath: root + "/work")
    func policy(_ projects: [String], _ native: String) -> JSON {
      .object([
        "backends": .object(["allowed": .array([.string("macos-native")])]), "disk": .string("soft"),
        "projectPaths": .array(projects.map { .string(Exact($0)) }), "nativePaths": .array([.string(Exact(native))]),
      ])
    }
    let real = try XCTUnwrap(realpath(root + "/work", nil).map { String(cString: $0) })
    for native in ["/link", "/WORK", "/work/../work"] {
      let more = PolicyLoosening.all(from: policy([], root + native), to: policy([root + "/work"], root + native))
      XCTAssertTrue(more.contains(.opensNative([Exact(real)])), "\(native): \(more)")
    }
    let more = PolicyLoosening.all(
      from: policy([], root + "/work/cafe\u{301}"), to: policy([root + "/work/caf\u{E9}"], root + "/work/cafe\u{301}"))
    XCTAssertTrue(more.contains { if case .opensNative = $0 { return true } else { return false } }, "\(more)")
  }

  /// To the core these are two names of a file, and to Swift one text.
  func testAWordInAnotherFormIsAnotherWord() throws {
    let (composed, decomposed) = ("caf\u{E9}", "cafe\u{301}")
    XCTAssertEqual(composed, decomposed)
    XCTAssertNotEqual(Exact(composed), Exact(decomposed))
    let policy = { (mask: String) in JSON.object(["masks": .array([.string(Exact(mask))])]) }
    XCTAssertEqual(
      PolicyLoosening.all(from: policy(decomposed), to: policy(composed)), [.unmasked([Exact(decomposed)])])
    var draft = try XCTUnwrap(PolicyDraft(opened: "{\"masks\":[\"\(decomposed)\"]}", applied: "{}"))
    draft.set(.masks, to: [Exact(composed)])
    XCTAssertTrue(draft.isEdited)
    XCTAssertTrue(Exact(draft.text).text.utf8.elementsEqual(JSON.object(["masks": .array([.string(Exact(composed))])]).text.utf8))
  }

  /// The test above covers each key the core knows.
  func testTheKeysAreTheCores() throws {
    let data = try DataDirectory()
    // The core writes this key only when it is not "allow".
    let text = try readPolicy(path: data.path + "/policy.json").text
      .replacingOccurrences(of: "\"nativePaths\"", with: "\"verifyNetwork\": \"never\", \"nativePaths\"")
    guard case .object(let core) = JSON(text: try checkPolicy(text: text)), case .object(let here) = JSON(text: base)
    else { return XCTFail() }
    XCTAssertEqual(Set(core.keys), Set(here.keys))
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

  private func confirm(_ model: PolicyModel) async {
    if let question = model.question { await model.confirm(question) }
  }

  func testAFileWhoseWordsChangedOnlyTheirFormWasChanged() async throws {
    let first = try String(contentsOf: file, encoding: .utf8)
    let text = { (mask: String) in first.replacingOccurrences(of: "\"nativePaths\"", with: "\"masks\": [\"\(mask)\"], \"nativePaths\"") }
    try write(text("caf\u{E9}"))
    let model = try await opened()
    model.edit { $0.type("1024", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    try write(text("cafe\u{301}"))
    await model.save()
    XCTAssertEqual(model.question?.kind, .changedElsewhere)
  }

  func testAYesIsOnlyToTheQuestionThatWasShown() async throws {
    let first = try String(contentsOf: file, encoding: .utf8)
    let model = try await opened()
    model.edit { $0.type("3072", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    try write(first + "\n")
    await model.save()
    let shown = try XCTUnwrap(model.question)
    await model.confirm(shown)
    guard case .loosens = model.question?.kind else { return XCTFail("\(String(describing: model.question))") }
    // The second click of a double one.
    await model.confirm(shown)
    XCTAssertNotNil(model.question)
    XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), first + "\n")
  }

  func testAYesAfterACancelWritesNothing() async throws {
    let first = try Data(contentsOf: file)
    let model = try await opened()
    model.edit { $0.type("3072", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    await model.save()
    let shown = try XCTUnwrap(model.question)
    model.keepEditing()
    await model.confirm(shown)
    XCTAssertEqual(try Data(contentsOf: file), first)
    XCTAssertTrue(model.isEdited)
  }

  /// The key of a newer version is not known here, and is never taken out.
  func testAFileThisVersionCannotReadIsNeverWritten() async throws {
    let first = try String(contentsOf: file, encoding: .utf8)
    let newer = first.replacingOccurrences(of: "\"nativePaths\"", with: "\"aNewerKey\": \"ask\", \"nativePaths\"")
    XCTAssertNotEqual(newer, first)
    // While it is edited, before and after the question about another change.
    for between in [nil, first + "\n"] {
      try write(first)
      let model = try await opened()
      model.edit { $0.type("1024", for: .most(.memory)) }
      await within(2, for: "the check") { model.canSave }
      if let between {
        try write(between)
        await model.save()
        XCTAssertEqual(model.question?.kind, .changedElsewhere)
      }
      try write(newer)
      if between == nil { await model.save() } else { await confirm(model) }
      XCTAssertNil(model.question)
      XCTAssertTrue(model.refusal?.contains("aNewerKey") == true, model.refusal ?? "")
      XCTAssertTrue(model.isEdited)
      XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), newer)
    }
    // Before it is opened.
    let model = PolicyModel(dataDir: data.path)
    await model.refresh()
    guard case .invalid(let reason) = model.state else { return XCTFail("\(model.state)") }
    XCTAssertTrue(reason.contains("aNewerKey"), reason)
  }

  func testAKeyTheEditorDoesNotShowIsKept() async throws {
    let first = try String(contentsOf: file, encoding: .utf8)
    let asked = first.replacingOccurrences(of: "\"nativePaths\"", with: "\"verifyNetwork\": \"never\", \"nativePaths\"")
    XCTAssertNotEqual(asked, first)
    try write(asked)
    let model = try await opened()
    model.edit { $0.type("1024", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    await model.save()
    XCTAssertNil(model.refusal)
    let saved = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any]
    XCTAssertEqual(saved?["verifyNetwork"] as? String, "never")
    XCTAssertEqual((saved?["memoryMiB"] as? [String: Any])?["max"] as? Int, 1024)
  }

  func testAnAnswerAboutAnEarlierEditIsNotShown() async throws {
    let gate = DispatchSemaphore(value: 0)
    let text = try String(contentsOf: file, encoding: .utf8)
    let checks = Locked(0)
    let model = PolicyModel(
      .init(
        read: { PolicyText(text: text, refusal: nil) },
        check: {
          // The first is of the file as it is opened.
          let count = checks.with { $0 += 1; return $0 }
          if count == 2 { throw CoreError.Refused(key: "policy", reason: "about the first edit") }
          if count == 3 { gate.wait() }
          return $0
        }, write: { _ in }))
    await model.refresh()
    var shown: [String?] = []
    let watching = model.$refusal.sink { shown.append($0) }
    model.edit { $0.type("1", for: .most(.memory)) }
    model.edit { $0.type("1024", for: .most(.memory)) }
    await within(2, for: "the second check") { checks.now == 3 }
    try? await Task.sleep(nanoseconds: 50_000_000)
    gate.signal()
    await within(2, for: "the answer") { model.canSave }
    XCTAssertEqual(shown.compactMap { $0 }, [])
    watching.cancel()
  }

  func testAFileReadBeforeASaveIsNotShownDuringIt() async throws {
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
    model.edit { $0.type("1024", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    var during: [PolicyState] = []
    let watching = model.$state.dropFirst().sink { if model.isSaving { during.append($0) } }
    let reopened = Task { await model.reopen() }
    await within(2, for: "the read") { reads.now == 2 }
    let saved = Task { await model.save() }
    await within(2, for: "the save") { model.isSaving }
    gate.signal()
    await reopened.value
    await saved.value
    XCTAssertEqual(during, [])
    watching.cancel()
  }

  func testASaveThatCannotBeReadBackIsNotCalledAFailedOne() async throws {
    let text = try String(contentsOf: file, encoding: .utf8)
    let isWritten = Locked(false)
    let model = PolicyModel(
      .init(
        read: {
          if isWritten.now { throw CoreError.Refused(key: "policy", reason: "gone since") }
          return PolicyText(text: text, refusal: nil)
        }, check: { $0 }, write: { _ in isWritten.with { $0 = true } }))
    await model.refresh()
    model.edit { $0.type("1024", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    await model.save()
    XCTAssertNil(model.refusal)
    XCTAssertEqual(model.state, .refused(key: "policy", reason: "gone since"))
  }

  func testNothingElseHappensDuringASaveOrAQuestion() async throws {
    let gate = DispatchSemaphore(value: 0)
    let text = try String(contentsOf: file, encoding: .utf8)
    let reads = Locked(0)
    let writes = Locked(0)
    let model = PolicyModel(
      .init(
        read: {
          if reads.with({ $0 += 1; return $0 }) == 2 { gate.wait() }
          return PolicyText(text: text, refusal: nil)
        }, check: { $0 }, write: { _ in writes.with { $0 += 1 } }))
    await model.refresh()
    model.edit { $0.type("3072", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    let save = Task { await model.save() }
    await within(2, for: "the save") { reads.now == 2 }
    let during = model.state
    model.edit { $0.type("9", for: .most(.memory)) }
    await model.reopen()
    await model.save()
    XCTAssertEqual(model.state, during)
    gate.signal()
    await save.value
    XCTAssertNotNil(model.question)
    model.edit { $0.type("9", for: .most(.memory)) }
    XCTAssertEqual(model.state, during)
    XCTAssertFalse(model.canSave)
    XCTAssertEqual(writes.now, 0)
    XCTAssertEqual(reads.now, 2)
  }

  func testAnEditIsSaved() async throws {
    let model = try await opened()
    XCTAssertFalse(model.canSave)
    model.edit { $0.type("3072", for: .most(.memory)) }
    XCTAssertFalse(model.canSave, "before the core answered")
    await within(2, for: "the check") { model.canSave }
    await model.save()
    await confirm(model)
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
    model.edit { $0.type("1024", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    try write(first + "\n")
    await model.save()
    XCTAssertEqual(model.question?.kind, .changedElsewhere)
    XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), first + "\n")
    // It changed again while the question stood.
    try write(first + "\n\n")
    await confirm(model)
    XCTAssertEqual(model.question?.kind, .changedElsewhere)
    XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), first + "\n\n")
    await confirm(model)
    XCTAssertNil(model.question)
    XCTAssertFalse(model.isEdited)
    XCTAssertTrue(try String(contentsOf: file, encoding: .utf8).contains("1024"))
  }

  func testAPolicyThatAllowsMoreThanTheFileIsAskedAbout() async throws {
    let first = try String(contentsOf: file, encoding: .utf8)
    let model = try await opened()
    model.edit { $0.type("3072", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    await model.save()
    XCTAssertEqual(model.question?.kind, .loosens([.more(.most(.memory), from: 2048, to: 3072)]))
    XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), first)
    model.keepEditing()
    XCTAssertTrue(model.canSave)
    // The file was made tighter elsewhere: a yes to writing over it is none to what that allows.
    try write(first.replacingOccurrences(of: "\"max\": 1024", with: "\"max\": 512"))
    await model.save()
    XCTAssertEqual(model.question?.kind, .changedElsewhere)
    await confirm(model)
    XCTAssertEqual(
      model.question?.kind,
      .loosens([.more(.most(.memory), from: 2048, to: 3072), .more(.most(.pids), from: 512, to: 1024)]))
    await confirm(model)
    XCTAssertNil(model.question)
    XCTAssertTrue(try String(contentsOf: file, encoding: .utf8).contains("3072"))
  }

  /// A model over a policy that 0.2.0 reads, with `sessions` of it open.
  private func opened(sessions: Locked<Int>) async throws -> PolicyModel {
    var core = PolicyModel.core(file.path)
    core.oldSessions = { sessions.now }
    let model = PolicyModel(core)
    await model.refresh()
    return model
  }

  func testWhatLocksOpenSessionsOutIsAskedInTheOneQuestion() async throws {
    let first = try String(contentsOf: file, encoding: .utf8)
    for (what, change, more) in [
      ("tighter", { $0.set(.containerService, to: .never) }, []), ("a key", { $0.set(.verifyNetwork, to: .allow) }, [.usesRegistry]),
      ("no number", { $0.setMostAtOnce(nil) }, [.moreAtOnce(from: 2, to: nil)]),
    ] as [(String, (inout PolicyDraft) -> Void, [PolicyLoosening])] {
      try write(first)
      let sessions = Locked(2)
      let model = try await opened(sessions: sessions)
      model.edit(change)
      await within(2, for: "the check") { model.canSave }
      await model.save()
      XCTAssertEqual(model.question?.kind, .locksOut(sessions: 2, and: more), what)
      XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), first)
      // One was closed meanwhile, which is no other question.
      sessions.with { $0 = 1 }
      await confirm(model)
      XCTAssertNil(model.question, what)
      XCTAssertTrue(OldPolicy.refuses(try String(contentsOf: file, encoding: .utf8)), what)
      // They are out already.
      model.edit { $0.type("1024", for: .most(.memory)) }
      await within(2, for: "the check") { model.canSave }
      await model.save()
      XCTAssertNil(model.question, what)
    }
    // With none open only what allows more is asked about.
    try write(first)
    let model = try await opened(sessions: Locked(0))
    model.edit { $0.set(.verifyNetwork, to: .allow) }
    await within(2, for: "the check") { model.canSave }
    await model.save()
    XCTAssertEqual(model.question?.kind, .loosens([.usesRegistry]))
    model.keepEditing()
    model.edit { $0.set(.verifyNetwork, to: .never) }
    await within(2, for: "the check") { model.canSave }
    await model.save()
    XCTAssertNil(model.question)
    XCTAssertFalse(model.isEdited)
  }

  func testASaveRemovesWhatAProcessThatIsGoneLeft() async throws {
    let gone = Process()
    gone.executableURL = URL(fileURLWithPath: "/usr/bin/true")
    try gone.run()
    gone.waitUntilExit()
    let left = ".policy.json.\(gone.processIdentifier).1798000000000000000"
    let kept = [
      ".policy.json.\(getpid()).1798000000000000000", ".policy.json.0.1", ".policy.json.1.1798000000000000000", ".policy.json.\(gone.processIdentifier)",
      "a.policy.json.\(gone.processIdentifier).1", ".policy.json.\(gone.processIdentifier).1.txt",
    ]
    for name in kept + [left] { try Data().write(to: URL(fileURLWithPath: "\(data.path)/\(name)")) }
    let model = try await opened()
    model.edit { $0.type("1024", for: .most(.memory)) }
    await within(2, for: "the check") { model.canSave }
    XCTAssertTrue(FileManager.default.fileExists(atPath: "\(data.path)/\(left)"))
    await model.save()
    XCTAssertEqual(Set(try FileManager.default.contentsOfDirectory(atPath: data.path)), Set(kept + ["policy.json"]))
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
