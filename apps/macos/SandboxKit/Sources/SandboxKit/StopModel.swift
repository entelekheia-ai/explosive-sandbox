// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// The one owner of ending runs. It asks once, and then the command `stop` does it: the app itself sends no signal.
@MainActor public final class StopModel: ObservableObject {
  public enum State: Equatable, Sendable {
    /// It waits for a yes.
    case asked
    case stopping
    /// Why it goes on: text to show through `Shown.plain`.
    case refused(String)
  }

  /// By the `localName` of the run. One that is not here was not asked to end, or has.
  @Published public private(set) var states: [String: State] = [:]

  /// Ends the run, and gives why it did not. Blocks for as long as that takes.
  private let stop: @Sendable (_ localName: String) -> String?

  init(stop: @escaping @Sendable (_ localName: String) -> String?) { self.stop = stop }

  /// Through the command in this app, over this process's data directory.
  public convenience init() {
    let command = AppPlace(bundle: Bundle.main.bundlePath).command
    let data = Result { try dataDir() }
    self.init { name in
      do {
        return Self.stop(name, command, dataDir: try data.get())
      } catch CoreError.Refused(_, let reason) {
        return reason
      } catch {
        return "\(error)"
      }
    }
  }

  /// Asks whether to end the run `localName`. Does nothing for what is no name of a run, or while it is being ended.
  public func ask(_ localName: String) {
    guard isRunName(name: localName), states[localName] != .stopping else { return }
    states[localName] = .asked
  }

  /// Goes back, with nothing done.
  public func cancel(_ localName: String) {
    if states[localName] != .stopping { states[localName] = nil }
  }

  /// A yes to the question about `localName`. Does nothing when it does not stand, as at the second click of a double one.
  public func confirm(_ localName: String) async {
    guard states[localName] == .asked else { return }
    states[localName] = .stopping
    let refusal = await withCheckedContinuation { done in
      // It can take half a minute, and another run can be stopped meanwhile.
      DispatchQueue.global(qos: .userInitiated).async { [stop] in done.resume(returning: stop(localName)) }
    }
    states[localName] = refusal.map(State.refused)
  }

  /// Forgets what was asked of runs that `status` no longer has in the queue.
  public func saw(_ status: Status) {
    let live = Set((status.holders + status.waiters).compactMap(\.localName))
    let kept = states.filter { live.contains($0.key) || $0.value == .stopping }
    if kept.count != states.count { states = kept }
  }

  private struct Answer: Decodable {
    struct Refusal: Decodable { let reason: String }
    let ok: Bool
    let refusal: Refusal?
  }

  /// `within` is more than the half minute that the command itself waits for the run.
  nonisolated static func stop(
    _ localName: String, _ command: String, dataDir: String, within seconds: TimeInterval = 45
  ) -> String? {
    guard isRunName(name: localName) else { return "That is not the name of a run." }
    let said = Program.ask(
      command, ["--data", dataDir, "stop", localName], environment: Program.environment(home: Program.accountHome()), within: seconds)
    guard let said, let answer = try? JSONDecoder().decode(Answer.self, from: said.output) else {
      return "The command did not answer, so it is not known whether the run ends."
    }
    if answer.ok, said.status == 0 { return nil }
    return answer.refusal?.reason ?? "The command did not say why."
  }
}
