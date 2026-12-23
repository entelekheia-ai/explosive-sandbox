// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation
import XCTest

@testable import SandboxKit

let runName = "r4242-0-20261210T140310123456789Z"

/// An entry with the fields a test names; everything else is absent.
func entry(
  id: String? = "ref:folder:handbook", project: String? = "handbook", localName: String? = runName,
  backend: String? = nil, containerName: String? = nil, unnamed: String? = nil,
  heldSince: String? = nil, timeoutMs: UInt64? = nil, startedAt: String? = nil, endedAt: String? = nil,
  verdict: String? = nil, refusalReason: String? = nil, durationMs: UInt64? = nil, elapsedMs: UInt64? = nil
) -> Entry {
  Entry(
    project: project, elapsedMs: elapsedMs, clipped: false, omitted: nil, neverStored: nil, id: id, dataJson: nil,
    localName: localName, backend: backend, containerName: containerName, entry: nil, unnamed: unnamed,
    ceilingMib: nil, heldSince: heldSince, timeoutMs: timeoutMs, startedAt: startedAt, endedAt: endedAt,
    argv: ["secret-command"], verdict: verdict, interruption: nil, refusalKey: nil,
    refusalReason: refusalReason, exitCode: nil, signal: nil, peakMib: nil, diskPeakMib: nil,
    durationMs: durationMs, queuedMs: nil, enforced: nil)
}

func emptyStatus(
  takenAt: String = "2026-12-10T14:03:12Z", holders: [Entry] = [], waiters: [Entry] = [], recent: [Entry] = []
) -> Status {
  Status(
    formatVersion: 1, takenAt: takenAt,
    budget: Budget(memoryBudgetMib: 4096, maxConcurrent: 2, heldMib: 0), holders: holders, waiters: waiters,
    recent: recent)
}

/// A value several threads change.
final class Locked<Value>: @unchecked Sendable {
  private let lock = NSLock()
  private var value: Value
  init(_ value: Value) { self.value = value }
  @discardableResult func with<T>(_ body: (inout Value) -> T) -> T {
    lock.lock()
    defer { lock.unlock() }
    return body(&value)
  }
  var now: Value { with { $0 } }
}

/// Waits until `isTrue`, looking often, and says how many seconds it took; fails the test after `seconds`.
@MainActor @discardableResult
func within(
  _ seconds: TimeInterval, for what: String, line: UInt = #line, until isTrue: @MainActor () -> Bool
) async -> TimeInterval {
  let start = Date()
  while !isTrue() {
    if Date().timeIntervalSince(start) > seconds {
      XCTFail("not within \(seconds) s: \(what)", line: line)
      break
    }
    try? await Task.sleep(nanoseconds: 10_000_000)
  }
  return Date().timeIntervalSince(start)
}

/// A data directory of its own, with a policy and nothing else.
final class DataDirectory {
  let path: String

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

  init() throws {
    // Under /var, a link: the watcher has to cope with it.
    path = FileManager.default.temporaryDirectory.appendingPathComponent("sandbox-kit-\(UUID().uuidString)").path
    try FileManager.default.createDirectory(
      atPath: path, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    try Data(Self.policy.utf8).write(to: URL(fileURLWithPath: path + "/policy.json"))
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: path + "/policy.json")
  }

  deinit { try? FileManager.default.removeItem(atPath: path) }

  /// Starts a shell script in another process: the watcher does not report what this one writes.
  @discardableResult func shell(_ script: String) throws -> Process {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/bin/sh")
    process.arguments = ["-c", script]
    process.currentDirectoryURL = URL(fileURLWithPath: path)
    try process.run()
    return process
  }

  /// Starts the binary `cargo build` wrote, over this directory. Skips the test when there is none.
  func binary(_ arguments: [String], input: String = "") throws -> Process {
    var root = URL(fileURLWithPath: #filePath)
    for _ in 0..<6 { root.deleteLastPathComponent() }
    let program = root.appendingPathComponent("target/debug/explosive-sandbox")
    guard FileManager.default.isExecutableFile(atPath: program.path) else {
      throw XCTSkip("needs the binary: run cargo build")
    }
    let process = Process()
    process.executableURL = program
    process.arguments = ["--data", path] + arguments
    let pipe = Pipe()
    process.standardInput = pipe
    process.standardOutput = FileHandle.nullDevice
    process.standardError = FileHandle.nullDevice
    try process.run()
    pipe.fileHandleForWriting.write(Data(input.utf8))
    try pipe.fileHandleForWriting.close()
    return process
  }
}

/// Preferences in memory: a suite of the system's leaves its file behind.
final class Preferences: UserDefaults {
  private var values: [String: Any] = [:]
  override func object(forKey key: String) -> Any? { values[key] }
  override func set(_ value: Any?, forKey key: String) { values[key] = value }
  override func set(_ value: Bool, forKey key: String) { values[key] = value }
  override func set(_ value: Int, forKey key: String) { values[key] = value }
  override func bool(forKey key: String) -> Bool { values[key] as? Bool ?? false }
  override func integer(forKey key: String) -> Int { values[key] as? Int ?? 0 }
}
