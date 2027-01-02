// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

private let other = "r1-0-20261210T140310123456789Z"

func oneRun(_ entry: Entry, stdout: String? = nil, argv: [String]? = nil) -> Run {
  Run(
    entry: entry, isLive: entry.heldSince != nil, isWaiting: false, argv: argv, argvCut: false, stdout: stdout.map { RunText(text: $0, whole: true) }, stderr: nil,
    changedFiles: [], changedFilesLeftOut: 0)
}

@MainActor final class RunModelTests: XCTestCase {
  private let answer = Locked<Result<Run?, any Error>>(.success(nil))
  private let asked = Locked<[String]>([])
  private let live = oneRun(entry(heldSince: "2026-12-10T14:03:12Z"))
  private let ended = oneRun(entry(endedAt: "2026-12-10T14:03:12Z", verdict: "ok"), stdout: "a\u{1b}[0m")

  private let answered = QueueState.current(emptyStatus())

  private func model(grace: TimeInterval = 0.3) -> RunModel {
    RunModel(
      read: { [answer, asked] name in
        XCTAssertFalse(Thread.isMainThread)
        asked.with { $0.append(name) }
        return try answer.now.get()
      }, times: .init(grace: grace, pause: 0.03))
  }

  private func pause(_ seconds: Double) async { try? await Task.sleep(nanoseconds: UInt64(seconds * 1e9)) }

  func testAnEndedRunIsReadOnceAndItsTextIsMadeVisible() async {
    answer.with { $0 = .success(ended) }
    let model = model()
    XCTAssertEqual(model.state, .none)
    model.select(runName)
    XCTAssertEqual(model.state, .loading)
    await within(2, for: "the run") { model.state == .found(ShownRun(ended)) }
    guard case .found(let shown) = model.state else { return XCTFail("not found") }
    XCTAssertEqual(shown.stdout?.text, "a␛[0m")
    XCTAssertFalse(shown.isLive)
    model.stateChanged(answered)
    model.select(runName)
    await pause(0.1)
    XCTAssertEqual(asked.now, [runName])
  }

  func testALiveRunIsReadAgainWhenTheStateChangesAndShowsItsEnd() async {
    answer.with { $0 = .success(live) }
    let model = model()
    model.select(runName)
    await within(2, for: "the live run") { model.state == .found(ShownRun(live)) }
    answer.with { $0 = .success(ended) }
    model.stateChanged(answered)
    await within(2, for: "the end") { model.state == .found(ShownRun(ended)) }
  }

  /// Between its slot and the journal a run is in neither.
  func testALiveRunThatIsNowhereStaysShownUntilItIsRecorded() async {
    answer.with { $0 = .success(live) }
    // A grace that no machine sees out while it is asked again, however slowly.
    let model = model(grace: 5)
    model.select(runName)
    await within(2, for: "the live run") { model.state == .found(ShownRun(live)) }
    answer.with { $0 = .success(nil) }
    model.stateChanged(answered)
    await within(2, for: "asked again") { asked.now.count > 3 }
    XCTAssertEqual(model.state, .found(ShownRun(live)))
    answer.with { $0 = .success(ended) }
    await within(2, for: "the end") { model.state == .found(ShownRun(ended)) }
  }

  func testALiveRunThatStaysNowhereIsGoneAndNotAskedForAgain() async {
    let model = model()
    model.select(runName, isLive: true)
    await pause(0.15)
    XCTAssertEqual(model.state, .loading)
    await within(2, for: "the end of patience") { model.state == .notFound(wasLive: true) }
    let before = asked.now.count
    model.stateChanged(answered)
    await pause(0.15)
    XCTAssertEqual(asked.now.count, before)
  }

  func testAnUnknownRunIsNotFoundAtOnceAndAskedForAgainWhenChosenAgain() async {
    let model = model(grace: 60)
    model.select(runName)
    await within(1, for: "not found") { model.state == .notFound(wasLive: false) }
    answer.with { $0 = .success(ended) }
    model.select(runName)
    await within(1, for: "the run") { model.state == .found(ShownRun(ended)) }
  }

  func testARunNotFoundIsReadAgainOnceTheListsHaveIt() async {
    let model = model()
    model.select(runName)
    await within(1, for: "not found") { model.state == .notFound(wasLive: false) }
    answer.with { $0 = .success(ended) }
    model.stateChanged(.current(emptyStatus(recent: [entry(localName: other)])))
    await pause(0.1)
    XCTAssertEqual(asked.now.count, 1)
    model.stateChanged(.current(emptyStatus(recent: [entry(localName: runName)])))
    await within(1, for: "the run") { model.state == .found(ShownRun(ended)) }
  }

  /// Class: the queue's lock is held by another process, over a live run that is shown and over one just chosen.
  func testNoRunIsShownAsLiveOrBeingReadWhileNothingAnswers() async {
    let gate = DispatchSemaphore(value: 0)
    let isStuck = Locked(false)
    let (live, ended) = (live, ended)
    let model = RunModel(
      read: { name in
        if isStuck.now { gate.wait() }
        return name == other || isStuck.now ? ended : live
      }, times: .init(patience: 0.2))
    model.select(runName)
    await within(2, for: "the live run") { model.state == .found(ShownRun(live)) }
    isStuck.with { $0 = true }
    model.stateChanged(.unanswered(since: Date()))
    XCTAssertEqual(model.state, .unanswered)
    model.select(other)
    XCTAssertEqual(model.state, .loading)
    await within(1, for: "the end of patience") { model.state == .unanswered }
    gate.signal()
    gate.signal()
    await within(1, for: "the run") { model.state == .found(ShownRun(ended)) }
    await pause(0.3)
    XCTAssertEqual(model.state, .found(ShownRun(ended)))
  }

  /// Class: patience that outlives what it waited for.
  func testPatienceEndsWithWhatItWaitedForAndBeginsWithEachRead() async {
    let gate = DispatchSemaphore(value: 0)
    let isStuck = Locked(true)
    let live = live
    let model = RunModel(
      read: { _ in
        if isStuck.now { gate.wait() }
        return live
      }, times: .init(patience: 0.2))
    model.select(runName)
    model.clear()
    await pause(0.4)
    XCTAssertEqual(model.state, .none)
    isStuck.with { $0 = false }
    gate.signal()
    model.select(runName)
    await within(2, for: "the live run") { model.state == .found(ShownRun(live)) }
    // The queue still answers when this read begins, and only then does the lock stay held.
    isStuck.with { $0 = true }
    model.stateChanged(answered)
    await within(1, for: "the end of patience") { model.state == .unanswered }
    gate.signal()
  }

  func testAnEndedRunStaysShownWhenAReadWasDueAfterIt() async {
    let gate = DispatchSemaphore(value: 0)
    let (count, live, ended) = (Locked(0), live, ended)
    let model = RunModel(
      read: { _ in
        count.with { $0 += 1 }
        if count.now == 1 { return live }
        gate.wait()
        return ended
      }, times: .init(patience: 0.2))
    model.select(runName)
    await within(2, for: "the live run") { model.state == .found(ShownRun(live)) }
    model.stateChanged(answered)
    model.stateChanged(answered)
    gate.signal()
    await within(2, for: "the end") { model.state == .found(ShownRun(ended)) }
    await pause(0.4)
    XCTAssertEqual(model.state, .found(ShownRun(ended)))
    XCTAssertEqual(count.now, 2)
    gate.signal()
  }

  /// Class: an answer that is kept meanwhile, as by a command in a terminal. The run's texts are read once.
  func testAnAnswerKeptMeanwhileIsShownWithoutAClick() async {
    let reads = Locked(0)
    let kept = Locked<Result<Answers, any Error>>(.success(Answers(standing: nil, count: 0)))
    let model = RunModel(
      read: { _ in
        reads.with { $0 += 1 }
        return endedRun()
      },
      ask: { id in
        XCTAssertEqual(id, "ref:folder:handbook")
        return try kept.now.get()
      })
    func headline() -> String? {
      if case .found(let run) = model.state { return run.whatRan?.headline }
      return nil
    }
    model.select(runName)
    await within(2, for: "the run") { headline() == "not checked yet" }
    kept.with { $0 = .success(Answers(standing: keptAnswer("verified"), count: 1)) }
    model.stateChanged(answered)
    await within(2, for: "the answer") { headline() == "verified" }
    // One that cannot be read says nothing, and one that stands before it takes its place.
    kept.with { $0 = .failure(CoreError.Refused(key: nil, reason: "locked")) }
    model.stateChanged(answered)
    await pause(0.1)
    XCTAssertEqual(headline(), "verified")
    kept.with { $0 = .success(Answers(standing: keptAnswer("differs"), count: 2)) }
    model.askAgain()
    model.askAgain()
    await within(2, for: "the next answer") { headline() == "differs" }
    XCTAssertEqual(reads.now, 1)
  }

  func testARunLetGoOfDoesNotComeBack() async {
    answer.with { $0 = .success(ended) }
    let model = model()
    model.select(runName)
    model.clear()
    await pause(0.1)
    XCTAssertEqual(model.state, .none)
    XCTAssertNil(model.selection)
  }

  func testARefusalIsSaidAndGoesWithTheNextChange() async {
    answer.with { $0 = .failure(CoreError.Refused(key: "setup", reason: "why")) }
    let model = model()
    model.select(runName)
    await within(2, for: "the refusal") { model.state == .refused(key: "setup", reason: "why") }
    answer.with { $0 = .success(ended) }
    model.stateChanged(answered)
    await within(2, for: "the run") { model.state == .found(ShownRun(ended)) }
  }

  /// Keys held down in the list: only the last run chosen is shown, and what is between is not all read.
  func testTheAnswerOfARunNoLongerChosenIsNotShown() async {
    let gate = DispatchSemaphore(value: 0)
    let names = Locked<[String]>([])
    let ended = ended
    let model = RunModel(read: { name in
      names.with { $0.append(name) }
      if name == runName { gate.wait() }
      return name == other ? ended : nil
    })
    var states: [RunState] = []
    let watching = model.$state.sink { states.append($0) }
    model.select(runName)
    await within(2, for: "the first read") { names.now == [runName] }
    for at in 2..<9 { model.select("r\(at)-0-20261210T140310123456789Z") }
    model.select(other)
    gate.signal()
    await within(2, for: "the last run") { model.state == .found(ShownRun(ended)) }
    XCTAssertEqual(names.now, [runName, other])
    XCTAssertFalse(states.contains(.notFound(wasLive: false)))
    watching.cancel()
    XCTAssertEqual(model.selection, other)
  }

  func testAMegabyteIsMadeReadyInLittleTime() {
    let start = Date()
    _ = ShownRun(oneRun(entry(verdict: "ok"), stdout: String(repeating: "x\u{1b}", count: 1 << 19)))
    XCTAssertLessThan(Date().timeIntervalSince(start), 1)
  }
}
