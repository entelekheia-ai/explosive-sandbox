// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import SandboxKit
import SwiftUI

private let menuWidth: CGFloat = 320

/// What the menu-bar extra shows: what works now, the slots, who waits, the last half hour and the last runs.
public struct MenuView: View {
  /// What the menu asks of the app.
  public struct Actions {
    let openRun: (String) -> Void
    let openInOrchard: (Entry) -> Void
    let openHistory: () -> Void
    let openSettings: () -> Void
    let openConnect: () -> Void
    let startSystem: (_ installsKernel: Bool) -> Void
    let quit: () -> Void

    /// `openRun` is given a name of a run's form.
    public init(
      openRun: @escaping (String) -> Void, openInOrchard: @escaping (Entry) -> Void,
      openHistory: @escaping () -> Void, openSettings: @escaping () -> Void, openConnect: @escaping () -> Void,
      startSystem: @escaping (_ installsKernel: Bool) -> Void, quit: @escaping () -> Void
    ) {
      self.openRun = openRun
      self.openInOrchard = openInOrchard
      self.openHistory = openHistory
      self.openSettings = openSettings
      self.openConnect = openConnect
      self.startSystem = startSystem
      self.quit = quit
    }
  }

  /// The most slots drawn one by one; more are drawn as one level.
  private static let maxSegments: UInt32 = 12
  private static let lastRuns = 4

  private let state: QueueState
  private let system: StartOffer?
  private let connect: ConnectOffer?
  private let now: Date
  private let offered: Set<String>
  private let note: String?
  private let stop: StopAction
  private let maxHeight: CGFloat
  private let isAnimated: Bool
  private let actions: Actions

  /// `system` offers the start of the container system, and `connect` to connect to Claude Code. `offered` names the runs that can be opened in Orchard, and `note` says why one just was not. The menu is as
  /// high as what it holds, and at most `maxHeight`, past which it scrolls.
  public init(
    state: QueueState, system: StartOffer?, connect: ConnectOffer?, now: Date, offered: Set<String>, note: String?, stop: StopAction, maxHeight: CGFloat, isAnimated: Bool,
    actions: Actions
  ) {
    self.state = state
    self.system = system
    self.connect = connect
    self.now = now
    self.offered = offered
    self.note = note
    self.stop = stop
    self.maxHeight = maxHeight
    self.isAnimated = isAnimated
    self.actions = actions
  }

  public var body: some View {
    CappedColumn(maxHeight: maxHeight) {
      ScrollView {
        content.padding(12).frame(width: menuWidth, alignment: .leading)
      }
      VStack(spacing: 0) {
        Divider()
        footer
      }
    }
    .frame(width: menuWidth)
  }

  private var content: some View {
    VStack(alignment: .leading, spacing: 14) {
      if let system {
        // A new one each time the menu opens, so that no choice is left from the last time.
        StartSystemView(offer: system, start: actions.startSystem).modifier(Card()).id(isAnimated)
      }
      if let connect { ConnectOfferView(offer: connect, open: actions.openConnect).modifier(Card()) }
      queue
    }
  }

  @ViewBuilder private var queue: some View {
    if case .current(let status) = state {
      let lists = RunRow.Lists(status)
      VStack(alignment: .leading, spacing: 14) {
        VStack(alignment: .leading, spacing: 8) {
          if lists.running.isEmpty { idle }
          ForEach(lists.running) { row in card(row, isFirst: row.id == lists.running.first?.id) }
          if let note { Message(title: note, isWarning: true).font(.callout) }
          slots(status)
        }
        if !lists.waiting.isEmpty { waiting(lists.waiting) }
        if !lists.ended.isEmpty {
          VStack(alignment: .leading, spacing: 6) {
            title("History")
            RunTimeline(
              bars: Timeline.bars(of: status, now: TimelineRange.halfHour.step(now), range: .halfHour),
              range: .halfHour, open: actions.openRun
            )
            .equatable()
          }
          VStack(alignment: .leading, spacing: 2) {
            title("Last runs").padding(.bottom, 2)
            ForEach(lists.ended.prefix(Self.lastRuns)) { ended($0) }
          }
        }
      }
    } else {
      StateMessage(state: state).padding(.vertical, 4)
    }
  }

  private var idle: some View {
    HStack(spacing: 10) {
      BurstMark(isRunning: false, isAnimated: false)
      Text(verbatim: "Nothing is running.").foregroundStyle(.secondary)
      Spacer(minLength: 0)
    }
    .modifier(Card())
  }

  private func card(_ row: RunRow, isFirst: Bool) -> some View {
    let entry = row.entry
    let left = Shown.timeLeft(of: entry, now: now)
    let work = Shown.work(of: entry)
    return VStack(alignment: .leading, spacing: 8) {
      openButton(row) {
        VStack(alignment: .leading, spacing: 8) {
          HStack(spacing: 10) {
            if isFirst { BurstMark(isRunning: work != .unknown, isAnimated: isAnimated) }
            VStack(alignment: .leading, spacing: 2) {
              Text(verbatim: Shown.name(of: entry)).font(isFirst ? .headline : .body.weight(.medium)).lineLimit(1)
              Small(Self.details(entry))
              SaidView(entry: entry)
            }
            Spacer(minLength: 0)
          }
          HStack(alignment: .firstTextBaseline) {
            Text(verbatim: Shown.worked(entry, now: now).map(Shown.counting) ?? work.word)
              .font(isFirst ? .title2.weight(.medium) : .body.weight(.medium)).monospacedDigit()
            Spacer(minLength: 8)
            Small(work == .unknown ? work.word : TimeLeftView.text(left))
          }
          if let left { TimeLeftView(left: left, timeoutMs: entry.timeoutMs ?? 0) }
        }
      }
      if let name = row.localName {
        HStack(alignment: .top) {
          if offered.contains(name) {
            Button {
              actions.openInOrchard(entry)
            } label: {
              Text(verbatim: "Open in Orchard")
            }
            .controlSize(.small)
          }
          StopView(name: name, isStarted: work == .running, action: stop)
        }
      }
    }
    .modifier(Card())
  }

  static func details(_ entry: Entry) -> String {
    let details = joined(Shown.plain(entry.backend), entry.ceilingMib.map { "\($0) MiB" } ?? "")
    return details.isEmpty ? "no details" : details
  }

  private func slots(_ status: Status) -> some View {
    let budget = status.budget
    let count = UInt32(clamping: status.holders.count)
    let words = "\(count) of \(budget.maxConcurrent) slots"
    return VStack(alignment: .leading, spacing: 8) {
      if (1...Self.maxSegments).contains(budget.maxConcurrent) {
        HStack(spacing: 4) {
          ForEach(0..<budget.maxConcurrent, id: \.self) { at in
            Capsule().fill(at < count ? AnyShapeStyle(liveColor) : AnyShapeStyle(.quaternary)).frame(height: 4)
          }
        }
        .accessibilityElement()
        .accessibilityLabel(Text(verbatim: words))
      } else {
        Level(share: Double(count) / Double(max(1, budget.maxConcurrent)), label: words)
      }
      UseView(status: status)
    }
  }

  private func waiting(_ rows: [RunRow]) -> some View {
    VStack(alignment: .leading, spacing: 2) {
      title("\(rows.count) waiting").padding(.bottom, 2)
      ForEach(rows) { row in
        VStack(alignment: .leading, spacing: 4) {
          openButton(row) {
            VStack(alignment: .leading, spacing: 1) {
              HStack(spacing: 8) {
                Text(verbatim: Shown.name(of: row.entry)).lineLimit(1)
                Spacer(minLength: 8)
                Small(Shown.counting(row.entry.elapsedMs)).fixedSize()
              }
              let reason = Shown.waitsFor(row.entry)
              if !reason.isEmpty { Note(reason) }
              SaidView(entry: row.entry)
            }
          }
          .buttonStyle(RowButton())
          if let name = row.localName { StopView(name: name, isStarted: false, action: stop) }
        }
      }
    }
  }

  private func ended(_ row: RunRow) -> some View {
    openButton(row) {
      HStack(alignment: .firstTextBaseline, spacing: 8) {
        MarkView(mark: Shown.mark(of: row.entry))
        VStack(alignment: .leading, spacing: 1) {
          HStack(spacing: 8) {
            Text(verbatim: Shown.name(of: row.entry)).lineLimit(1)
            Spacer(minLength: 0)
            Small(Shown.ago(row.entry, now: now)).fixedSize()
          }
          OutcomeView(entry: row.entry)
        }
      }
    }
    .buttonStyle(RowButton())
  }

  /// The verdict, and what of it says the most on one line.
  static func outcome(_ entry: Entry) -> String {
    let verdict = Shown.verdict(of: entry)
    if entry.verdict == "refused" { return joined(verdict, Shown.plain(entry.refusalKey)) }
    return joined(verdict, Shown.duration(entry.durationMs), entry.peakMib.map { "\($0) MiB" } ?? "")
  }

  private func title(_ text: String) -> some View {
    Text(verbatim: text).font(.subheadline.weight(.semibold)).accessibilityAddTraits(.isHeader)
  }

  /// A button on `row`'s run; only its label when the entry names none.
  private func openButton(_ row: RunRow, @ViewBuilder label: () -> some View) -> some View {
    Button {
      row.localName.map(actions.openRun)
    } label: {
      label().contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .allowsHitTesting(row.localName != nil)
    .accessibilityElement(children: .combine)
  }

  private var footer: some View {
    HStack(spacing: 4) {
      command("Open history", actions.openHistory)
      Spacer(minLength: 0)
      command("Settings", actions.openSettings)
      command("Quit", actions.quit)
    }
    .padding(.horizontal, 6).padding(.vertical, 6)
  }

  private func command(_ name: String, _ action: @escaping () -> Void) -> some View {
    Button(action: action) { Text(verbatim: name).padding(.horizontal, 6).padding(.vertical, 3) }
      .buttonStyle(RowButton(inset: 0))
  }
}

/// The ground of what works now.
private struct Card: ViewModifier {
  func body(content: Content) -> some View {
    content
      .padding(10)
      .background(RoundedRectangle(cornerRadius: 8).fill(.quaternary.opacity(0.5)))
      .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.quaternary))
  }
}

/// A row that says it can be clicked when the pointer is on it.
private struct RowButton: ButtonStyle {
  /// How far the ground reaches past the row on each side, so that the text stays in line with the titles.
  var inset: CGFloat = 6

  func makeBody(configuration: Configuration) -> some View { Row(configuration: configuration, inset: inset) }

  private struct Row: View {
    let configuration: Configuration
    let inset: CGFloat
    @State private var isPointedAt = false

    var body: some View {
      configuration.label
        .padding(.vertical, inset / 2)
        .background(
          RoundedRectangle(cornerRadius: 5)
            .fill(.primary.opacity(configuration.isPressed ? 0.15 : isPointedAt ? 0.08 : 0))
            .padding(.horizontal, -inset)
        )
        .onHover { isPointedAt = $0 }
    }
  }
}

/// A part that scrolls above one that does not, as high as both and at most `maxHeight`.
private struct CappedColumn: Layout {
  let maxHeight: CGFloat

  private func heights(_ width: CGFloat?, _ parts: Subviews) -> (top: CGFloat, bottom: CGFloat) {
    let whole = ProposedViewSize(width: width, height: nil)
    let bottom = parts[1].sizeThatFits(whole).height
    return (min(parts[0].sizeThatFits(whole).height, max(0, maxHeight - bottom)), bottom)
  }

  func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
    let (top, bottom) = heights(proposal.width, subviews)
    return CGSize(width: proposal.width ?? menuWidth, height: top + bottom)
  }

  func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
    let (top, bottom) = heights(bounds.width, subviews)
    subviews[0].place(at: bounds.origin, proposal: ProposedViewSize(width: bounds.width, height: top))
    subviews[1].place(
      at: CGPoint(x: bounds.minX, y: bounds.minY + top), proposal: ProposedViewSize(width: bounds.width, height: bottom)
    )
  }
}
