// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// A run that can be compared with its own commit: its identifier, and the folder that ran.
public struct RunFolder: Equatable, Sendable {
  public let run: String
  let path: String
  /// What the caller said the run is for, a first draft of what was tested.
  public let description: String?

  /// Nothing for a run that has not ended, that the core says can have no answer, or whose identifier or folder no command can be given.
  public init?(_ shown: ShownRun) {
    guard !shown.isLive, let ran = shown.whatRan, ran.cannot == nil, let path = ShownWhatRan.folder(shown.run),
      let id = shown.run.entry.id, id.hasPrefix("ref:"), !id.utf8.contains(0)
    else { return nil }
    run = id
    self.path = path
    description = shown.run.entry.description
  }
}

/// The one owner of checking what ran, at a person's click. The command `verify` does it and keeps the answer, which is then read from
/// there: what the command prints is never shown as one.
@MainActor public final class VerifyModel: ObservableObject {
  /// Whether a check may ask the registries. The raw value is what the preferences keep.
  public enum Choice: String, Sendable { case registries, offline }

  public enum State: Equatable, Sendable {
    /// It waits for the person's `Choice`, with what is sent on the screen.
    case asked
    case working
    /// It ended with an answer, which may not be the one that stands.
    case ended
    /// The check did not end by itself, so whether an answer was kept is not known until the answers are read again.
    case unknown
    /// Why there is none: text to show through `Shown.plain`.
    case failed(String)
  }

  enum Outcome: Equatable, Sendable {
    case answered
    /// Why there is no answer.
    case refused(String)
    case unknown
  }

  /// Compares. Blocks for as long as that takes.
  typealias Check = @Sendable (_ target: RunFolder, _ isOffline: Bool, _ stopper: Program.Stopper) -> Outcome

  /// By the identifier of the run.
  @Published public private(set) var states: [String: State] = [:]
  /// What the person chose; nothing before the first time.
  @Published public private(set) var choice: Choice?

  private static let key = "verifyNetworkChoice"
  private let check: Check
  private let preferences: UserDefaults
  private var stoppers: [String: Program.Stopper] = [:]

  init(preferences: UserDefaults, check: @escaping Check) {
    self.check = check
    self.preferences = preferences
    choice = (preferences.object(forKey: Self.key) as? String).flatMap(Choice.init)
  }

  /// Through the command in this app, over this process's data directory.
  public convenience init() {
    let command = AppPlace(bundle: Bundle.main.bundlePath).command
    let data = Result { try dataDir() }
    self.init(preferences: .standard) { target, isOffline, stopper in
      do {
        return Self.verify(target, command, dataDir: try data.get(), isOffline: isOffline, stopper: stopper)
      } catch CoreError.Refused(_, let reason) {
        return .refused(reason)
      } catch {
        return .refused("\(error)")
      }
    }
  }

  /// Whether a check stays offline. Only a person who saw what is sent, and chose that, lets one ask.
  public var isOffline: Bool { choice != .registries }

  /// Checks `target`, or asks for the choice first when there is none and `isNever`, that the policy keeps every check offline, does not make it
  /// needless. Returns when the check has ended. Does nothing while one of that run is at work.
  public func verify(_ target: RunFolder, isNever: Bool) async {
    guard states[target.run] != .working else { return }
    guard choice != nil || isNever else {
      states[target.run] = .asked
      return
    }
    await start(target)
  }

  /// The answer to the question about `target`: keeps the choice, and checks. Does nothing when no question stands.
  public func answer(_ target: RunFolder, _ choice: Choice) async {
    guard states[target.run] == .asked else { return }
    choose(choice)
    await start(target)
  }

  /// Changes the choice for the checks to come.
  public func choose(_ choice: Choice) {
    preferences.set(choice.rawValue, forKey: Self.key)
    self.choice = choice
  }

  /// Takes the question back, with nothing done.
  public func cancel(_ run: String) {
    if states[run] == .asked { states[run] = nil }
  }

  /// Ends the check of `run`. An answer that it kept already stays.
  public func stop(_ run: String) { stoppers[run]?.stop() }

  /// Ends every check, as the app ends.
  public func stopAll() { stoppers.values.forEach { $0.stop() } }

  private func start(_ target: RunFolder) async {
    let (stopper, isOffline) = (Program.Stopper(), isOffline)
    states[target.run] = .working
    stoppers[target.run] = stopper
    let outcome = await withCheckedContinuation { done in
      DispatchQueue.global(qos: .userInitiated).async { [check] in
        done.resume(returning: check(target, isOffline, stopper))
      }
    }
    stoppers[target.run] = nil
    switch outcome {
    case _ where stopper.isStopped: states[target.run] = nil
    case .answered: states[target.run] = .ended
    case .refused(let why): states[target.run] = .failed(why)
    case .unknown: states[target.run] = .unknown
    }
  }

  private struct Refused: Decodable {
    struct Refusal: Decodable { let reason: String }
    let refusal: Refusal
  }

  /// `within` is far more than the command gives its own requests.
  nonisolated static func verify(
    _ target: RunFolder, _ command: String, dataDir: String, isOffline: Bool, stopper: Program.Stopper,
    within seconds: TimeInterval = 1800
  ) -> Outcome {
    let arguments = ["--data", dataDir, "verify", "--run", target.run, "--repo", target.path] + (isOffline ? ["--offline"] : [])
    // A whole report can be long, and only a refusal is read of it.
    let said = Program.ask(
      command, arguments, environment: Program.environment(home: Program.accountHome()), within: seconds, errors: .apart, keepsEnd: true,
      stopper: stopper)
    guard let said, let status = said.status else { return .unknown }
    switch status {
    case 0, 1, 3:
      let errors = String(decoding: said.errors, as: UTF8.self)
      return errors.contains("the answer is not kept") ? .refused(errors) : .answered
    default:
      let refused = try? JSONDecoder().decode(Refused.self, from: said.output)
      return refused.map { .refused($0.refusal.reason) } ?? .unknown
    }
  }
}
