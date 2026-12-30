// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation
import SandboxKit

/// Made-up runs, all at the same moment.
enum Samples {
  static let now = ISO8601DateFormatter().date(from: "2026-12-10T14:30:00Z")!
  static let hostile = "bad\u{202e}name\u{1b}[31m\n**x** [y](https://a.example) %@"
  static let long = "a-project-with-a-very-long-name-that-no-menu-and-no-list-has-the-room-for"

  static func time(_ secondsAgo: Double) -> String {
    ISO8601DateFormatter().string(from: now.addingTimeInterval(-secondsAgo))
  }

  static func name(_ at: Int) -> String { "r\(4200 + at)-0-20261210T143000000000000Z" }

  static func entry(
    _ at: Int, _ project: String?, elapsed: UInt64? = nil, clipped: Bool = false, neverStored: Omitted? = nil,
    backend: String = "apple-container", unnamed: String? = nil, ceiling: UInt64? = nil, held: Double? = nil,
    timeout: UInt64? = nil, started: Double? = nil, ended: Double? = nil, argv: [String]? = nil,
    verdict: String? = nil, interruption: String? = nil, refusalKey: String? = nil, refusalReason: String? = nil,
    exitCode: Int32? = nil, signal: Int32? = nil, peak: UInt64? = nil, took: UInt64? = nil
  ) -> Entry {
    let isEnded = verdict != nil
    return Entry(
      project: project, elapsedMs: elapsed, clipped: clipped, omitted: nil, neverStored: neverStored,
      id: "ref:folder:\(at)", dataJson: nil, localName: name(at), backend: backend,
      containerName: backend == "apple-container" ? "es-\(name(at))" : nil, entry: at % 2 == 0 ? "cli" : "mcp",
      unnamed: unnamed, ceilingMib: ceiling, heldSince: held.map(time), timeoutMs: timeout,
      startedAt: started.map(time), endedAt: ended.map(time), argv: argv, verdict: verdict,
      interruption: interruption, refusalKey: refusalKey, refusalReason: refusalReason, exitCode: exitCode,
      signal: signal, peakMib: peak, diskPeakMib: peak.map { $0 / 16 }, durationMs: took,
      queuedMs: isEnded ? 1200 : nil, enforced: isEnded ? enforced(backend) : nil)
  }

  static func enforced(_ backend: String) -> [Enforcement] {
    let isNative = backend == "macos-native"
    return [
      ("disk", "soft"), ("filesystem", isNative ? "best-effort" : "clone"), ("memory", isNative ? "soft" : "hard"),
      ("network", isNative ? "best-effort" : "blocked"), ("pids", isNative ? "best-effort" : "hard"),
      ("tree", isNative ? "best-effort" : "contained"),
    ].map { Enforcement(name: $0.0, value: $0.1) }
  }

  static let running = [
    using(212, 341, entry(1, "handbook", elapsed: 162_000, ceiling: 512, held: 160, timeout: 300_000, started: 154)),
    entry(2, long, elapsed: 9000, backend: "macos-native", ceiling: 1024, held: 8, timeout: 60_000),
  ]
  /// A slot that `queue-hold` holds, or a run of version 0.2.
  static let reserved = entry(4, "unreadable-spec", elapsed: 41_000, unnamed: "unreadable-spec", ceiling: 512, held: 41)
  static let waiting = [waits(.memory, entry(3, "storefront", elapsed: 41_000, ceiling: 512, timeout: 60_000))]

  static func using(_ memory: UInt64, _ host: UInt64, _ entry: Entry) -> Entry {
    var entry = entry
    entry.usage = Usage(memoryMib: memory, hostMib: host, at: time(1))
    return entry
  }

  static func waits(_ what: WaitsFor, _ entry: Entry) -> Entry {
    var entry = entry
    entry.waitsFor = what
    return entry
  }

  static let ended: [Entry] = zip(
    sampled, ["verified", "differs", "unconfirmed", nil, "none", "a-later-word", nil, "verified", nil, nil]
  ).map { entry, answer in
    var entry = entry
    entry.answer = answer
    return entry
  }

  private static let sampled: [Entry] = [
    entry(
      10, "handbook", ended: 70, argv: ["cargo", "test", "--workspace"], verdict: "ok", exitCode: 0, peak: 212,
      took: 48_000),
    entry(
      11, "storefront", ended: 190, argv: ["sh", "-c", "npm ci && npm test"], verdict: "exit_nonzero", exitCode: 1,
      peak: 388, took: 95_000),
    entry(
      12, long, clipped: true, ended: 260, argv: ["python3", "-c", String(repeating: "print('a line'); ", count: 40)],
      verdict: "oom", signal: 9, peak: 512, took: 300_000),
    entry(
      13, "handbook", ended: 420, argv: ["make"], verdict: "refused", refusalKey: "memoryMiB.max",
      refusalReason: "memoryMiB 9999 is over the policy's limit of 2048", took: 0),
    entry(
      14, "secrets",
      neverStored: Omitted(stdoutBytes: 20_480, stderrBytes: 312, changedFiles: 2, changedFilesBytes: 5120),
      ended: 700, verdict: "ok", exitCode: 0, peak: 41, took: 130_000),
    entry(
      15, "inline-files", unnamed: "inline-files", ended: 940, argv: ["node", "a.mjs"], verdict: "a_later_verdict",
      took: 61_000),
    entry(
      16, "storefront", backend: "macos-native", ended: 1100, argv: ["npm", "test"], verdict: "timeout", signal: 9,
      peak: 90, took: 600_000),
    entry(
      17, "handbook", ended: 1500, argv: ["cargo", "bench"], verdict: "interrupted",
      interruption: "The container system was stopped while the run worked.", took: 240_000),
    entry(18, hostile, ended: 5000, argv: [hostile], verdict: "pid_limit", took: 30_000),
    entry(19, "handbook", ended: 40_000, argv: ["true"], verdict: "disk_limit", peak: 12, took: 7_200_000),
  ]

  static func status(holders: [Entry] = running, waiters: [Entry] = waiting, recent: [Entry] = ended, slots: UInt32 = 2,
    machine: Machine? = Machine(memoryMib: 24_576, availableMib: 9000, pressure: .normal, roomFor: 0)
  ) -> Status {
    Status(
      formatVersion: 1, takenAt: time(0),
      budget: Budget(
        memoryBudgetMib: 4096, maxConcurrent: slots, heldMib: holders.reduce(0) { $0 + ($1.ceilingMib ?? 4096) }),
      machine: machine, holders: holders, waiters: waiters, recent: recent)
  }

  static func run(
    _ entry: Entry, stdout: String? = "", stderr: String? = "", whole: Bool = true, files: [ChangedFile] = [],
    leftOut: UInt64 = 0, argv: [String]? = nil, whatRan: WhatRan? = nil, answers: Answers? = nil
  ) -> RunState {
    let isStored = entry.neverStored == nil && entry.verdict != nil
    return .found(
      ShownRun(
        Run(
          entry: entry, isLive: entry.endedAt == nil,
          isWaiting: entry.endedAt == nil && entry.heldSince == nil, argv: argv ?? entry.argv, argvCut: entry.clipped,
          stdout: isStored ? stdout.map { RunText(text: $0, whole: whole) } : nil,
          stderr: isStored ? stderr.map { RunText(text: $0, whole: whole) } : nil, changedFiles: files,
          changedFilesLeftOut: leftOut, whatRan: whatRan ?? (entry.endedAt == nil ? nil : ran(entry)),
          answers: answers ?? Answers(standing: nil, count: 0))))
  }

  /// What the core says of `entry`, which has not to be asked about.
  private static func ran(_ entry: Entry) -> WhatRan {
    if entry.verdict == "refused" { return ran(commit: nil, noAnswer: "The run was refused, so no command ran on any file.", files: nil) }
    if entry.neverStored != nil { return ran(commit: nil, noAnswer: "The run was secure: no list of its files was kept.") }
    return ran()
  }

  static func ran(
    commit: String? = "2d00fbf0000000000000000000000000000000ab", others: UInt64 = 0, noAnswer: String? = nil,
    files: UInt64? = 1204, packages: [PackageCounts] = [], declarations: [Declared] = []
  ) -> WhatRan {
    WhatRan(
      commit: commit, notTheCommits: others, noAnswer: noAnswer, project: "/Users/someone/Development/handbook", files: files,
      testFiles: 0, packages: packages, changed: files.map { _ in Changes(created: 1, modified: 0, deleted: 1, isWhole: true) },
      declarations: declarations)
  }

  static func answer(_ result: String, _ change: (inout Answer) -> Void = { _ in }) -> Answers {
    var one = Answer(
      result: result, refusal: nil, at: time(50), by: "0.3.0", offline: false, offlineBecause: nil,
      commit: "2d00fbf0000000000000000000000000000000ab", summary: "", reasons: [], reasonsLeftOut: 0, vouched: [],
      managersLeftOut: 0, outsideLockfile: 0, excepted: 0, testFiles: 0)
    change(&one)
    return Answers(standing: one, count: 1)
  }

  static let output = """
    running 3 tests
    \u{1b}[32mtest a ... ok\u{1b}[0m
    <a href="https://a.example">not a link</a> https://a.example [x](https://a.example)
    \u{202e}turned\ttab
    ção 日本語 😀 **not bold**

    """
  /// A megabyte, its lines of every length.
  static let megabyte: String = {
    var text = output
    var at = 0
    while text.utf8.count < 1 << 20 {
      at += 1
      text += "line \(at) " + String(repeating: "word ", count: at % 60) + "\n"
    }
    return text
  }()
}
