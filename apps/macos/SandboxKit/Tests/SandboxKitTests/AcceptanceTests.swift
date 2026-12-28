// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

/// The model over the real core, the real watcher and the binary `cargo build` wrote.
@MainActor final class AcceptanceTests: XCTestCase {
  private var data: DataDirectory!
  private var started: [Process] = []

  override func setUp() async throws { data = try DataDirectory() }

  override func tearDown() async throws {
    for process in started where process.isRunning { process.terminate() }
    started = []
    data = nil
  }

  /// A model over `data` that counts its reads.
  private func counted(_ reads: Locked<Int>, patience: TimeInterval = 5) -> QueueModel {
    let path = data.path
    return QueueModel(
      read: { recent in
        reads.with { $0 += 1 }
        return try ExplosiveSandboxCore.status(dataDir: path, recent: recent)
      }, watch: QueueModel.watch(dataDir: path), times: .init(patience: patience))
  }

  private func hold(_ milliseconds: Int) throws {
    started.append(
      try data.binary([
        "queue-hold", "--dir", data.path + "/queue", "--budget-mib", "4096", "--max-concurrent", "2",
        "--ceiling-mib", "512", "--hold-ms", "\(milliseconds)",
      ]))
  }

  /// A run the policy refuses: it needs no backend, and is recorded as any that ended.
  private func refusedRun() throws {
    started.append(
      try data.binary(
        ["run", "--spec", "-"],
        input: #"{"argv":["true"],"files":{"a":"b"},"limits":{"memoryMiB":9999}}"#))
  }

  private func status(of model: QueueModel) -> Status? {
    if case .current(let status) = model.state { return status }
    return nil
  }

  /// With nothing open, so only the watcher can tell, and neither directory there at the start.
  func testAHolderAndAnEndedRunShowInDirectoriesThatAppearLater() async throws {
    let model = QueueModel(dataDir: data.path)
    model.start()
    await within(2, for: "a first state") { status(of: model) != nil }
    XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: data.path), ["policy.json"])

    try hold(1500)
    let shown = await within(2, for: "the holder") { status(of: model)?.holders.count == 1 }
    XCTAssertEqual(status(of: model)?.holders.first?.ceilingMib, 512)
    XCTAssertEqual(status(of: model)?.waiters, [])
    let freed = await within(4, for: "the slot let go of") { status(of: model)?.holders.isEmpty == true }

    try refusedRun()
    let ended = await within(2, for: "the run that ended") { status(of: model)?.recent.count == 1 }
    XCTAssertEqual(status(of: model)?.recent.first?.verdict, "refused")
    print("holder after \(shown) s, let go after \(freed) s, ended run after \(ended) s")
  }

  func testAKilledHolderGoes() async throws {
    let model = QueueModel(dataDir: data.path)
    model.start()
    try hold(60_000)
    await within(2, for: "the holder") { status(of: model)?.holders.count == 1 }
    let holder = try XCTUnwrap(started.last)
    kill(holder.processIdentifier, SIGKILL)
    await within(2, for: "the slot of a killed process") { status(of: model)?.holders.isEmpty == true }
  }

  func testNothingIsReadWhileNothingChangesAndNothingIsOpen() async throws {
    let reads = Locked(0)
    let model = counted(reads)
    model.start()
    try hold(60_000)
    try refusedRun()
    await within(3, for: "both") {
      status(of: model)?.holders.count == 1 && status(of: model)?.recent.count == 1
    }
    model.setOpen(.menu, true)
    try await Task.sleep(nanoseconds: 1_000_000_000)
    model.setOpen(.menu, false)
    try await Task.sleep(nanoseconds: 500_000_000)
    let before = reads.now
    XCTAssertGreaterThan(before, 1)
    try await Task.sleep(nanoseconds: 10_000_000_000)
    XCTAssertEqual(reads.now, before)
  }

  /// The core makes the queue's lock file when it is missing, which is the one thing a read writes.
  func testAReadDoesNotHearOfItself() async throws {
    let reads = Locked(0)
    let model = counted(reads)
    model.start()
    try data.shell("mkdir -m 700 queue; umask 077; : > queue/queue.lock").waitUntilExit()
    await within(2, for: "a read of the queue") { reads.now >= 2 }
    try await Task.sleep(nanoseconds: 1_000_000_000)
    let before = reads.now
    try data.shell("rm queue/queue.lock").waitUntilExit()
    await within(2, for: "a read of the change") { reads.now > before }
    try await Task.sleep(nanoseconds: 1_000_000_000)
    XCTAssertTrue(FileManager.default.fileExists(atPath: data.path + "/queue/queue.lock"))
    XCTAssertEqual(reads.now, before + 1)
    withExtendedLifetime(model) {}
  }

  func testAWriteElsewhereInTheDataDirectoryCausesNoRead() async throws {
    let reads = Locked(0)
    let model = counted(reads)
    model.start()
    try data.shell("mkdir -m 700 queue journal; echo > queue/other").waitUntilExit()
    await within(2, for: "a file in the queue") { reads.now >= 2 }
    try await Task.sleep(nanoseconds: 500_000_000)
    let before = reads.now
    try data.shell("mkdir runs queue-old usage; echo > usage/a.json; for i in 1 2 3 4 5; do echo $i > runs/$i; echo > queue-old/$i; done")
      .waitUntilExit()
    try await Task.sleep(nanoseconds: 1_000_000_000)
    XCTAssertEqual(reads.now, before)
    withExtendedLifetime(model) {}
  }

  /// The core waits for the queue's lock with no limit.
  func testAQueueSomeoneLockedIsSaidNotToAnswer() async throws {
    try data.shell("mkdir -m 700 queue; umask 077; : > queue/queue.lock").waitUntilExit()
    let reads = Locked(0)
    let model = counted(reads, patience: 0.5)
    model.start()
    await within(2, for: "a first state") { status(of: model) != nil }

    let lock = open(data.path + "/queue/queue.lock", O_RDWR)
    XCTAssertEqual(flock(lock, LOCK_EX | LOCK_NB), 0)
    let before = reads.now
    model.setOpen(.menu, true)
    await within(2, for: "the end of patience") {
      if case .unanswered = model.state { return true }
      return false
    }
    try await Task.sleep(nanoseconds: 3_000_000_000)
    XCTAssertEqual(reads.now, before + 1)
    close(lock)
    await within(2, for: "the state after the lock") { status(of: model) != nil }
  }

  func testADataDirectoryOthersCanWriteIsARefusal() async throws {
    try data.shell("chmod 770 .").waitUntilExit()
    let model = QueueModel(dataDir: data.path)
    model.start()
    await within(2, for: "the refusal") {
      if case .refused("setup", let reason) = model.state { return !reason.isEmpty }
      return false
    }
  }
}
