// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// Apple's `container` program, run with no shell and no input.
public enum ContainerProgram {
  /// How long `container list` has.
  private static let deadline: TimeInterval = 5

  /// The names of the running containers, or nothing when `container` is not installed or not validly signed, fails, or does not
  /// answer within five seconds. Blocks until then, after what `installed` takes.
  public static func running() -> Set<String>? {
    guard let program = installed(),
      let output = output(of: program, ["list", "--quiet"], within: deadline)
    else { return nil }
    return Set(String(decoding: output, as: UTF8.self).split(separator: "\n").map(String.init))
  }

  /// The absolute path of `container`, as the core finds and checks it; nothing when it is refused. Blocks
  /// while its signature is checked, for ten seconds at most.
  static func installed() -> String? { try? containerProgram() }

  /// What `program` prints on standard output when it exits with 0. Nothing otherwise, or when `ask` gives nothing.
  static func output(
    of program: String, _ arguments: [String], within seconds: TimeInterval, atMost bytes: Int = 1 << 20
  ) -> Data? {
    ask(program, arguments, within: seconds, atMost: bytes).flatMap { $0.status == 0 ? $0.output : nil }
  }

  /// The exit code of `program`, absent when a signal ended it, and what it printed on standard output, or
  /// `withErrors` on both. Nothing when it cannot start, prints more than `bytes`, of which `keepsEnd` keeps the
  /// last instead, or has not ended and closed its output after `seconds`; it is then killed with all it started. Blocks until then.
  static func ask(
    _ program: String, _ arguments: [String], within seconds: TimeInterval, atMost bytes: Int = 1 << 20,
    withErrors: Bool = false, keepsEnd: Bool = false
  ) -> (status: Int32?, output: Data)? {
    // As the binary starts it: without what would change which system it talks to.
    Program.ask(
      program, arguments, environment: Program.environment(without: "CONTAINER_"), within: seconds, atMost: bytes,
      errors: withErrors ? .withOutput : .nowhere, keepsEnd: keepsEnd
    ).map { ($0.status, $0.output) }
  }
}
