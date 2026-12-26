// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

/// The model over reads and a watcher of the test's own.
@MainActor final class QueueModelTests: XCTestCase {
  /// Reads that wait for the test, and what was asked of them.
  private final class Reads: @unchecked Sendable {
    let asked = Locked<[UInt32]>([])
    let working = Locked((now: 0, most: 0))
    let gate = DispatchSemaphore(value: 0)
    let answer = Locked<Result<Status, any Error>>(.success(emptyStatus()))
    let isHeld: Bool
    init(held: Bool = false) { isHeld = held }

    func read(_ recent: UInt32) throws -> Status {
      XCTAssertFalse(Thread.isMainThread)
      asked.with { $0.append(recent) }
      working.with { $0 = ($0.now + 1, max($0.most, $0.now + 1)) }
      defer { working.with { $0.now -= 1 } }
      if isHeld { gate.wait() }
      return try answer.now.get()
    }
  }

  private var changed: (@Sendable () -> Void)?

  private func model(_ reads: Reads, floor: TimeInterval = 60, patience: TimeInterval = 60) -> QueueModel {
    let model = QueueModel(
      read: { try reads.read($0) },
      watch: { onChange in
        self.changed = onChange
        return NSObject()
      }, times: .init(floor: floor, patience: patience))
    model.start()
    return model
  }

  private func pause(_ seconds: Double) async { try? await Task.sleep(nanoseconds: UInt64(seconds * 1e9)) }

  func testChangesDuringAReadCauseOneMore() async {
    let reads = Reads(held: true)
    let model = model(reads)
    await within(2, for: "the first read") { reads.asked.now.count == 1 }
    XCTAssertEqual(model.state, .reading)
    for _ in 0..<20 { changed?() }
    await pause(0.1)
    XCTAssertEqual(reads.asked.now.count, 1)
    for _ in 0..<5 { reads.gate.signal() }
    await within(2, for: "the second read") { reads.asked.now.count == 2 }
    await pause(0.2)
    XCTAssertEqual(reads.asked.now.count, 2)
    XCTAssertEqual(reads.working.now.most, 1)
    XCTAssertEqual(model.state, .current(emptyStatus()))
  }

  func testItReadsTheRunsThatWhatIsOpenShows() async {
    let reads = Reads()
    let model = model(reads)
    func open(_ surface: QueueModel.Surface, _ isOpen: Bool, _ expected: [UInt32]) async {
      model.setOpen(surface, isOpen)
      await within(2, for: "\(expected)") { reads.asked.now == expected }
      await pause(0.05)
      XCTAssertEqual(reads.asked.now, expected)
    }
    await within(2, for: "the first read") { reads.asked.now == [100] }
    await open(.menu, true, [100, 100])
    await open(.menu, true, [100, 100])
    await open(.history, true, [100, 100, 250])
    await open(.menu, false, [100, 100, 250])
    await open(.history, false, [100, 100, 250])
    changed?()
    await within(2, for: "a read of the change") { reads.asked.now == [100, 100, 250, 100] }
  }

  func testACoveredWindowReadsOnlyChangesAndAllItsRuns() async {
    let reads = Reads()
    let model = model(reads, floor: 0.05)
    model.setOpen(.history, true)
    await within(2, for: "reads by the clock") { reads.asked.now.count >= 4 }
    model.setCovered(.history, true)
    await pause(0.1)
    let covered = reads.asked.now.count
    await pause(0.3)
    XCTAssertEqual(reads.asked.now.count, covered)
    changed?()
    await within(2, for: "a read of the change") { reads.asked.now.count == covered + 1 }
    XCTAssertEqual(reads.asked.now.last, 250)
    model.setCovered(.history, false)
    await within(2, for: "reads by the clock again") { reads.asked.now.count >= covered + 4 }
    // One that is closed while it is covered, and opened later, is not covered by itself.
    model.setCovered(.history, true)
    model.setOpen(.history, false)
    model.setCovered(.history, false)
    await pause(0.1)
    let closed = reads.asked.now.count
    await pause(0.2)
    XCTAssertEqual(reads.asked.now.count, closed)
  }

  func testItReadsByTheClockOnlyWhileSomethingIsOpen() async {
    let reads = Reads()
    let model = model(reads, floor: 0.05)
    await pause(0.4)
    XCTAssertEqual(reads.asked.now.count, 1)
    model.setOpen(.menu, true)
    await within(2, for: "reads by the clock") { reads.asked.now.count >= 5 }
    model.setOpen(.menu, false)
    await pause(0.1)
    let last = reads.asked.now.count
    await pause(0.4)
    XCTAssertEqual(reads.asked.now.count, last)
  }

  func testARefusalTakesThePlaceOfTheLastGoodState() async {
    let reads = Reads()
    let model = model(reads)
    await within(2, for: "a state") { model.state == .current(emptyStatus()) }
    reads.answer.with { $0 = .failure(CoreError.Refused(key: "policy", reason: "why")) }
    changed?()
    await within(2, for: "the refusal") { model.state == .refused(key: "policy", reason: "why") }
    reads.answer.with { $0 = .success(emptyStatus()) }
    changed?()
    await within(2, for: "the next state") { model.state == .current(emptyStatus()) }
  }

  func testAReadThatDoesNotAnswerIsSaidAndHoldsOneThread() async {
    let reads = Reads(held: true)
    let model = model(reads, floor: 0.02, patience: 0.2)
    reads.gate.signal()
    await within(2, for: "a state") { model.state == .current(emptyStatus()) }
    model.setOpen(.menu, true)
    await within(2, for: "the end of patience") {
      if case .unanswered = model.state { return true }
      return false
    }
    for _ in 0..<20 { changed?() }
    await pause(0.3)
    XCTAssertEqual(reads.asked.now.count, 2)
    XCTAssertEqual(reads.working.now.most, 1)
    for _ in 0..<200 { reads.gate.signal() }
    await within(2, for: "the answer") { model.state == .current(emptyStatus()) }
  }

  /// The answer and the end of patience both wait for a busy main thread, the answer first.
  func testAnAnswerInTimeIsNotTakenForNone() async {
    let model = QueueModel(
      read: { _ in
        Thread.sleep(forTimeInterval: 0.05)
        return emptyStatus()
      }, watch: { _ in nil }, times: .init(patience: 0.1))
    model.start()
    await Task.yield()
    usleep(400_000)
    await pause(0.2)
    XCTAssertEqual(model.state, .current(emptyStatus()))
  }

  func testTheModelGoesWhenNobodyHoldsIt() async {
    let reads = Reads()
    weak var gone: QueueModel?
    do {
      let model = model(reads, floor: 0.02)
      gone = model
      model.setOpen(.menu, true)
      await within(2, for: "reads") { reads.asked.now.count > 2 }
    }
    await within(2, for: "the end of the model") { gone == nil }
  }
}
