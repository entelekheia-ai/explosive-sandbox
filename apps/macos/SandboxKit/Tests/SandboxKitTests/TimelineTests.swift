// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

final class TimelineTests: XCTestCase {
  private let now = Shown.moment("2026-12-10T14:30:00Z")!

  /// The moment `minutes` after 14:00, where the half hour begins.
  private func at(_ minutes: Double) -> String {
    let format = ISO8601DateFormatter()
    return format.string(from: now.addingTimeInterval((minutes - 30) * 60))
  }

  private func ended(_ end: Double, took: Double?, verdict: String? = "ok", name: Int) -> Entry {
    entry(
      localName: "r\(name)-0-20261210T140310123456789Z", endedAt: at(end), verdict: verdict,
      durationMs: took.map { UInt64($0 * 60_000) })
  }

  private func bars(_ recent: [Entry], holders: [Entry] = [], range: TimelineRange = .halfHour) -> [TimelineBar] {
    Timeline.bars(of: emptyStatus(holders: holders, recent: recent), now: now, range: range)
  }

  private func assertPlaces(
    _ bars: [TimelineBar], _ expected: [(Double, Double)], line: UInt = #line
  ) {
    XCTAssertEqual(bars.count, expected.count, line: line)
    for (bar, place) in zip(bars, expected) {
      XCTAssertEqual(bar.start, place.0, accuracy: 1e-6, line: line)
      XCTAssertEqual(bar.end, place.1, accuracy: 1e-6, line: line)
    }
  }

  func testAnEndedRunGoesFromItsEndMinusItsDurationToItsEnd() {
    let bars = bars([ended(15, took: 3, verdict: "oom", name: 1)])
    assertPlaces(bars, [(0.4, 0.5)])
    XCTAssertEqual(bars[0].mark, .error)
    XCTAssertFalse(bars[0].isLive)
    XCTAssertEqual(bars[0].label, "handbook · oom · 3 min")
    assertPlaces(self.bars([ended(15, took: 3, name: 1)], range: .twoHours), [(0.85, 0.875)])
  }

  func testALiveRunGoesFromItsCommandElseItsSlotToNow() {
    let holders = [
      entry(localName: "r1-0-20261210T140310123456789Z", heldSince: at(3), startedAt: at(6)),
      entry(localName: "r2-0-20261210T140310123456789Z", heldSince: at(9)),
      entry(localName: "r3-0-20261210T140310123456789Z", heldSince: nil),
      entry(localName: "r4-0-20261210T140310123456789Z", heldSince: "odd"),
      entry(localName: "r5-0-20261210T140310123456789Z", heldSince: at(35)),
    ]
    let bars = bars([], holders: holders)
    assertPlaces(bars, [(0.2, 1), (0.3, 1), (1, 1)])
    XCTAssertTrue(bars.allSatisfy(\.isLive))
    XCTAssertEqual(bars[0].label, "handbook · running")
    XCTAssertEqual(bars[1].label, "handbook · holding a slot")
    XCTAssertEqual(bars.map(\.hasCommand), [true, false, false])
  }

  func testARunThatNeverRanOrHasNoDurationIsAMarkAtItsEnd() {
    let bars = bars([
      ended(15, took: 1, verdict: "refused", name: 1), ended(18, took: nil, verdict: "later", name: 2),
    ])
    assertPlaces(bars, [(0.5, 0.5), (0.6, 0.6)])
  }

  func testWhatIsOutsideTheRangeIsCutOrNotDrawn() {
    assertPlaces(
      bars([
        ended(-1, took: 5, name: 1), ended(3, took: 60, name: 2), ended(40, took: 13, name: 3),
        entry(endedAt: nil, verdict: "ok", durationMs: 60_000), entry(endedAt: "odd", durationMs: 1),
        entry(endedAt: at(20), durationMs: .max),
      ]), [(0, 2.0 / 3), (0, 0.1), (17.0 / 30, 1)])
  }

  func testRunsThatOverlapHaveRowsOfTheirOwnAndThePastOfSixIsInTheLast() {
    // One after the other, touching: one row.
    XCTAssertEqual(bars([ended(6, took: 2, name: 1), ended(4, took: 2, name: 2)]).map(\.row), [0, 0])
    let many = (0..<9).map { ended(20 + Double($0) / 10, took: 10, name: $0) }
    XCTAssertEqual(bars(many).map(\.row), [0, 1, 2, 3, 4, 5, 5, 5, 5])
    // A row that is free again is used again.
    let mixed = [ended(10, took: 9, name: 1), ended(5, took: 3, name: 2), ended(9, took: 3, name: 3)]
    XCTAssertEqual(bars(mixed).map(\.row), [0, 1, 1])
  }

  func testEachBarHasAnIdentifierOfItsOwnWhateverTheEntriesSay() {
    let bars = bars([ended(5, took: 1, name: 1), ended(9, took: 1, name: 1), entry(localName: "../x", endedAt: at(3))])
    XCTAssertEqual(Set(bars.map(\.id)).count, 3)
    XCTAssertEqual(bars.map { $0.localName == nil }, [true, false, false])
  }

  func testAStepIsNeverAheadNorMoreThanA720thBehind() {
    for range in TimelineRange.allCases {
      let step = Double(range.rawValue) / 720
      for passed in [0, 0.4, 1, 59.9, 3601] {
        let moment = now.addingTimeInterval(passed)
        let behind = moment.timeIntervalSince(range.step(moment))
        XCTAssertGreaterThanOrEqual(behind, 0)
        XCTAssertLessThan(behind, step)
        XCTAssertEqual(range.step(range.step(moment).addingTimeInterval(step / 2)), range.step(moment))
      }
    }
  }

  func testLabelsArePlain() {
    let bars = bars([entry(project: "a\u{202e}b\n", endedAt: at(3), verdict: "x\u{1b}y")])
    XCTAssertEqual(bars.first?.label, "a b · x y")
  }

  /// It is computed again as time passes, on the main thread.
  func testTwoHundredAndFiftyRunsTakeLittle() {
    let runs = (0..<250).map { ended(Double($0) / 10, took: 1, name: $0) }
    let start = Date()
    XCTAssertEqual(bars(runs).count, 250)
    let took = Date().timeIntervalSince(start)
    print("250 bars in \(took * 1000) ms")
    XCTAssertLessThan(took, 0.25)
  }
}

final class RunRowTests: XCTestCase {
  func testRowsHaveIdentifiersOfTheirOwnAndOnlyARunsNameOpensOne() {
    let lists = RunRow.Lists(
      emptyStatus(
        holders: [entry(), entry(id: nil, localName: nil)],
        waiters: [
          entry(id: "short", localName: "x", elapsedMs: 5), entry(id: "long", localName: "running#1", elapsedMs: 60),
        ],
        recent: [entry(verdict: "ok"), entry(verdict: "oom")]))
    XCTAssertEqual(lists.all.count, 6)
    XCTAssertEqual(Set(lists.all.map(\.id)).count, 6)
    XCTAssertEqual(lists.running[0].id, runName)
    XCTAssertEqual(lists.waiting.map(\.entry.id), ["long", "short"])
    XCTAssertEqual(lists.all.map(\.localName), [runName, nil, nil, nil, runName, runName])
  }
}
