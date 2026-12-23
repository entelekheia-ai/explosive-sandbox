// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import SwiftUI

extension TimelineRange {
  var word: String {
    switch self {
    case .halfHour: return "30 minutes"
    case .twoHours: return "2 hours"
    case .day: return "24 hours"
    }
  }

  /// What stands at the far end, in the middle and between.
  var ticks: [String] {
    switch self {
    case .halfHour: return ["30 min ago", "20 min", "10 min", "now"]
    case .twoHours: return ["2 h ago", "80 min", "40 min", "now"]
    case .day: return ["24 h ago", "16 h", "8 h", "now"]
    }
  }
}

/// Runs drawn over time, each a button that opens it.
struct RunTimeline: View, Equatable {
  let bars: [TimelineBar]
  let range: TimelineRange
  var selection: String?
  /// The rows there is room for at least, so that what is around does not move as runs come and go.
  var leastRows = 1
  let open: (String) -> Void

  /// Not of `open`, so that a second that moves nothing draws nothing. It asks for the same thing each time.
  nonisolated static func == (one: Self, other: Self) -> Bool {
    one.bars == other.bars && one.range == other.range && one.selection == other.selection
      && one.leastRows == other.leastRows
  }

  private static let bar: CGFloat = 8
  private static let gap: CGFloat = 4
  /// The width a run is drawn with at least.
  private static let least: CGFloat = 4

  var body: some View {
    let rows = max(leastRows, (bars.map(\.row).max() ?? 0) + 1)
    VStack(alignment: .leading, spacing: 4) {
      GeometryReader { room in
        ZStack(alignment: .topLeading) {
          ForEach(range.ticks.indices, id: \.self) { at in
            Rectangle().fill(.quaternary).frame(width: 1)
              .offset(x: (room.size.width - 1) * CGFloat(at) / CGFloat(range.ticks.count - 1))
          }
          ForEach(bars) { bar in button(bar, in: room.size.width) }
        }
      }
      .frame(height: CGFloat(rows) * (Self.bar + Self.gap) + Self.gap)
      .accessibilityElement(children: .contain)
      .accessibilityLabel(Text(verbatim: "The last \(range.word)"))
      axis
      legend
    }
  }

  private func button(_ bar: TimelineBar, in width: CGFloat) -> some View {
    let isPoint = bar.start == bar.end && !bar.isLive
    let drawn = isPoint ? Self.bar : max(Self.least, (bar.end - bar.start) * width)
    // A run at the edge is moved in, not cut.
    let x = min(max(0, isPoint ? bar.start * width - drawn / 2 : bar.start * width), width - drawn)
    let isChosen = bar.localName != nil && bar.localName == selection
    return Button {
      bar.localName.map(open)
    } label: {
      shape(isPoint)
        .fill(bar.isLive ? liveColor : bar.mark.color)
        .overlay(shape(isPoint).stroke(.primary, lineWidth: isChosen ? 1.5 : 0))
        .frame(width: drawn, height: Self.bar)
        .padding(.vertical, Self.gap / 2)
        .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .disabled(bar.localName == nil)
    .help(Text(verbatim: bar.label))
    .accessibilityLabel(Text(verbatim: bar.label))
    .accessibilityAddTraits(isChosen ? .isSelected : [])
    .offset(x: x, y: CGFloat(bar.row) * (Self.bar + Self.gap) + Self.gap / 2)
  }

  /// A square on its corner for a run that never ran, so that it is not taken for a short one.
  private func shape(_ isPoint: Bool) -> AnyShape {
    isPoint ? AnyShape(Diamond()) : AnyShape(RoundedRectangle(cornerRadius: 2))
  }

  private var axis: some View {
    GeometryReader { room in
      ForEach(range.ticks.indices, id: \.self) { at in
        let isFirst = at == 0
        let isLast = at == range.ticks.count - 1
        Text(verbatim: range.ticks[at])
          .frame(width: 80, alignment: isFirst ? .leading : isLast ? .trailing : .center)
          .offset(
            x: room.size.width * CGFloat(at) / CGFloat(range.ticks.count - 1) - (isFirst ? 0 : isLast ? 80 : 40))
      }
    }
    .frame(height: 13)
    .font(.caption2).foregroundStyle(.secondary).accessibilityHidden(true)
  }

  /// A word for each colour that is there, on two lines where one has no room for them.
  private var legend: some View {
    let marks = [Mark.ok, .error, .neutral, .warning].filter { mark in
      bars.contains { !$0.isLive && $0.mark == mark }
    }
    let live = bars.filter(\.isLive)
    let word = live.allSatisfy(\.hasCommand) ? "running" : "in a slot"
    let words = (live.isEmpty ? [] : [(liveColor, word)]) + marks.map { ($0.color, $0.word) }
    return ViewThatFits(in: .horizontal) {
      line(words)
      VStack(alignment: .leading, spacing: 2) {
        line(words.dropLast())
        line(words.suffix(1))
      }
    }
    .font(.caption2).foregroundStyle(.secondary)
  }

  private func line(_ words: some Collection<(Color, String)>) -> some View {
    HStack(spacing: 10) {
      ForEach(Array(words.enumerated()), id: \.offset) { _, word in entry(word.0, word.1) }
    }
    .fixedSize()
  }

  private func entry(_ color: Color, _ word: String) -> some View {
    HStack(spacing: 4) {
      RoundedRectangle(cornerRadius: 2).fill(color).frame(width: 8, height: 8)
      Text(verbatim: word)
    }
    .accessibilityElement(children: .combine)
  }
}

private struct Diamond: Shape {
  func path(in rect: CGRect) -> Path {
    Path { path in
      path.move(to: CGPoint(x: rect.midX, y: rect.minY))
      path.addLine(to: CGPoint(x: rect.maxX, y: rect.midY))
      path.addLine(to: CGPoint(x: rect.midX, y: rect.maxY))
      path.addLine(to: CGPoint(x: rect.minX, y: rect.midY))
      path.closeSubpath()
    }
  }
}
