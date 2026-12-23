// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

final class NoticeTests: XCTestCase {
  private let after = "2025-12-10T14:04:01Z"

  private func due(_ runs: Entry..., seen: Set<String>? = []) -> [String] {
    Notice.due(in: runs, seen: seen).map(\.id)
  }

  func testOnlyARunLongerThanTheThreshold() {
    XCTAssertEqual(Notice.defaultThresholdMs, 60_000)
    for (ms, isDue) in [(nil, false), (0, false), (59_999, false), (60_000, false), (60_001, true), (.max, true)]
      as [(UInt64?, Bool)]
    {
      XCTAssertEqual(due(entry(endedAt: after, verdict: "ok", durationMs: ms)).isEmpty, !isDue, "\(ms ?? 0)")
    }
  }

  /// Class: what the read before had, and what the clock said.
  func testOnlyTheRunsThatCameSinceTheReadBefore() {
    func run(_ id: String?, _ ended: String? = nil) -> Entry {
      entry(id: id, endedAt: ended ?? after, verdict: "ok", durationMs: 90_000)
    }
    XCTAssertEqual(due(run("a"), seen: nil), [], "the first read")
    // The older ones are there because more runs were asked for.
    XCTAssertEqual(due(run("c"), run("b"), run("a"), run("older"), seen: ["b", "a"]), ["c"])
    XCTAssertEqual(due(run("c"), run(nil), run("b"), run("a"), seen: ["a"]), ["b", "c"])
    // The clock was set back between the two.
    XCTAssertEqual(due(run("b", "2025-12-10T13:00:00Z"), run("a"), seen: ["a"]), ["b"])
    XCTAssertEqual(due(run("b"), run("a"), seen: ["gone"]), ["a", "b"], "more came than a read gives")
  }

  func testEachRunOnceWhateverItsVerdictOldestFirst() {
    let runs = ["ok", "timeout", "a_later_verdict"].enumerated().map { at, verdict in
      entry(id: "\(at)", endedAt: after, verdict: verdict, durationMs: 90_000)
    }
    XCTAssertEqual(due(runs[0], runs[1], runs[2]), ["2", "1", "0"])
    XCTAssertEqual(due(runs[0], runs[1], runs[2], seen: ["1", "2"]), ["0"])
    XCTAssertEqual(due(runs[0], runs[0]), ["0"])
    XCTAssertEqual(due(entry(id: nil, endedAt: after, durationMs: 90_000)), [])
  }

  func testTheTextIsPlainAndHoldsNoOutputCommandOrReason() throws {
    let run = entry(
      project: "hand\u{202e}book\n", localName: "../x", endedAt: after, verdict: "timeout",
      refusalReason: "secret-reason", durationMs: 240_000)
    let notice = try XCTUnwrap(Notice.due(in: [run], seen: []).first)
    XCTAssertEqual(notice.title, "hand book")
    XCTAssertEqual(notice.body, "timeout · 4 min")
    XCTAssertNil(notice.localName)
  }
}
