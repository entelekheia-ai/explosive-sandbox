// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

func ran(
  commit: String? = "2d00fbf0000000000000000000000000000000ab", others: UInt64? = 0, noAnswer: String? = nil,
  project: String? = "/p/handbook", packages: [PackageCounts] = [], declarations: [Declared] = []
) -> WhatRan {
  WhatRan(
    commit: commit, notTheCommits: others, noAnswer: noAnswer, project: project, files: 12, testFiles: 0,
    packages: packages, changed: Changes(created: 1, modified: 0, deleted: 1, isWhole: true), declarations: declarations)
}

func keptAnswer(_ result: String, _ change: (inout Answer) -> Void = { _ in }) -> Answer {
  var one = Answer(
    result: result, refusal: nil, at: "2026-12-27T10:00:00Z", by: "0.3.0", offline: false, offlineBecause: nil,
    commit: "2d00fbf0000000000000000000000000000000ab", summary: "", reasons: [], reasonsLeftOut: 0, vouched: [],
    managersLeftOut: 0, outsideLockfile: 0, excepted: 0, testFiles: 0)
  change(&one)
  return one
}

/// A run that ended with 0, with `standing` as the answer that stands, of `count` that are kept.
func endedRun(
  _ ran: WhatRan = ran(), _ standing: Answer? = nil, count: UInt64? = nil, verdict: String = "ok", exitCode: Int32 = 0
) -> Run {
  var ended = entry(endedAt: "2026-12-10T14:03:12Z", verdict: verdict)
  ended.exitCode = exitCode
  var run = oneRun(ended, stdout: "")
  run.whatRan = ran
  run.answers = Answers(standing: standing, count: count ?? (standing == nil ? 0 : 1))
  return run
}

@MainActor final class WhatRanTests: XCTestCase {
  private func shown(_ ran: WhatRan = ran(), _ standing: Answer? = nil, count: UInt64? = nil) throws -> ShownWhatRan {
    try XCTUnwrap(ShownWhatRan(endedRun(ran, standing, count: count)))
  }

  private func texts(_ one: ShownWhatRan) -> String {
    ([one.headline, one.detail, one.summary] + (one.facts + one.reasons + one.vouched).flatMap { [$0.name, $0.text] })
      .joined(separator: "\n")
  }

  /// Class: every state of a run but the one. The word is on the screen only for a kept answer that stands and says it.
  func testVerifiedIsSaidOnlyByAnAnswerThatStandsAndSaysIt() throws {
    let packages = [PackageCounts(manager: "npm", intact: 711, altered: 0, unconfirmed: 0, doubted: 0, loose: 0)]
    let cannot = "Its folder was in no git repository."
    let without: [(String, ShownWhatRan)] = [
      ("nobody asked", try shown(ran(packages: packages))),
      ("answers about other commits", try shown(ran(), nil, count: 3)),
      ("no commit", try shown(ran(commit: nil, noAnswer: cannot))),
      ("no commit, and answers about others", try shown(ran(commit: nil, noAnswer: cannot), nil, count: 1)),
      ("differs", try shown(ran(), keptAnswer("differs"))), ("unconfirmed", try shown(ran(), keptAnswer("unconfirmed"))),
      ("no answer", try shown(ran(), keptAnswer("none") { $0.refusal = "why" })),
      ("a word of a later version", try shown(ran(), keptAnswer("none") { $0.summary = "verified: all" })),
    ]
    for (name, one) in without {
      XCTAssertFalse(texts(one).contains("verified"), "\(name): \(texts(one))")
      XCTAssertFalse(one.isVerified || one.mark == .ok, name)
    }
    XCTAssertFalse(CertificateModel.obstacle(ShownRun(endedRun()))?.contains("verified") ?? true)
    let one = try shown(ran(), keptAnswer("verified"))
    XCTAssertEqual([one.headline, one.mark == .ok ? "ok" : ""], ["verified", "ok"])
    XCTAssertTrue(one.isVerified)
  }

  func testARunWithNoAnswerSaysWhy() throws {
    let cannot = "Its folder was in no git repository."
    let cases: [(ShownWhatRan, String, String)] = [
      (try shown(), "not checked yet", ""),
      (try shown(ran(commit: nil, noAnswer: cannot)), "cannot be checked", cannot),
      (try shown(ran(), nil, count: 2), "checked only against another commit", "No answer about its own commit is kept."),
      (
        try shown(ran(commit: nil, noAnswer: cannot), nil, count: 1), "checked only against another commit",
        "\(cannot) No answer about its own commit is kept."
      ),
      (try shown(ran(project: nil)), "cannot be checked", "The record does not say which folder ran."),
    ]
    for (one, headline, detail) in cases {
      XCTAssertEqual([one.headline, one.detail], [headline, detail])
      XCTAssertNil(one.mark)
    }
    XCTAssertTrue(try shown(ran(), keptAnswer("none") { $0.refusal = "the run was refused" }).detail.hasPrefix("the run was refused ("))
    XCTAssertNil(ShownWhatRan(oneRun(entry(heldSince: "2026-12-10T14:03:12Z"))))
  }

  /// The answer does not count them, so they are taken from the record of the run.
  func testFoldersThatWereLeftOutOfTheRunStandBesideTheWord() throws {
    var some = ran()
    some.unneeded = 2
    XCTAssertEqual(try shown(some, keptAnswer("verified")).headline, "verified · 2 folders left out")
    XCTAssertTrue(try shown(some).facts.contains { $0.name == "Left out" && $0.text.hasPrefix("2 folders") })
    XCTAssertFalse(try shown().facts.contains { $0.name == "Left out" })
  }

  func testWhatAnAnswerLetsThroughStandsBesideItsWord() throws {
    let one = try shown(
      ran(),
      keptAnswer("verified") {
        ($0.excepted, $0.testFiles, $0.outsideLockfile) = (2, 1, 3)
        ($0.offline, $0.offlineBecause) = (true, "policy")
      })
    XCTAssertEqual(
      one.headline,
      "verified · 2 files not checked · with 1 test file · 3 packages outside the lockfile · no registry asked, by the policy")
  }

  /// Class: a word of a later version, wherever one can be. It is shown by its name, in quotes, and never as something good.
  func testANameThatIsNotKnownIsShownWithANeutralMark() throws {
    let one = try shown(
      ran(packages: [PackageCounts(manager: "later-manager", intact: 3, altered: 0, unconfirmed: 0, doubted: 0, loose: 0)]),
      keptAnswer("unconfirmed") {
        $0.reasons = [Reason(why: "later-why", manager: "later-manager", count: 2, places: [Place(path: "src", count: 2)], placesLeftOut: 4)]
        $0.vouched = [
          Vouched(manager: "npm", steps: [Step(name: "attested", count: 5), Step(name: "locked", count: 1)], stepsLeftOut: 0),
          Vouched(manager: "later-manager", steps: [Step(name: "signed", count: 3)], stepsLeftOut: 2),
          Vouched(manager: "npm", steps: [Step(name: "contradicted", count: 1), Step(name: "attested", count: 1)], stepsLeftOut: 0),
        ]
        ($0.offline, $0.offlineBecause, $0.managersLeftOut, $0.reasonsLeftOut) = (true, "eclipse", 1, 4980)
      })
    XCTAssertEqual(one.reasons.map(\.text), ["2 later-manager “later-why”, in “src” (2), 4 more", "and 4980 more reasons"])
    XCTAssertEqual(one.reasons.map(\.mark), [.neutral, .neutral])
    XCTAssertEqual(
      one.vouched.map(\.text),
      [
        "5 “attested” · 1 locked by the lockfile alone", "3 signed by the registry · 2 more words", "1 contradicted · 1 “attested”",
        "and 1 more package managers",
      ])
    XCTAssertEqual(one.vouched.map(\.mark), [.neutral, .neutral, .error, .neutral])
    XCTAssertTrue(one.headline.hasSuffix("no registry asked: “eclipse”"))
    XCTAssertEqual(try shown(ran(packages: [PackageCounts(manager: "later-manager", intact: 3, altered: 0, unconfirmed: 0, doubted: 0, loose: 0)])).facts[2].mark, .neutral)
    var later = entry(verdict: "ok")
    later.answer = "attested"
    XCTAssertEqual(ShownWhatRan.result(of: later)?.mark, .neutral)
  }

  func testAManagerThatVerifyKnowsHasNoMark() throws {
    for name in ["npm", "cargo", "swift"] {
      let one = try shown(ran(packages: [PackageCounts(manager: name, intact: 3, altered: 0, unconfirmed: 0, doubted: 0, loose: 0)]))
      XCTAssertNil(one.facts[2].mark, name)
    }
  }

  func testRecordsThatWereNotLookedAtAreSaid() throws {
    let one = Declared(testedAt: "2026-12-10", file: "a.json")
    for declarations in [[], [one]] {
      var some = ran(declarations: declarations)
      XCTAssertFalse(try shown(some).facts.contains { $0.text.contains("not every record") })
      some.declarationsCut = true
      let last = try XCTUnwrap(try shown(some).facts.last)
      XCTAssertTrue(last.text.contains("not every record"), last.text)
      XCTAssertEqual(last.name, declarations.isEmpty ? "Certificate" : "")
    }
  }

  /// A path is of the project, and two places are not made of one.
  func testANameInQuotesCannotCloseThem() throws {
    let one = try shown(
      ran(),
      keptAnswer("unconfirmed") {
        $0.reasons = [Reason(why: "other-files", manager: nil, count: 1, places: [Place(path: "a” (1), “src", count: 1)], placesLeftOut: 0)]
      })
    let text = one.reasons[0].text
    XCTAssertEqual([text.count { $0 == "“" }, text.count { $0 == "”" }], [1, 1], text)
    XCTAssertTrue(text.contains("⟨U+201D⟩"), text)
  }

  /// Class: a record or an answer of a later form. What is not known is not left out, which would read as all being well.
  func testWhatALaterVersionWroteIsNotTakenInTodaysSense() throws {
    let unknown = try shown(ran(others: nil)).facts[0]
    XCTAssertEqual(try shown(ran(others: 0)).facts[0].text, "2d00fbf00000")
    XCTAssertEqual([unknown.text, unknown.mark == .neutral ? "neutral" : ""], ["2d00fbf00000, and what differs from it is not known", "neutral"])
    let packages = [PackageCounts(manager: "npm", intact: 3, altered: 0, unconfirmed: 0, doubted: 0, loose: 0)]
    let one = try shown(
      ran(packages: packages),
      keptAnswer("none") {
        $0.refusal = "a later version of explosive-sandbox answered"
        $0.vouched = [Vouched(manager: "npm", steps: [Step(name: "signed", count: 3)], stepsLeftOut: 0)]
      })
    XCTAssertEqual(one.vouched, [])
    XCTAssertTrue(one.facts.contains { $0.name == "npm packages" })
  }

  /// Class: each text that is of the project or of another's file.
  func testHostileTextIsCleanedAndCutWhereverItIs() throws {
    let bad = "a\u{202e}b\u{1b}[31m\nc" + String(repeating: "x", count: 5000)
    let one = try shown(
      ran(commit: bad, packages: [PackageCounts(manager: bad, intact: 1, altered: 0, unconfirmed: 0, doubted: 0, loose: 0)], declarations: [Declared(testedAt: bad, file: bad)]),
      keptAnswer("differs") {
        ($0.at, $0.by, $0.commit, $0.summary, $0.offline, $0.offlineBecause) = (bad, bad, bad, bad, true, bad)
        $0.reasons = [Reason(why: bad, manager: bad, count: 1, places: [Place(path: bad, count: 1)], placesLeftOut: 0)]
      })
    let all = texts(one)
    for scalar in ["\u{202e}", "\u{1b}"] { XCTAssertFalse(all.contains(scalar)) }
    XCTAssertLessThan(all.count, 2500)
    XCTAssertFalse(one.reasons[0].text.contains("\n") || one.detail.contains("\n") || one.summary.contains("\n"))
  }
}
