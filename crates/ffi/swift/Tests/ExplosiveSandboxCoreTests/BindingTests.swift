// SPDX-License-Identifier: Apache-2.0
import Foundation
import XCTest

import ExplosiveSandboxCore

/// The binding as the app calls it, each test over a data directory of its own.
final class BindingTests: XCTestCase {
  private var data: URL!

  private static let policy = """
    {
      "memoryMiB": { "default": 512, "max": 2048 },
      "timeoutMs": { "default": 60000, "max": 600000 },
      "outputBytes": { "default": 1048576, "max": 10485760 },
      "pids": { "default": 256, "max": 1024 },
      "cpus": { "default": 2, "max": 4 },
      "backends": { "default": "apple-container", "allowed": ["apple-container"] },
      "networks": ["offline"],
      "images": { "default": "alpine", "allowed": ["alpine"] },
      "nativePaths": [],
      "queue": { "memoryBudgetMiB": 4096, "maxConcurrent": 2 }
    }
    """

  private var policyPath: String { data.appendingPathComponent("policy.json").path }

  override func setUpWithError() throws {
    data = FileManager.default.temporaryDirectory
      .appendingPathComponent("explosive-sandbox-\(UUID().uuidString)")
    for directory in ["", "queue", "journal"] {
      try FileManager.default.createDirectory(
        at: data.appendingPathComponent(directory), withIntermediateDirectories: true,
        attributes: [.posixPermissions: 0o700])
    }
    try write(Self.policy, to: "policy.json")
  }

  override func tearDownWithError() throws {
    try FileManager.default.removeItem(at: data)
  }

  private func write(_ text: String, to name: String) throws {
    let file = data.appendingPathComponent(name)
    try Data(text.utf8).write(to: file)
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
  }

  private static func id(_ second: Int) -> String {
    "ref:folder:handbook;origin=https://github.com/acme/handbook;state=none;"
      + "by=ref:pkg:cargo/explosive-sandbox@0.2.0;when=2026-12-10T14:03:\(second).123456789Z"
  }

  /// A journal line whose verdict is `verdict` and whose peaks are the JSON values given.
  private static func line(_ second: Int, verdict: String, peak: String, diskPeak: String) -> String {
    """
    {"id":"\(id(second))","data":{"formatVersion":1,"localName":"r4242-\(second)-20261210T1403\(second)123456789Z",\
    "entry":"cli","endedAt":"2026-12-10T14:04:00Z","backend":"macos-native","argv":["cargo","test"],\
    "verdict":{"verdict":"\(verdict)","exitCode":null,"signal":null,"peakMiB":\(peak),"diskPeakMiB":\(diskPeak),\
    "durationMs":37000,"queuedMs":0,"stdout":"text","stderr":"","truncated":false,"changedFiles":[],\
    "refusal":null,"backend":"macos-native","enforced":{"memory":"soft","tree":"best-effort"}}}}

    """
  }

  /// The key and the reason of what `call` is refused for.
  private func refusal<T>(
    of call: @autoclosure () throws -> T, line: UInt = #line
  ) -> (key: String?, reason: String) {
    do {
      _ = try call()
      XCTFail("nothing was refused", line: line)
    } catch CoreError.Refused(let key, let reason) {
      return (key, reason)
    } catch {
      XCTFail("\(error)", line: line)
    }
    return (nil, "")
  }

  func testEveryLineOfTheJournalArrives() throws {
    // The reader takes a journal with no lock file for one nothing was ever written to.
    try write("", to: "journal/journal.lock")
    try write(
      Self.line(10, verdict: "ok", peak: "48", diskPeak: "3")
        + Self.line(11, verdict: "interrupted", peak: "null", diskPeak: "null")
        + Self.line(12, verdict: "a_later_verdict", peak: "null", diskPeak: "0"),
      to: "journal/runs.jsonl")

    let status = try status(dataDir: data.path, recent: 20)
    XCTAssertEqual(status.formatVersion, 1)
    XCTAssertEqual(status.recent.map(\.verdict), ["a_later_verdict", "interrupted", "ok"])
    XCTAssertEqual(status.recent.map(\.peakMib), [nil, nil, 48])
    XCTAssertEqual(status.recent.map(\.diskPeakMib), [0, nil, 3])

    let last = try XCTUnwrap(status.recent.first)
    XCTAssertEqual(last.id, Self.id(12))
    XCTAssertEqual(last.project, "handbook")
    XCTAssertEqual(last.argv, ["cargo", "test"])
    XCTAssertEqual(last.durationMs, 37000)
    XCTAssertEqual(last.omitted?.stdoutBytes, 4)
    XCTAssertEqual(last.backend, "macos-native")
    XCTAssertNil(last.containerName)
    XCTAssertEqual(
      last.enforced,
      [Enforcement(name: "memory", value: "soft"), Enforcement(name: "tree", value: "best-effort")])
    // By identifier: `elapsedMs` is another in each status.
    XCTAssertEqual(
      try ExplosiveSandboxCore.status(dataDir: data.path, recent: 1).recent.map(\.id), [last.id])
  }

  func testAHeldSlotHasItsContainersName() throws {
    try write(
      """
      {"id":"\(Self.id(10))","data":{"formatVersion":1,"localName":"r4242-0-20261210T140310123456789Z",\
      "pid":4242,"entry":"mcp","backend":"apple-container","ceilingMiB":512,"heldSince":"2026-12-10T14:03:12Z"}}
      """, to: "queue/slot-0")
    // A slot is held while its file is locked, whoever locks it.
    let slot = open(data.appendingPathComponent("queue/slot-0").path, O_RDWR)
    XCTAssertGreaterThanOrEqual(slot, 0)
    defer { close(slot) }
    XCTAssertEqual(flock(slot, LOCK_EX | LOCK_NB), 0)

    let status = try status(dataDir: data.path, recent: 20)
    XCTAssertEqual(status.holders.count, 1)
    let holder = try XCTUnwrap(status.holders.first)
    XCTAssertEqual(holder.localName, "r4242-0-20261210T140310123456789Z")
    XCTAssertEqual(holder.containerName, "es-r4242-0-20261210T140310123456789Z")
    XCTAssertEqual(holder.ceilingMib, 512)
    XCTAssertEqual(holder.heldSince, "2026-12-10T14:03:12Z")
    XCTAssertNil(holder.verdict)
    // The policy's two, or half the processors of a smaller machine, and never none.
    let mostAtOnce = UInt32(max(1, min(2, ProcessInfo.processInfo.activeProcessorCount / 2)))
    XCTAssertEqual(
      status.budget, Budget(memoryBudgetMib: 4096, maxConcurrent: mostAtOnce, heldMib: 512))
    XCTAssertEqual(status.machine?.memoryMib, ProcessInfo.processInfo.physicalMemory >> 20)
    XCTAssertNil(holder.usage)
    XCTAssertEqual(status.recent, [])
  }

  /// The binding's `run`; inside a test case the bare name is the case's own.
  private func oneRun(dataDir: String, localName: String) throws -> Run? {
    try ExplosiveSandboxCore.run(dataDir: dataDir, localName: localName)
  }

  func testOneRunHasItsCommandAndItsOutput() throws {
    try write("", to: "journal/journal.lock")
    try write(
      Self.line(10, verdict: "ok", peak: "48", diskPeak: "3")
        + Self.line(11, verdict: "ok", peak: "1", diskPeak: "1"),
      to: "journal/runs.jsonl")

    let name = "r4242-10-20261210T140310123456789Z"
    let ended = try XCTUnwrap(try oneRun(dataDir: data.path, localName: name))
    XCTAssertEqual(ended.entry.id, Self.id(10))
    XCTAssertEqual(ended.entry.peakMib, 48)
    XCTAssertEqual(ended.argv, ["cargo", "test"])
    XCTAssertFalse(ended.argvCut)
    XCTAssertEqual(ended.stdout, RunText(text: "text", whole: true))
    XCTAssertEqual(ended.stderr, RunText(text: "", whole: true))
    XCTAssertEqual(ended.changedFiles, [])
    XCTAssertEqual(ended.changedFilesLeftOut, 0)

    XCTAssertNil(try oneRun(dataDir: data.path, localName: "r1-0-20261210T140310123456789Z"))
    XCTAssertTrue(
      refusal(of: try oneRun(dataDir: data.path, localName: "../journal")).reason.contains("name"))
  }

  /// Class: what a later version, or a damaged file, can have in the line of an answer. The run and the other answers stand.
  func testTheAnswerThatStandsArrivesWithTheRunAndInTheList() throws {
    try write("", to: "journal/journal.lock")
    try write(Self.line(10, verdict: "ok", peak: "48", diskPeak: "3"), to: "journal/runs.jsonl")
    let name = "r4242-10-20261210T140310123456789Z"
    func answer(_ result: String, own: Bool = true) -> String {
      """
      {"formatVersion":1,"run":"\(Self.id(10))","localName":"\(name)","at":"2026-12-10T14:05:00Z","by":"0.3.0","offline":false,\
      "commit":"2d00fbf","ownCommit":\(own),"result":"\(result)","summary":"s","later":{"a":1},\
      "reasons":[{"why":"later-why","count":2,"in":[{"path":"src","count":2}]}],"vouched":{"swift":{"attested":3}}}

      """
    }
    func kept(_ lines: String) throws -> (Answers, String?) {
      try write(lines, to: "journal/verifications.jsonl")
      let run = try XCTUnwrap(try oneRun(dataDir: data.path, localName: name))
      let answers = try ExplosiveSandboxCore.answers(dataDir: data.path, id: Self.id(10))
      XCTAssertEqual(run.answers, answers)
      XCTAssertNotNil(run.whatRan?.noAnswer, "an entry with no list of files")
      return (answers, try status(dataDir: data.path, recent: 1).recent.first?.answer)
    }
    var (answers, word) = try kept(answer("verified", own: false) + "not json\n")
    XCTAssertEqual(answers, Answers(standing: nil, count: 1))
    XCTAssertNil(word)
    (answers, word) = try kept(answer("differs") + answer("verified"))
    XCTAssertEqual([answers.standing?.result, word], ["differs", "differs"])
    XCTAssertEqual(answers.standing?.reasons.first?.why, "later-why")
    XCTAssertEqual(answers.standing?.vouched.first?.steps, [Step(name: "attested", count: 3)])
    (answers, word) = try kept(answer("attested"))
    XCTAssertEqual([answers.standing?.result, word], ["none", "none"])
    XCTAssertNil(answers.standing?.refusal)
  }

  func testALiveRunHasItsTimeAndWhatItIsForInTheStatusBesideItsCommand() throws {
    let name = "r4242-0-20261210T140310123456789Z"
    try write(
      """
      {"id":"\(Self.id(10))","data":{"formatVersion":1,"localName":"\(name)",\
      "pid":4242,"entry":"cli","backend":"macos-native","ceilingMiB":512,"heldSince":"2026-12-10T14:03:12Z",\
      "timeoutMs":60000,"startedAt":"2026-12-10T14:03:13Z","description":"Runs the tests","argv":["sh","-c","the sta"],"argvCut":true}}
      """, to: "queue/slot-0")
    let slot = open(data.appendingPathComponent("queue/slot-0").path, O_RDWR)
    XCTAssertGreaterThanOrEqual(slot, 0)
    defer { close(slot) }
    XCTAssertEqual(flock(slot, LOCK_EX | LOCK_NB), 0)

    let holder = try XCTUnwrap(try status(dataDir: data.path, recent: 0).holders.first)
    XCTAssertEqual(holder.timeoutMs, 60000)
    XCTAssertEqual(holder.startedAt, "2026-12-10T14:03:13Z")
    // This status is read by a person at the app.
    XCTAssertEqual(holder.argv, ["sh", "-c", "the sta"])
    XCTAssertEqual(holder.description, "Runs the tests")
    XCTAssertFalse(holder.clipped)

    let live = try XCTUnwrap(try oneRun(dataDir: data.path, localName: name))
    XCTAssertEqual(live.argv, ["sh", "-c", "the sta"])
    XCTAssertTrue(live.argvCut)
    XCTAssertNil(live.stdout)
    XCTAssertEqual(live.entry.localName, name)
  }

  func testTheNameOfARunHasItsForm() {
    XCTAssertTrue(isRunName(name: "r4242-0-20261210T140310123456789Z"))
    for bad in ["", "r1", "r4242-0-20261210T140310123456789Z/", "../journal"] {
      XCTAssertFalse(isRunName(name: bad), bad)
    }
  }

  func testTheStatusGives250Runs() throws {
    try write("", to: "journal/journal.lock")
    try write(
      String(repeating: Self.line(10, verdict: "ok", peak: "1", diskPeak: "1"), count: 260),
      to: "journal/runs.jsonl")
    XCTAssertEqual(try status(dataDir: data.path, recent: 250).recent.count, 250)
    XCTAssertTrue(
      refusal(of: try status(dataDir: data.path, recent: 251)).reason.contains("at most 250"))
  }

  func testASpecIsResolvedOrRefused() throws {
    let resolved = try validate(
      spec: #"{"argv":["true"],"files":{"a":"b"}}"#, policyPath: policyPath)
    let json = try XCTUnwrap(
      JSONSerialization.jsonObject(with: Data(resolved.utf8)) as? [String: Any])
    XCTAssertEqual(json["backend"] as? String, "apple-container")

    let refused = refusal(
      of: try validate(
        spec: #"{"argv":["true"],"files":{"a":"b"},"limits":{"memoryMiB":9999}}"#,
        policyPath: policyPath))
    XCTAssertEqual(refused.key, "memoryMiB.max")
    XCTAssertTrue(refused.reason.contains("9999"), refused.reason)
  }

  func testAPolicyIsWrittenAndABadOneIsNot() throws {
    let text = Self.policy.replacingOccurrences(of: "\"max\": 2048", with: "\"max\": 3072")
    try writePolicy(path: policyPath, text: text)
    XCTAssertEqual(try readPolicy(path: policyPath), PolicyText(text: text, refusal: nil))

    let before = try Data(contentsOf: URL(fileURLWithPath: policyPath))
    let bad = text.replacingOccurrences(of: "3072", with: "1")
    XCTAssertEqual(refusal(of: try writePolicy(path: policyPath, text: bad)).key, "policy")
    XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: policyPath)), before)
    XCTAssertEqual(
      try FileManager.default.contentsOfDirectory(atPath: data.path).sorted(),
      ["journal", "policy.json", "queue"])
  }

  func testABrokenPolicyIsReadWithItsRefusal() throws {
    try write("{", to: "policy.json")
    let read = try readPolicy(path: policyPath)
    XCTAssertEqual(read.text, "{")
    XCTAssertEqual(read.refusal?.key, "policy")
  }

  func testADataDirectoryOthersCanWriteIsRefused() throws {
    try FileManager.default.setAttributes([.posixPermissions: 0o770], ofItemAtPath: data.path)
    XCTAssertEqual(refusal(of: try status(dataDir: data.path, recent: 20)).key, "setup")
    XCTAssertEqual(refusal(of: try writePolicy(path: policyPath, text: Self.policy)).key, "setup")
  }

  func testADataDirectoryThatIsNotAbsoluteIsRefused() throws {
    for path in ["", "data"] {
      XCTAssertThrowsError(try ExplosiveSandboxCore.status(dataDir: path, recent: 1)) { error in
        guard case CoreError.Refused(let key, _) = error else { return XCTFail("\(error)") }
        XCTAssertEqual(key, "setup")
      }
    }
  }

  func testTheDataDirectoryIsAbsolute() throws {
    XCTAssertTrue(try dataDir().hasPrefix("/"))
  }
}
