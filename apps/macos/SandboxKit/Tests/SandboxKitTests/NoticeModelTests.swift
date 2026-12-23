// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

@MainActor final class NoticeModelTests: XCTestCase {
  private final class Poster: NoticePoster {
    var posted: [Notice] = []
    var asked = 0
    var allows: Bool? = true
    var whileAsking: (() -> Void)?
    func ask() async -> Bool {
      asked += 1
      whileAsking?()
      return allows ?? false
    }
    func isAllowed() async -> Bool? { allows }
    func post(_ notice: Notice) { posted.append(notice) }
  }

  /// Preferences in memory: a suite of the system's leaves its file behind.
  private final class Preferences: UserDefaults {
    private var values: [String: Any] = [:]
    override func object(forKey key: String) -> Any? { values[key] }
    override func set(_ value: Any?, forKey key: String) { values[key] = value }
    override func set(_ value: Bool, forKey key: String) { values[key] = value }
    override func set(_ value: Int, forKey key: String) { values[key] = value }
    override func bool(forKey key: String) -> Bool { values[key] as? Bool ?? false }
    override func integer(forKey key: String) -> Int { values[key] as? Int ?? 0 }
  }

  private let poster = Poster()
  private let preferences = Preferences()

  private func model() -> NoticeModel { NoticeModel(poster: poster, preferences: preferences) }

  /// The journal so far, with one more run at its head.
  private var journal: [Entry] = []

  private func ended(_ time: String, took seconds: UInt64, id: String = "a") -> Status {
    let run = entry(id: id, endedAt: "2026-12-10T\(time)Z", verdict: "ok", durationMs: seconds * 1000)
    if journal.first != run { journal.insert(run, at: 0) }
    return emptyStatus(recent: journal)
  }

  func testNoRunGivesOneUntilItIsTurnedOnAndThenOnlyLongOnesThatEndLaterOnce() async {
    let model = model()
    XCTAssertFalse(model.isOn)
    XCTAssertEqual(model.thresholdMs, 60_000)
    model.saw(ended("14:01:00", took: 90))
    XCTAssertEqual(poster.asked, 0)

    await model.setOn(true)
    XCTAssertEqual(poster.asked, 1)
    model.saw(ended("14:01:00", took: 90))
    model.saw(ended("14:03:00", took: 60, id: "b"))
    XCTAssertEqual(poster.posted, [])
    model.saw(ended("14:03:00", took: 61, id: "c"))
    model.saw(ended("14:03:00", took: 61, id: "c"))
    XCTAssertEqual(poster.posted.map(\.id), ["c"])

    await model.setOn(false)
    model.saw(ended("14:04:00", took: 90, id: "d"))
    XCTAssertEqual(poster.posted.count, 1)
  }

  func testWhatWasChosenIsKeptAndOldRunsGiveNoneAtTheStart() async {
    let first = model()
    await first.setOn(true)
    first.setThreshold(10_000)
    let second = model()
    XCTAssertTrue(second.isOn)
    XCTAssertEqual(second.thresholdMs, 10_000)
    second.saw(ended("14:59:59", took: 90))
    XCTAssertEqual(poster.posted, [])
    second.saw(ended("15:00:01", took: 11, id: "b"))
    XCTAssertEqual(poster.posted.count, 1)
    XCTAssertEqual(poster.asked, 1)
  }

  func testALowerThresholdTellsNothingOfRunsThatEndedBefore() async {
    let model = model()
    await model.setOn(true)
    model.saw(emptyStatus())
    model.saw(ended("14:01:00", took: 30))
    model.setThreshold(10_000)
    model.saw(ended("14:01:00", took: 30))
    XCTAssertEqual(poster.posted, [])
    model.saw(ended("14:03:00", took: 30, id: "b"))
    XCTAssertEqual(poster.posted.count, 1)
  }

  /// macOS shows none before the person answered.
  func testARunThatEndsWhileThePersonIsAskedIsToldAfterAYesOnly() async {
    for allows in [true, false] {
      poster.allows = allows
      poster.posted = []
      journal = []
      preferences.set(false, forKey: "noticeOn")
      let model = model()
      model.saw(emptyStatus())
      poster.whileAsking = {
        model.saw(self.ended("14:01:00", took: 90))
        XCTAssertEqual(self.poster.posted, [])
      }
      await model.setOn(true)
      XCTAssertEqual(poster.posted.count, allows ? 1 : 0)
    }
  }

  func testThatMacOSSaysNoIsSaidAndSeenToChange() async {
    poster.allows = false
    let model = model()
    await model.refreshPermission()
    XCTAssertFalse(model.isRefused)
    await model.setOn(true)
    XCTAssertTrue(model.isOn && model.isRefused)
    poster.allows = true
    await model.refreshPermission()
    XCTAssertFalse(model.isRefused)
    poster.allows = false
    await model.refreshPermission()
    XCTAssertTrue(model.isRefused)
    await model.setOn(false)
    XCTAssertFalse(model.isRefused)
  }

  func testThePersonIsAskedWhenItIsOnAndNobodyWas() async {
    poster.allows = nil
    let off = model()
    await off.refreshPermission()
    XCTAssertEqual(poster.asked, 0)
    preferences.set(true, forKey: "noticeOn")
    let on = model()
    await on.refreshPermission()
    XCTAssertEqual(poster.asked, 1)
    XCTAssertTrue(on.isRefused)
  }

  func testAThresholdThatIsNoneIsTheDefault() {
    for odd in [-5, 0] {
      preferences.set(odd, forKey: "noticeThresholdMs")
      XCTAssertEqual(model().thresholdMs, 60_000)
    }
    preferences.set("x", forKey: "noticeThresholdMs")
    XCTAssertEqual(model().thresholdMs, 60_000)
  }
}
