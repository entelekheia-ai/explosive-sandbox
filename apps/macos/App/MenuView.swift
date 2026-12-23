// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import SwiftUI

/// The state as plain text. Every text here is `verbatim`: any other `Text` reads a string literal as a localized
/// key with markup, and these strings hold what runs wrote.
struct MenuView: View {
  @ObservedObject var model: QueueModel

  var body: some View {
    VStack(alignment: .leading) {
      ForEach(Array(lines.enumerated()), id: \.offset) { Text(verbatim: $0.element) }
    }
    .padding()
  }

  private var lines: [String] {
    switch model.state {
    case .reading:
      return ["Reading the queue."]
    case .unanswered:
      return ["The queue does not answer."]
    case .refused(let key, let reason):
      let about = Shown.plain(key)
      return ["The queue cannot be read.", (about.isEmpty ? "" : "\(about): ") + Shown.plain(reason, max: 300)]
    case .current(let status):
      return ["Running: \(status.holders.count)"] + status.holders.map(Shown.name)
        + ["Waiting: \(status.waiters.count)"] + status.waiters.map(Shown.name)
        + ["Last runs: \(status.recent.count)"]
        + status.recent.map { "\(Shown.verdict(of: $0)) \(Shown.name(of: $0))" }
    }
  }
}
