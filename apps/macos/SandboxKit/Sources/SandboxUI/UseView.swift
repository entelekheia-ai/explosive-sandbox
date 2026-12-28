// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import SandboxKit
import SwiftUI

/// What the runs use and reserve of the memory, and what the Mac has left.
struct UseView: View {
  let status: Status

  var body: some View {
    // The memory of a slot that cannot be read counts as the whole budget, so the sum is then a maximum.
    let atMost = status.holders.contains { $0.id == nil } ? "up to " : ""
    let budget = status.budget
    let count = status.holders.count
    let kept = "\(Shown.memory(Shown.reserved(status))) of \(Shown.memory(budget.memoryBudgetMib)) reserved"
    Grid(alignment: .topLeading, horizontalSpacing: 10, verticalSpacing: 3) {
      line(
        "Sandbox",
        count == 0
          ? "no run, \(budget.maxConcurrent) at the most"
          : "\(count) \(count == 1 ? "run" : "runs"), \(budget.maxConcurrent) at the most · \(Shown.inUse(status.holders)) · \(atMost)\(kept)")
      line("Mac", Shown.mac(status.machine))
    }
    .font(.caption).monospacedDigit().foregroundStyle(.secondary)
  }

  private func line(_ name: String, _ words: String) -> some View {
    GridRow {
      Text(verbatim: name).fontWeight(.medium)
      Text(verbatim: words).fixedSize(horizontal: false, vertical: true)
    }
    .accessibilityElement(children: .combine)
  }
}
