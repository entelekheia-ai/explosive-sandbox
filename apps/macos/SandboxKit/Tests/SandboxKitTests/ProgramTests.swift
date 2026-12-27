// SPDX-License-Identifier: Apache-2.0
import XCTest

@testable import SandboxKit

final class ProgramTests: XCTestCase {
  private var root = ""

  override func setUpWithError() throws {
    root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
    try FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
  }

  override func tearDown() { try? FileManager.default.removeItem(atPath: root) }

  private func isAlive(_ pid: pid_t) -> Bool { kill(pid, 0) == 0 }

  /// Class: a program that is ended leaves what it started. Each script writes the pid of a child to `$1`.
  func testNothingIsLeftOfAProgramThatWasEnded() throws {
    let other = Process()
    other.executableURL = URL(fileURLWithPath: "/bin/sleep")
    other.arguments = ["60"]
    try other.run()
    defer { other.terminate() }
    let child = "sleep 60 & echo $! > \"$1\";"
    for (what, script, limit) in [
      ("it works on", "\(child) wait", 1 << 20),
      ("it ended, and its child holds the output", child, 1 << 20),
      ("it ignores what asks it to end", "trap '' TERM HUP INT; \(child) wait", 1 << 20),
      ("it prints too much", "\(child) head -c 100000 /dev/zero; wait", 1000),
    ] {
      let note = "\(root)/\(UUID().uuidString)"
      let start = Date()
      XCTAssertNil(
        ContainerProgram.ask("/bin/sh", ["-c", script, "sh", note], within: 1, atMost: limit)?.output, what)
      XCTAssertLessThan(Date().timeIntervalSince(start), 3, what)
      let text = try String(contentsOfFile: note, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
      let pid = try XCTUnwrap(pid_t(text), what)
      defer { if isAlive(pid) { kill(pid, SIGKILL) } }
      // Ended, and then collected by launchd.
      let end = Date().addingTimeInterval(2)
      while isAlive(pid), Date() < end { usleep(10_000) }
      XCTAssertFalse(isAlive(pid), "left behind when \(what)")
    }
    XCTAssertTrue(other.isRunning, "only what it started is ended")
  }

  func testWhatItPrintedIsKeptApart() {
    let answer = Program.ask(
      "/bin/sh", ["-c", "pwd; echo why >&2; cat; exit 3"], environment: [:], in: "/usr", within: 5, errors: .apart)
    XCTAssertEqual(answer, .init(status: 3, output: Data("/usr\n".utf8), errors: Data("why\n".utf8)))
    XCTAssertNil(Program.ask("\(root)/none", [], environment: [:], within: 5))
  }
}
