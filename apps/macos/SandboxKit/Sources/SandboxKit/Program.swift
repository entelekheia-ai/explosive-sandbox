// SPDX-License-Identifier: Apache-2.0
import Foundation

/// Another program, started by its path, with no shell and no input.
enum Program {
  struct Answer: Equatable, Sendable {
    /// The exit code; absent when a signal ended it.
    let status: Int32?
    let output: Data
    /// What it printed on standard error, empty unless it was asked for apart.
    let errors: Data
  }

  /// Where standard error goes.
  enum Errors { case nowhere, withOutput, apart }

  /// Ends from any thread what one `ask` starts, before it has started too.
  final class Stopper: @unchecked Sendable {
    private let lock = NSLock()
    /// The program's process group, for as long as its number can be no other's.
    private var group: pid_t?
    private var wasStopped = false

    var isStopped: Bool { lock.withLock { wasStopped } }

    /// Kills the program and everything it started that is still in its group.
    func stop() {
      lock.withLock {
        wasStopped = true
        if let group { kill(-group, SIGKILL) }
      }
    }

    fileprivate func hold(_ pid: pid_t?) {
      lock.withLock {
        group = pid
        if wasStopped, let pid { kill(-pid, SIGKILL) }
      }
    }
  }

  /// Starts `program` in a process group of its own and blocks until it has ended and closed its output.
  ///
  /// Nothing when it cannot start, prints more than `bytes`, of which `keepsEnd` keeps the last instead, or is not done
  /// after `seconds`. One that `stopper` ended has no `status`. It and everything it started that is still in its group are killed then, before this returns.
  static func ask(
    _ program: String, _ arguments: [String], environment: [String: String], in folder: String? = nil,
    within seconds: TimeInterval, atMost bytes: Int = 1 << 20, errors: Errors = .nowhere, keepsEnd: Bool = false,
    stopper: Stopper? = nil
  ) -> Answer? {
    let end = DispatchTime.now() + seconds
    guard let output = Pipe(), let apart = Pipe() else { return nil }
    guard
      let pid = start(
        program, arguments, environment, in: folder, output: output.write,
        errors: errors == .apart ? apart.write : errors == .withOutput ? output.write : nil)
    else { return nil }
    stopper?.hold(pid)
    output.closeWriting()
    apart.closeWriting()
    // It is not collected before the last use of its number: until then no other process or group can have it.
    guard let read = drain([output.read, apart.read], until: end, atMost: bytes, keepsEnd: keepsEnd),
      hasEnded(pid, by: end)
    else {
      kill(-pid, SIGKILL)
      stopper?.hold(nil)
      _ = collect(pid)
      return nil
    }
    stopper?.hold(nil)
    let status = collect(pid)
    return Answer(status: status & 0x7f == 0 ? (status >> 8) & 0xff : nil, output: read[0], errors: read[1])
  }

  /// This process's environment without what tells the loader what else to load, nor the names that start with `prefix`.
  static func environment(without prefix: String) -> [String: String] {
    ProcessInfo.processInfo.environment.filter { name, _ in
      !name.hasPrefix("DYLD_") && !name.hasPrefix(prefix) && name != "MallocSpaceEfficient"
    }
  }

  /// The home folder of the user's account. Not the one of the process, which a variable of whoever started it can move.
  static func accountHome() -> String {
    guard let account = getpwuid(geteuid()), let home = account.pointee.pw_dir else { return NSHomeDirectory() }
    return String(cString: home)
  }

  /// What a program of Claude Code's or the app's own command gets of this process's environment. Whoever started the app
  /// chose the rest of it, and some of it says what such a program loads or where it writes.
  ///
  /// Kept are who the user is and their language, and what a company's network needs: the proxies and the certificates to
  /// trust or to show. So are the product's own variables that can only ask for less than the policy allows. `home` is the user's,
  /// whatever `HOME` says.
  static func environment(home: String) -> [String: String] {
    var kept = ProcessInfo.processInfo.environment.filter { name, _ in
      allowed.contains(name) || name.hasPrefix("LC_") || proxies.contains(name.uppercased())
    }
    kept["HOME"] = home
    kept["PATH"] = "/usr/bin:/bin:/usr/sbin:/sbin"
    return kept
  }

  private static let allowed: Set<String> = [
    "USER", "LOGNAME", "TMPDIR", "LANG", "TZ", "__CF_USER_TEXT_ENCODING", "SSL_CERT_FILE", "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS", "CLAUDE_CODE_CERT_STORE", "CLAUDE_CODE_CLIENT_CERT", "CLAUDE_CODE_CLIENT_KEY",
    "CLAUDE_CODE_CLIENT_KEY_PASSPHRASE", "EXPLOSIVE_SANDBOX_SECURE", "EXPLOSIVE_SANDBOX_PLUGIN_SECURE",
    "EXPLOSIVE_SANDBOX_CONTAINER_SERVICE",
  ]
  private static let proxies: Set<String> = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"]

  private final class Pipe {
    let read: Int32
    private(set) var write: Int32

    init?() {
      var ends: [Int32] = [-1, -1]
      guard pipe(&ends) == 0 else { return nil }
      read = ends[0]
      write = ends[1]
      for end in ends { _ = fcntl(end, F_SETFD, FD_CLOEXEC) }
    }

    func closeWriting() {
      if write >= 0 { close(write) }
      write = -1
    }

    deinit {
      closeWriting()
      close(read)
    }
  }

  private static func start(
    _ program: String, _ arguments: [String], _ environment: [String: String], in folder: String?, output: Int32,
    errors: Int32?
  ) -> pid_t? {
    var files: posix_spawn_file_actions_t?
    var attributes: posix_spawnattr_t?
    guard posix_spawn_file_actions_init(&files) == 0 else { return nil }
    defer { posix_spawn_file_actions_destroy(&files) }
    guard posix_spawnattr_init(&attributes) == 0 else { return nil }
    defer { posix_spawnattr_destroy(&attributes) }
    // A signal ignored or blocked here would be so there too.
    var none = sigset_t()
    var usual = sigset_t()
    sigemptyset(&none)
    sigemptyset(&usual)
    sigaddset(&usual, SIGPIPE)
    let flags = POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF
    var results = [
      posix_spawnattr_setflags(&attributes, Int16(flags)), posix_spawnattr_setpgroup(&attributes, 0),
      posix_spawnattr_setsigmask(&attributes, &none), posix_spawnattr_setsigdefault(&attributes, &usual),
      posix_spawn_file_actions_addopen(&files, 0, "/dev/null", O_RDONLY, 0),
      posix_spawn_file_actions_adddup2(&files, output, 1),
      errors.map { posix_spawn_file_actions_adddup2(&files, $0, 2) }
        ?? posix_spawn_file_actions_addopen(&files, 2, "/dev/null", O_WRONLY, 0),
    ]
    if let folder { results.append(posix_spawn_file_actions_addchdir(&files, folder)) }
    guard results.allSatisfy({ $0 == 0 }) else { return nil }
    var argv: [UnsafeMutablePointer<CChar>?] = ([program] + arguments).map { strdup($0) } + [nil]
    var envp: [UnsafeMutablePointer<CChar>?] = environment.map { strdup("\($0)=\($1)") } + [nil]
    defer { for text in argv + envp { free(text) } }
    var pid: pid_t = 0
    return posix_spawn(&pid, program, &files, &attributes, &argv, &envp) == 0 ? pid : nil
  }

  /// Whether `pid` ends before `end`. It is left to be collected.
  private static func hasEnded(_ pid: pid_t, by end: DispatchTime) -> Bool {
    while true {
      var info = siginfo_t()
      let answer = waitid(P_PID, id_t(pid), &info, WEXITED | WNOHANG | WNOWAIT)
      if answer == 0, info.si_pid == pid { return true }
      if answer != 0, errno != EINTR { return false }
      if DispatchTime.now() >= end { return false }
      usleep(2000)
    }
  }

  private static func collect(_ pid: pid_t) -> Int32 {
    var status: Int32 = 0
    while waitpid(pid, &status, 0) < 0, errno == EINTR {}
    return status
  }

  /// Everything each of `descriptors` gives until all are closed at the other end; nothing when that is after `end`, or
  /// when one gives more than `bytes`, of which `keepsEnd` keeps the last instead.
  private static func drain(
    _ descriptors: [Int32], until end: DispatchTime, atMost bytes: Int, keepsEnd: Bool
  ) -> [Data]? {
    var read = descriptors.map { _ in Data() }
    // `poll` passes over a negative one.
    var open = descriptors.map { pollfd(fd: $0, events: Int16(POLLIN), revents: 0) }
    var chunk = [UInt8](repeating: 0, count: 64 * 1024)
    while open.contains(where: { $0.fd >= 0 }) {
      let now = DispatchTime.now()
      guard now < end else { return nil }
      let milliseconds = (end.uptimeNanoseconds - now.uptimeNanoseconds) / 1_000_000
      // One more, so that the last part of a millisecond is waited for and not spun through.
      let found = poll(&open, nfds_t(open.count), Int32(clamping: milliseconds + 1))
      if found == 0 || (found < 0 && errno == EINTR) { continue }
      guard found > 0 else { return nil }
      for at in open.indices where open[at].fd >= 0 && open[at].revents != 0 {
        let count = Darwin.read(open[at].fd, &chunk, chunk.count)
        if count < 0 {
          if errno == EINTR { continue }
          return nil
        }
        if count == 0 { open[at].fd = -1 }
        read[at].append(contentsOf: chunk[..<count])
        if read[at].count > bytes {
          guard keepsEnd else { return nil }
          read[at] = Data(read[at].suffix(bytes))
        }
      }
    }
    return read
  }
}
