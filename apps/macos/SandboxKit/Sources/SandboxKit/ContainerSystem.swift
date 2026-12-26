// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// Apple's container system, which stops at every logout: whether it runs, and its start.
@MainActor public final class ContainerSystem: ObservableObject {
  public enum State: Equatable, Sendable {
    /// There is no `container` program, or the one there has no valid signature.
    case notInstalled
    case stopped
    case running
    /// It did not answer.
    case unknown
  }

  /// What is asked of the machine. Each call blocks.
  struct Machine: Sendable {
    var state: @Sendable () -> State
    /// Starts the system, and gives what the program said when it failed.
    var start: @Sendable (_ installsKernel: Bool) -> String?
    var hasKernel: @Sendable () -> Bool
  }

  /// Nothing before the first answer.
  @Published public private(set) var state: State?
  /// Whether a Linux kernel is there. A start without one succeeds, and every run after it fails.
  @Published public private(set) var hasKernel = true
  @Published public private(set) var isStarting = false
  /// Why the last start did not give a system that can run something: text to show through `Shown.plain`.
  @Published public private(set) var failure: String?

  private var isAsking = false
  private let machine: Machine
  private let queue = DispatchQueue(label: "explosive-sandbox.container-system", qos: .userInitiated)

  init(_ machine: Machine) { self.machine = machine }

  public convenience init() {
    self.init(
      Machine(
        state: { ContainerProgram.systemState() }, start: { ContainerProgram.startSystem(installsKernel: $0) },
        hasKernel: { ContainerProgram.hasKernel() }))
  }

  /// Asks whether the system runs. Does nothing while it is being asked or started.
  public func ask() async {
    guard !isAsking, !isStarting else { return }
    isAsking = true
    let (state, hasKernel) = await look()
    isAsking = false
    guard !isStarting else { return }
    show(state, hasKernel)
    if state == .running, hasKernel { failure = nil }
  }

  /// Starts the system, and downloads a kernel only when `installsKernel` and there is none. It worked when the
  /// system, asked again, runs and has a kernel. Does nothing while it is being started.
  public func start(installsKernel: Bool) async {
    guard !isStarting else { return }
    isStarting = true
    failure = nil
    let said = await run { [machine] in machine.start(installsKernel) }
    let (state, hasKernel) = await look()
    isStarting = false
    show(state, hasKernel)
    if state != .running {
      failure = said ?? "The container system was started, and does not run."
    } else if !hasKernel {
      failure = "The container system runs, but has no Linux kernel, so no run can start in it."
    }
  }

  private func show(_ state: State, _ hasKernel: Bool) {
    if self.state != state { self.state = state }
    if self.hasKernel != hasKernel { self.hasKernel = hasKernel }
  }

  private func look() async -> (State, Bool) { await run { [machine] in (machine.state(), machine.hasKernel()) } }

  private func run<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
    await withCheckedContinuation { done in queue.async { done.resume(returning: work()) } }
  }
}

extension ContainerProgram {
  static func systemState() -> ContainerSystem.State { systemState(of: installed()) }

  /// What `program` says of the system: as the binary has it, only a line `status running` of a call that succeeds
  /// means that it runs. Blocks for up to twenty seconds.
  static func systemState(of program: String?, within seconds: TimeInterval = 20) -> ContainerSystem.State {
    guard let program else { return .notInstalled }
    guard let answer = ask(program, ["system", "status"], within: seconds), let status = answer.status else {
      return .unknown
    }
    let lines = String(decoding: answer.output, as: UTF8.self).split(whereSeparator: \.isNewline)
    let runs = lines.contains { $0.split(whereSeparator: \.isWhitespace) == ["status", "running"] }
    return status == 0 && runs ? .running : .stopped
  }

  /// Starts the system with the `container` that is installed, and gives what it said when that failed, or why there is none to start.
  static func startSystem(installsKernel: Bool) -> String? {
    do {
      return startSystem(of: try containerProgram(), installsKernel: installsKernel)
    } catch CoreError.Refused(_, let reason) {
      return reason
    } catch {
      return "The container program could not be looked for."
    }
  }

  /// Starts the system, and gives what `program` said when that failed. A download has an hour, and a start without
  /// one two minutes.
  static func startSystem(of program: String?, installsKernel: Bool, within seconds: TimeInterval? = nil) -> String? {
    guard let program else { return "The container program is not installed." }
    // Without one of the two it asks, and there is no one to answer.
    let kernel = installsKernel ? "--enable-kernel-install" : "--disable-kernel-install"
    let answer = ask(
      program, ["system", "start", kernel], within: seconds ?? (installsKernel ? 3600 : 120), withErrors: true,
      keepsEnd: true)
    guard let answer else { return "The container program did not start or did not end in time." }
    guard answer.status != 0 else { return nil }
    let said = String(decoding: answer.output.suffix(2000), as: UTF8.self).trimmingCharacters(
      in: .whitespacesAndNewlines)
    return said.isEmpty ? "The container program failed and said nothing." : said
  }

  /// Whether the default kernel is where the container system keeps it, under the home of the user's account.
  static func hasKernel() -> Bool {
    guard let account = getpwuid(geteuid()), let home = account.pointee.pw_dir else { return false }
    #if arch(arm64)
      let kernel = "default.kernel-arm64"
    #else
      let kernel = "default.kernel-amd64"
    #endif
    return FileManager.default.fileExists(
      atPath: "\(String(cString: home))/Library/Application Support/com.apple.container/kernels/\(kernel)")
  }
}
