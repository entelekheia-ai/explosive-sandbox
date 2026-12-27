// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// A step as it is shown.
public struct ConnectRow: Equatable, Sendable {
  public enum State: Equatable, Sendable {
    /// There is nothing to do for it.
    case needless
    case ahead
    case working
    case done
    /// Text to show through `Shown.plain`.
    case failed(String)
  }

  public let step: ConnectStep
  /// What it will do, or why there is nothing to do: text to show through `Shown.plain`.
  public let words: String
  public internal(set) var state: State

  init(step: ConnectStep, words: String, state: State) {
    self.step = step
    self.words = words
    self.state = state
  }
}

public enum ConnectState: Equatable, Sendable {
  case looking
  case stopped(ConnectStop)
  case steps([ConnectRow])
}

/// What the app offers by itself about Claude Code.
public enum ConnectOffer: Equatable, Sendable {
  case connect
  /// The app was moved, and Claude Code looks for it where it was.
  case moved
  /// Claude Code uses the app at this path.
  case another(String)
}

/// The one owner of connecting this app to Claude Code: it says what it would do, and does it after a click.
@MainActor public final class ConnectModel: ObservableObject {
  private enum Key {
    static let program = "claudeProgram"
    static let marketplace = "connectedMarketplace"
    static let launchers = "setUpLaunchers"
    static let wasSeen = "sawConnect"
  }

  @Published public private(set) var state: ConnectState = .looking
  /// What the steps were made from.
  @Published public private(set) var findings: ConnectFindings?
  @Published public private(set) var isWorking = false
  /// What was there changed between the list and the click, so nothing was done.
  @Published public private(set) var hasChanged = false
  /// How many sessions of the version before the app are at work.
  @Published public private(set) var oldSessions = 0
  /// What this Mac still needs for a run, as the setup found it: text to show through `Shown.plain`.
  @Published public private(set) var missing: [String] = []
  @Published public private(set) var offer: ConnectOffer?
  /// What another harness starts to get the tools over MCP, as a command.
  @Published public private(set) var server = ""

  private var isLooking = false
  private let connector: Result<Connector, ConnectStop>
  private let preferences: UserDefaults
  private let queue = DispatchQueue(label: "explosive-sandbox.connect", qos: .userInitiated)

  init(_ connector: Result<Connector, ConnectStop>, preferences: UserDefaults) {
    self.connector = connector
    self.preferences = preferences
  }

  /// Over this app, this user's home and this process's data directory.
  public convenience init() {
    let app = AppPlace(bundle: Bundle.main.bundlePath)
    let home = FileManager.default.homeDirectoryForCurrentUser.path
    let connector = Result { try dataDir() }.map { dataDir in
      Connector(
        app: app, home: home, configuration: ProcessInfo.processInfo.environment["CLAUDE_CONFIG_DIR"], dataDir: dataDir,
        places: ClaudeCode.places(home: home),
        refusal: { app.willGo() ?? app.signatureProblem() ?? app.signerProblem() })
    }
    self.init(connector.mapError { .failed(Self.words($0)) }, preferences: .standard)
  }

  /// The commands that connect by hand.
  public var byHand: [String] { (try? connector.get().byHand()) ?? [] }

  /// Whether every step is done, or has nothing to do.
  public var isConnected: Bool {
    guard case .steps(let rows) = state else { return false }
    return rows.allSatisfy { $0.state == .needless || $0.state == .done }
  }

  /// Whether a click on Connect would do something.
  public var canConnect: Bool {
    guard case .steps(let rows) = state, !isWorking else { return false }
    return rows.contains { $0.state == .ahead }
  }

  /// Decides what to offer when the app starts. It asks `claude` only when this app was connected from another place, so
  /// that an ordinary start runs nothing.
  public func start() async {
    guard case .success(let connector) = connector else { return }
    guard let kept = preferences.object(forKey: Key.marketplace) as? String else {
      offer = preferences.bool(forKey: Key.wasSeen) ? nil : .connect
      return
    }
    guard kept != connector.app.marketplace else { return }
    let chosen = chosen
    let answer = await run { () throws -> ConnectFindings.Registered? in
      // From a place that will go there is nothing to repair.
      connector.app.willGo() == nil ? try connector.registered(chosen: chosen) : nil
    }
    // With no answer it is asked again at the next start.
    guard case .success(let registered?) = answer else { return }
    switch registered {
    case .here: preferences.set(connector.app.marketplace, forKey: Key.marketplace)
    // The user took it out.
    case .nowhere: preferences.set(nil, forKey: Key.marketplace)
    case .elsewhere(let path):
      offer = path.flatMap { FileManager.default.fileExists(atPath: $0) ? .another($0) : nil } ?? .moved
    }
  }

  /// The window was opened: the app no longer offers by itself to connect.
  public func wasOpened() {
    preferences.set(true, forKey: Key.wasSeen)
    if offer == .connect { offer = nil }
  }

  /// Finds what there is to do. Changes nothing outside the app, and does nothing while the steps are done.
  public func look() async {
    guard !isWorking, !isLooking else { return }
    isLooking = true
    state = .looking
    hasChanged = false
    let answer = await find()
    isLooking = false
    show(answer)
  }

  /// The `claude` at `path`, which the user chose and which is kept, is used from here on.
  public func choose(_ path: String) async {
    guard !isWorking else { return }
    preferences.set(path, forKey: Key.program)
    await look()
  }

  /// Does the steps that are shown, each read back, until one fails. When something is no longer as it was shown it does
  /// nothing, and shows the new steps.
  public func connect() async {
    guard canConnect, !isLooking, case .success(let connector) = connector, case .steps(var rows) = state else { return }
    isWorking = true
    defer { isWorking = false }
    hasChanged = false
    missing = []
    let answer = await find()
    guard case .success(let now) = answer, now == findings else {
      show(answer)
      hasChanged = true
      return
    }
    for at in rows.indices where rows[at].state == .ahead {
      rows[at].state = .working
      state = .steps(rows)
      let step = rows[at].step
      switch await run({ try connector.take(step, now.program) }) {
      case .success(let missing):
        rows[at].state = .done
        // From here on a move of the app is one that breaks it, whatever becomes of the other steps.
        if step == .marketplace { preferences.set(connector.app.marketplace, forKey: Key.marketplace) }
        if step == .setup {
          self.missing = missing
          preferences.set(connector.app.launchers, forKey: Key.launchers)
        }
        state = .steps(rows)
      case .failure(let error):
        rows[at].state = .failed(Self.words(error))
        state = .steps(rows)
        return
      }
    }
    isDone(connector)
  }

  /// Does the setup once more, which says what a run still needs. Does nothing when nothing was missing.
  public func setUpAgain() async {
    guard !missing.isEmpty, !isWorking, !isLooking, let findings, case .success(let connector) = connector else { return }
    isWorking = true
    if case .success(let missing) = await run({ try connector.take(.setup, findings.program) }) { self.missing = missing }
    isWorking = false
  }

  private var chosen: String? { preferences.object(forKey: Key.program) as? String }

  private func find() async -> Result<ConnectFindings, any Error> {
    let (chosen, launchers) = (chosen, preferences.object(forKey: Key.launchers) as? String)
    let connector = connector
    oldSessions = (try? await run { OldSessions.count(dataDir: try connector.get().dataDir) }.get()) ?? 0
    return await run { try connector.get().look(chosen: chosen, setUpWith: launchers) }
  }

  private func show(_ answer: Result<ConnectFindings, any Error>) {
    if case .success(let connector) = connector { server = Shown.command(connector.server()) }
    switch answer {
    case .success(let findings):
      self.findings = findings
      state = .steps(
        ConnectStep.allCases.map {
          ConnectRow(step: $0, words: findings.words($0), state: findings.needs($0) ? .ahead : .needless)
        })
      if isConnected, case .success(let connector) = connector { isDone(connector) }
    case .failure(let error):
      findings = nil
      state = .stopped(error as? ConnectStop ?? .failed(Self.words(error)))
    }
  }

  private func isDone(_ connector: Connector) {
    preferences.set(connector.app.marketplace, forKey: Key.marketplace)
    offer = nil
    server = Shown.command(connector.server())
  }

  nonisolated private static func words(_ error: any Error) -> String {
    switch error {
    case let failure as ClaudeCode.Failure: return failure.reason
    case ConnectStop.failed(let reason), ConnectStop.app(let reason): return reason
    case CoreError.Refused(_, let reason): return reason
    default: return error.localizedDescription
    }
  }

  private func run<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async -> Result<T, any Error> {
    await withCheckedContinuation { done in queue.async { done.resume(returning: Result(catching: work)) } }
  }
}
