// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

final class NoticeTests: XCTestCase {
  private let moment = Date(timeIntervalSince1970: 1_765_375_440)  // 2025-12-10T14:04:00Z
  private let after = "2025-12-10T14:04:01Z"

  private func due(_ runs: Entry..., since: Date?? = .none, told: Set<String> = []) -> [String] {
    Notice.due(in: runs, since: since ?? moment, told: told).map(\.id)
  }

  func testItIsOffUntilTurnedOnAndCountsFromTheLaterMoment() {
    XCTAssertNil(Notice.moment(appStartedAt: moment, turnedOnAt: nil))
    let later = moment.addingTimeInterval(5)
    XCTAssertEqual(Notice.moment(appStartedAt: moment, turnedOnAt: later), later)
    XCTAssertEqual(Notice.moment(appStartedAt: later, turnedOnAt: moment), later)
    XCTAssertEqual(due(entry(endedAt: after, verdict: "ok", durationMs: 90_000), since: .some(nil)), [])
  }

  func testOnlyARunLongerThanTheThreshold() {
    XCTAssertEqual(Notice.defaultThresholdMs, 60_000)
    for (ms, isDue) in [(nil, false), (0, false), (59_999, false), (60_000, false), (60_001, true), (.max, true)]
      as [(UInt64?, Bool)]
    {
      XCTAssertEqual(due(entry(endedAt: after, verdict: "ok", durationMs: ms)).isEmpty, !isDue, "\(ms ?? 0)")
    }
  }

  func testOnlyARunThatEndedAfterTheMoment() {
    for (ended, isDue) in [
      (nil, false), ("", false), ("2025-12-10T14:03:59.999999999Z", false), ("2025-12-10T14:04:00Z", false),
      ("2025-12-10T14:04:00.1Z", true), (after, true),
    ] as [(String?, Bool)] {
      XCTAssertEqual(due(entry(endedAt: ended, verdict: "ok", durationMs: 90_000)).isEmpty, !isDue, ended ?? "nil")
    }
  }

  func testEachRunOnceWhateverItsVerdictOldestFirst() {
    let runs = ["ok", "timeout", "a_later_verdict"].enumerated().map { at, verdict in
      entry(id: "\(at)", endedAt: after, verdict: verdict, durationMs: 90_000)
    }
    XCTAssertEqual(due(runs[0], runs[1], runs[2]), ["2", "1", "0"])
    XCTAssertEqual(due(runs[0], runs[1], runs[2], told: ["1", "2"]), ["0"])
    XCTAssertEqual(due(runs[0], runs[0]), ["0"])
    XCTAssertEqual(due(entry(id: nil, endedAt: after, durationMs: 90_000)), [])
  }

  func testTheTextIsPlainAndHoldsNoOutputCommandOrReason() throws {
    let run = entry(
      project: "hand\u{202e}book\n", localName: "../x", endedAt: after, verdict: "timeout",
      refusalReason: "secret-reason", durationMs: 240_000)
    let notice = try XCTUnwrap(Notice.due(in: [run], since: moment, told: []).first)
    XCTAssertEqual(notice.title, "hand book")
    XCTAssertEqual(notice.body, "timeout · 4 min")
    XCTAssertNil(notice.localName)
  }
}
