// SPDX-License-Identifier: Apache-2.0
import AppKit
import ExplosiveSandboxCore
import SandboxKit

/// "Open in Orchard" as one window offers it: for which runs, and why the last click opened nothing.
@MainActor final class OrchardOffer: ObservableObject {
  /// The `localName` of each run that can be opened now.
  @Published private(set) var names: Set<String> = []
  @Published private(set) var note: String?
  /// The `localName` of the run the note is about, since another can be chosen before the answer.
  private(set) var noted: String?

  private let orchard: Orchard

  init(_ orchard: Orchard) { self.orchard = orchard }

  /// Asks again which of the runs of `state` can be opened; none while the window is not seen.
  func ask(_ state: QueueState, isSeen: Bool) async {
    guard isSeen, case .current(let status) = state else {
      names = []
      return
    }
    let names = await orchard.offered(among: status.holders)
    if !Task.isCancelled { self.names = names }
  }

  func forgetNote() { note = nil }

  func open(_ entry: Entry) {
    Task {
      let answer = await orchard.answer(for: entry)
      noted = entry.localName
      switch answer {
      case .address(let address):
        note = NSWorkspace.shared.open(address) ? nil : "Orchard could not be opened."
      case .gone: note = "\(Shown.name(of: entry)): the container is gone."
      case .unavailable: note = "Orchard cannot show this container."
      }
    }
  }
}

/// What the offer depends on: asked again with each state while the window is seen, and never while it is not.
struct OrchardQuestion: Equatable {
  let isSeen: Bool
  let state: QueueState
}
