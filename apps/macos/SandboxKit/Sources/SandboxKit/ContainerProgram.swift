// SPDX-License-Identifier: Apache-2.0
import Foundation

/// Apple's `container` program, run with no shell and no input.
public enum ContainerProgram {
  /// How long `container list` has.
  private static let deadline: TimeInterval = 5

  /// The names of the running containers, or nothing when `container` is not installed, fails, or does not
  /// answer within five seconds. Blocks until then.
  public static func running() -> Set<String>? {
    guard let program = find(path: ProcessInfo.processInfo.environment["PATH"]),
      let output = output(of: program, ["list", "--quiet"], within: deadline)
    else { return nil }
    return Set(String(decoding: output, as: UTF8.self).split(separator: "\n").map(String.init))
  }

  /// The absolute path of `container`: from the directories of `path`, as the binary finds it, and then from
  /// `fixed`, because an app opened from the Finder has no shell's `PATH`. A directory that is not absolute is
  /// passed over.
  static func find(
    path: String?, fixed: [String] = ["/usr/local/bin/container", "/opt/homebrew/bin/container"]
  ) -> String? {
    let directories = (path ?? "").split(separator: ":").filter { $0.hasPrefix("/") }
    return (directories.map { "\($0)/container" } + fixed).first { candidate in
      var isDirectory: ObjCBool = false
      return FileManager.default.fileExists(atPath: candidate, isDirectory: &isDirectory)
        && !isDirectory.boolValue && FileManager.default.isExecutableFile(atPath: candidate)
    }
  }

  /// What `program` prints on standard output when it exits with 0. Nothing otherwise, or when `ask` gives nothing.
  static func output(
    of program: String, _ arguments: [String], within seconds: TimeInterval, atMost bytes: Int = 1 << 20
  ) -> Data? {
    ask(program, arguments, within: seconds, atMost: bytes).flatMap { $0.status == 0 ? $0.output : nil }
  }

  /// The exit code of `program`, absent when a signal ended it, and what it printed on standard output, or
  /// `withErrors` on both. Nothing when it cannot start, prints more than `bytes`, of which `keepsEnd` keeps the
  /// last instead, or has not ended and closed its output after `seconds`; it is then killed. Blocks until then.
  static func ask(
    _ program: String, _ arguments: [String], within seconds: TimeInterval, atMost bytes: Int = 1 << 20,
    withErrors: Bool = false, keepsEnd: Bool = false
  ) -> (status: Int32?, output: Data)? {
    let process = Process()
    let pipe = Pipe()
    let ended = DispatchSemaphore(value: 0)
    process.executableURL = URL(fileURLWithPath: program)
    process.arguments = arguments
    process.standardInput = FileHandle.nullDevice
    process.standardOutput = pipe
    process.standardError = withErrors ? pipe : FileHandle.nullDevice
    process.terminationHandler = { _ in ended.signal() }
    let end = DispatchTime.now() + seconds
    guard (try? process.run()) != nil else { return nil }
    guard let output = drain(pipe.fileHandleForReading.fileDescriptor, until: end, atMost: bytes, keepsEnd: keepsEnd),
      ended.wait(timeout: end) == .success
    else {
      if process.isRunning { kill(process.processIdentifier, SIGKILL) }
      return nil
    }
    return (process.terminationReason == .exit ? process.terminationStatus : nil, output)
  }

  /// Everything `descriptor` gives until it is closed at the other end; nothing when that is after `end`, or
  /// more than `bytes`, of which `keepsEnd` keeps the last instead.
  private static func drain(
    _ descriptor: Int32, until end: DispatchTime, atMost bytes: Int, keepsEnd: Bool
  ) -> Data? {
    var output = Data()
    var chunk = [UInt8](repeating: 0, count: 64 * 1024)
    while true {
      let now = DispatchTime.now()
      guard now < end else { return nil }
      let milliseconds = (end.uptimeNanoseconds - now.uptimeNanoseconds) / 1_000_000
      var ready = pollfd(fd: descriptor, events: Int16(POLLIN), revents: 0)
      // One more, so that the last part of a millisecond is waited for and not spun through.
      let found = poll(&ready, 1, Int32(clamping: milliseconds + 1))
      if found == 0 || (found < 0 && errno == EINTR) { continue }
      guard found > 0 else { return nil }
      let count = read(descriptor, &chunk, chunk.count)
      if count == 0 { return output }
      if count < 0 {
        if errno == EINTR { continue }
        return nil
      }
      output.append(contentsOf: chunk[..<count])
      if output.count > bytes {
        guard keepsEnd else { return nil }
        output = Data(output.suffix(bytes))
      }
    }
  }
}
