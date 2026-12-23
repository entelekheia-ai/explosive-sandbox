// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import SwiftUI

extension Mark {
  /// Never alone: a word stands beside it.
  var color: Color {
    switch self {
    case .ok: return .green
    case .warning: return .orange
    case .error: return .red
    case .neutral: return .gray
    }
  }

  /// A form of its own, for who does not tell the colours apart.
  var symbol: String {
    switch self {
    case .ok: return "checkmark.circle.fill"
    case .warning: return "exclamationmark.triangle.fill"
    case .error: return "xmark.octagon.fill"
    case .neutral: return "questionmark.circle.fill"
    }
  }

  /// What the class holds, for a legend.
  var word: String {
    switch self {
    case .ok: return "ok"
    case .warning: return "refused, interrupted"
    case .error: return "failed"
    case .neutral: return "other"
    }
  }
}

/// The colour of a run that holds a slot.
let liveColor = Color.accentColor

/// The mark of a verdict, silent since the verdict's word stands beside it.
struct MarkView: View {
  let mark: Mark

  var body: some View {
    Image(systemName: mark.symbol)
      .symbolRenderingMode(.hierarchical)
      .foregroundStyle(mark.color)
      // The symbols differ in width, and what stands beside them is to be in line.
      .frame(width: 16)
      .accessibilityHidden(true)
  }
}

/// `parts` that are not empty, with a dot between them.
func joined(_ parts: String...) -> String { parts.filter { !$0.isEmpty }.joined(separator: " · ") }

/// A small second line, cut when it has no room.
struct Small: View {
  let text: String
  init(_ text: String) { self.text = text }

  var body: some View {
    Text(verbatim: text).font(.caption).monospacedDigit().foregroundStyle(.secondary).lineLimit(1)
  }
}

/// A small sentence, on as many lines as it takes.
struct Note: View {
  let text: String
  init(_ text: String) { self.text = text }

  var body: some View {
    Text(verbatim: text).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
  }
}

/// How much of something is taken, from 0 to 1. What is not nothing is drawn wide enough to be seen.
struct Level: View {
  let share: Double
  let label: String

  var body: some View {
    GeometryReader { room in
      ZStack(alignment: .leading) {
        Capsule().fill(.quaternary)
        if share > 0 { Capsule().fill(liveColor).frame(width: max(4, room.size.width * min(1, share))) }
      }
    }
    .frame(height: 4)
    .accessibilityElement()
    .accessibilityLabel(Text(verbatim: label))
    .accessibilityValue(Text(verbatim: "\(Int(min(1, max(0, share)) * 100))%"))
  }
}

/// The time a run has left, as text and as a bar of the time it used.
struct TimeLeftView: View {
  let left: TimeLeft
  let timeoutMs: UInt64

  static func text(_ left: TimeLeft?) -> String {
    switch left {
    case nil: return ""
    case .preparing: return "preparing"
    case .left(0): return "out of time"
    case .left(let ms): return "\(Shown.counting(ms)) left"
    }
  }

  var body: some View {
    if case .left(let ms) = left, timeoutMs > 0 {
      Level(share: 1 - Double(ms) / Double(timeoutMs), label: "Time used")
    }
  }
}

/// Why there is no status to show; nothing when there is one.
struct StateMessage: View {
  let state: QueueState

  static func words(_ state: QueueState) -> (title: String, detail: String)? {
    switch state {
    case .current: return nil
    case .reading: return ("Reading the queue…", "")
    case .unanswered: return ("The queue does not answer.", "Another process may hold its lock.")
    case .refused(let key, let reason):
      return ("The queue cannot be read.", refusal(key: key, reason: reason))
    }
  }

  static func refusal(key: String?, reason: String) -> String {
    [Shown.plain(key), Shown.plain(reason, max: 300)].filter { !$0.isEmpty }.joined(separator: ": ")
  }

  var body: some View {
    if let (title, detail) = Self.words(state) { Message(title: title, detail: detail, isWarning: state != .reading) }
  }
}

/// A sentence in the place of what cannot be shown, and what is known of why.
struct Message: View {
  let title: String
  var detail = ""
  var isWarning = false

  var body: some View {
    HStack(alignment: .firstTextBaseline, spacing: 8) {
      if isWarning { MarkView(mark: .warning) }
      VStack(alignment: .leading, spacing: 4) {
        Text(verbatim: title).fontWeight(.medium)
        if !detail.isEmpty {
          Text(verbatim: detail).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
        }
      }
      .fixedSize(horizontal: false, vertical: true)
    }
    .accessibilityElement(children: .combine)
  }
}
