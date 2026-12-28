// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import SandboxKit
import SwiftUI

/// Ending a run, as a window asks for it.
public struct StopAction {
  let states: [String: StopModel.State]
  let ask: (String) -> Void
  let cancel: (String) -> Void
  let confirm: (String) -> Void

  /// `states` are by the name of the run, which each of the others is given.
  public init(
    states: [String: StopModel.State] = [:], ask: @escaping (String) -> Void = { _ in },
    cancel: @escaping (String) -> Void = { _ in }, confirm: @escaping (String) -> Void = { _ in }
  ) {
    self.states = states
    self.ask = ask
    self.cancel = cancel
    self.confirm = confirm
  }
}

/// The button that ends the run `name`, which becomes the question, then says that it is ending or why it did not.
struct StopView: View {
  let name: String
  /// Whether its command works, so that there is something to interrupt.
  let isStarted: Bool
  let action: StopAction

  var body: some View {
    switch action.states[name] {
    case nil: button("Stop…") { action.ask(name) }
    case .asked:
      VStack(alignment: .leading, spacing: 6) {
        Message(
          title: "Stop this run?",
          detail: isStarted
            ? "Its command is ended, and the run is recorded as interrupted."
            : "It does not run, and is recorded as refused.")
        HStack {
          button("Stop") { action.confirm(name) }
          button("Cancel") { action.cancel(name) }
        }
      }
      .font(.callout)
    case .stopping:
      HStack(spacing: 6) {
        ProgressView().controlSize(.mini)
        Text(verbatim: "Stopping…").font(.callout).foregroundStyle(.secondary)
      }
    case .refused(let why):
      VStack(alignment: .leading, spacing: 6) {
        Message(title: "It did not stop.", detail: Shown.plain(why, max: 400), isWarning: true).font(.callout)
        button("Stop…") { action.ask(name) }
      }
    }
  }

  private func button(_ words: String, _ action: @escaping () -> Void) -> some View {
    Button(action: action) { Text(verbatim: words) }.controlSize(.small)
  }
}
