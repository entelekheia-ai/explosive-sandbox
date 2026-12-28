// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

@MainActor final class CertificateModelTests: XCTestCase {
  private let verified = keptAnswer("verified")
  private let texts = CertificateTexts(about: "The parser", reading: "-- It holds")
  private func target() throws -> RunFolder { try XCTUnwrap(RunFolder(ShownRun(endedRun()))) }

  /// Class: each thing without which the command would refuse.
  func testARunThatWouldBeRefusedSaysWhy() {
    func obstacle(_ run: Run) -> String? { CertificateModel.obstacle(ShownRun(run)) }
    XCTAssertNil(obstacle(endedRun(ran(), verified)))
    let cases: [(Run, String)] = [
      (oneRun(entry(heldSince: "2026-12-10T14:03:12Z")), "not ended"),
      (endedRun(ran(), verified, verdict: "exit_nonzero", exitCode: 1), "exit code 0"),
      (endedRun(ran(), verified, verdict: "timeout"), "exit code 0"), (endedRun(), "own commit"),
      (endedRun(ran(), keptAnswer("differs")), "own commit"), (endedRun(ran(), keptAnswer("none") { $0.refusal = "x" }), "own commit"),
      (endedRun(ran(), nil, count: 1), "own commit"), (endedRun(ran(noAnswer: "The run was secure."), verified), "secure"),
      (endedRun(ran(project: nil), verified), "folder"),
    ]
    for (run, word) in cases { XCTAssertTrue(obstacle(run)?.contains(word) == true, "\(word): \(obstacle(run) ?? "")") }
  }

  func testTheTextsAreHeldToTheCommandsOwnLimits() {
    XCTAssertNil(texts.problem)
    XCTAssertNil(CertificateTexts(about: String(repeating: "é", count: 200), reading: String(repeating: "x", count: 1000)).problem)
    for (about, reading) in [
      ("", "x"), ("x", " "), (String(repeating: "x", count: 201), "x"), ("x", String(repeating: "x", count: 1001)),
      ("a\nb", "x"), ("x", "a\u{202e}b"), ("a\0b", "x"),
    ] {
      XCTAssertNotNil(CertificateTexts(about: about, reading: reading).problem, "\(about.prefix(9)) \(reading.prefix(9))")
    }
  }

  func testTheCommandIsGivenWhatWasTypedAndItsAnswerIsShown() throws {
    let standIn = try StandIn()
    let target = try target()
    func save(_ script: String, to folder: String? = nil, isOffline: Bool = false) -> CertificateModel.Outcome {
      CertificateModel.save(
        .init(target: target, texts: texts, folder: folder, isOffline: isOffline), standIn.command(script), dataDir: "/x y",
        within: 2)
    }
    let given = [
      "--data", "/x y", "certificate", "save", "--run", runName, "--repo", "/p/handbook", "--about=The parser",
      "--reading=-- It holds",
    ]
    let file = #"echo '{"certificate":{"file":"/r/a.json"}}'"#
    XCTAssertEqual(save(file), .saved(file: "/r/a.json", page: nil))
    XCTAssertEqual(standIn.log, given)
    XCTAssertEqual(
      save(#"echo '{"certificate":{"file":"/r/a.json","page":"full"}}'"#, to: "/other", isOffline: true),
      .saved(file: "/r/a.json", page: "full"))
    XCTAssertEqual(standIn.log, given + ["--to=/other", "--offline"])
    XCTAssertEqual(save(#"echo '{"certificate":{"none":"no such folder"}}'; exit 4"#), .refused("no such folder"))
    // An answer and an end that do not agree, and none at all.
    for script in ["\(file); exit 4", "", "echo no", "exec sleep 9", "kill -9 $$"] {
      guard case .refused(let why) = save(script) else { return XCTFail(script) }
      XCTAssertTrue(why.contains("not known"), why)
    }
  }

  func testItSavesOnceAtATimeKeepsWhatWasTypedOverARefusalAndSavesAgain() async throws {
    let target = try target()
    let gate = DispatchSemaphore(value: 0)
    let requests = Locked<[CertificateModel.Request]>([])
    let model = CertificateModel { request in
      requests.with { $0.append(request) }
      gate.wait()
      return requests.now.count == 1 ? .refused("why") : .saved(file: "/r/\(requests.now.count).json", page: nil)
    }
    await model.save(target, to: nil, isOffline: false)
    model.edit(target.run, texts)
    XCTAssertEqual(model.texts, [:], "the form is not open")
    model.open(target)
    await model.save(target, to: nil, isOffline: false)
    XCTAssertEqual(requests.now, [], "nothing was typed")
    model.edit(target.run, texts)
    let first = Task { await model.save(target, to: nil, isOffline: false) }
    await within(2, for: "the command") { requests.now.count == 1 }
    // Nothing changes while it works, nor is it asked twice.
    await model.save(target, to: "/other", isOffline: false)
    model.edit(target.run, CertificateTexts())
    model.open(target)
    model.close(target.run)
    XCTAssertEqual(model.states, [target.run: .saving])
    gate.signal()
    await first.value
    XCTAssertEqual(model.states, [target.run: .editing(refusal: "why")])
    XCTAssertEqual(model.texts, [target.run: texts])
    gate.signal()
    await model.save(target, to: "/other", isOffline: true)
    XCTAssertEqual(model.states, [target.run: .saved(file: "/r/2.json", page: nil)])
    XCTAssertEqual(requests.now.last, .init(target: target, texts: texts, folder: "/other", isOffline: true))
    // A second certificate of the run begins with nothing typed.
    XCTAssertEqual(model.texts, [:])
    model.open(target)
    model.edit(target.run, texts)
    gate.signal()
    await model.save(target, to: nil, isOffline: false)
    XCTAssertEqual(model.states, [target.run: .saved(file: "/r/3.json", page: nil)])
  }
}
