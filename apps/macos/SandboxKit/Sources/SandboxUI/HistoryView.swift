// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import SandboxKit
import SwiftUI

/// What the window shows: the runs beside the one chosen, then the timeline, then how many runs there are at most.
public struct HistoryView: View {
  /// The least the window can be made, without its title.
  public static let leastSize = CGSize(width: 680, height: 440)

  private let state: QueueState
  private let system: StartOffer?
  private let startSystem: (_ installsKernel: Bool) -> Void
  private let run: RunState
  private let selection: String?
  private let now: Date
  private let orchard: OrchardAction
  private let stop: StopAction
  private let verify: VerifyAction
  private let certificate: CertificateAction
  private let choose: (String) -> Void
  @State private var range: TimelineRange
  @State private var part: RunPart
  /// The last run chosen in the list itself, which then needs no scrolling.
  @State private var chosenInList: String?

  /// `orchard`, `stop`, `verify` and `certificate` are for the run that is shown. `choose` is given the name of the run a person chose in the list or the timeline, which `selection` then is.
  public init(
    state: QueueState, system: StartOffer?, run: RunState, selection: String?, now: Date, orchard: OrchardAction, stop: StopAction,
    verify: VerifyAction, certificate: CertificateAction,
    startSystem: @escaping (_ installsKernel: Bool) -> Void, choose: @escaping (String) -> Void
  ) {
    self.init(
      state: state, system: system, run: run, selection: selection, now: now, range: .halfHour, part: .details,
      orchard: orchard, stop: stop, verify: verify, certificate: certificate, startSystem: startSystem, choose: choose)
  }

  init(
    state: QueueState, system: StartOffer? = nil, run: RunState, selection: String?, now: Date, range: TimelineRange,
    part: RunPart, orchard: OrchardAction = OrchardAction(), stop: StopAction = StopAction(),
    verify: VerifyAction = VerifyAction(), certificate: CertificateAction = CertificateAction(),
    startSystem: @escaping (_ installsKernel: Bool) -> Void = { _ in }, choose: @escaping (String) -> Void = { _ in }
  ) {
    self.state = state
    self.system = system
    self.startSystem = startSystem
    self.run = run
    self.selection = selection
    self.now = now
    self.orchard = orchard
    self.stop = stop
    self.verify = verify
    self.certificate = certificate
    self.choose = choose
    _range = State(initialValue: range)
    _part = State(initialValue: part)
  }

  public var body: some View {
    VStack(spacing: 0) {
      if let system {
        StartSystemView(offer: system, start: startSystem).padding(.horizontal, 16).padding(.vertical, 10)
        Divider()
      }
      if isEmpty && selection == nil {
        empty
      } else {
        HSplitView {
          list.frame(minWidth: 260, maxWidth: 420, maxHeight: .infinity)
          RunStateView(
            state: run, now: now, orchard: orchard, stop: stop, verify: verify, certificate: certificate, part: $part
          )
            .frame(minWidth: 400, maxWidth: .infinity, maxHeight: .infinity)
            // The list begins at its least width, and the run has the rest.
            .layoutPriority(1)
        }
      }
      Divider()
      if case .current(let status) = state, !isEmpty {
        UseView(status: status).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.vertical, 8)
        Divider()
        timeline(status).padding(.horizontal, 16).padding(.vertical, 10)
        Divider()
      }
      Small("Showing the last 250 runs")
        .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.vertical, 6)
    }
    .frame(minWidth: Self.leastSize.width, minHeight: Self.leastSize.height)
  }

  /// Whether the state is known and has no run in it.
  private var isEmpty: Bool {
    guard case .current(let status) = state else { return false }
    return status.holders.isEmpty && status.waiters.isEmpty && status.recent.isEmpty
  }

  private var empty: some View {
    VStack(spacing: 8) {
      BurstMark(isRunning: false, isAnimated: false)
      Text(verbatim: "No run yet").font(.headline)
      Text(verbatim: "A run appears here as soon as it starts.").foregroundStyle(.secondary)
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .accessibilityElement(children: .combine)
  }

  @ViewBuilder private var list: some View {
    if case .current(let status) = state {
      let lists = RunRow.Lists(status)
      if lists.all.isEmpty {
        // Beside a run a link chose; with none chosen the whole window says it.
        Text(verbatim: "No run yet.").foregroundStyle(.secondary).frame(maxWidth: .infinity, maxHeight: .infinity)
      } else {
        // Asked of the rows and not kept: a row with no run cannot be chosen, and the run chosen elsewhere is.
        let chosen = Binding<String?>(
          get: { selection },
          set: { id in
            guard let name = lists.all.first(where: { $0.id == id })?.localName else { return }
            chosenInList = name
            choose(name)
          })
        ScrollViewReader { scroll in
          List(selection: chosen) {
            section(Shown.title(ofHolders: lists.running.map(\.entry)), lists.running, .holder)
            section("Waiting", lists.waiting, .waiter)
            section("Ended", lists.ended, .ended)
          }
          .listStyle(.inset)
          .accessibilityLabel(Text(verbatim: "Runs"))
          .onChange(of: selection) { _, name in
            reach(name, scroll)
            if name != chosenInList { chosenInList = nil }
          }
          // A link chooses a run before there is a list.
          .onAppear { reach(selection, scroll) }
        }
      }
    } else {
      StateMessage(state: state).padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
  }

  /// Brings the run `name`, chosen elsewhere, to the middle of the list, where no title of a section covers it.
  private func reach(_ name: String?, _ scroll: ScrollViewProxy) {
    guard let name, name != chosenInList else { return }
    Task { @MainActor in
      // Again once the rows on the way have been measured: the first time goes by a guess of their height.
      for _ in 0..<2 {
        try? await Task.sleep(nanoseconds: 50_000_000)
        scroll.scrollTo(name, anchor: .center)
      }
    }
  }

  @ViewBuilder private func section(_ name: String, _ rows: [RunRow], _ place: HistoryRow.Place) -> some View {
    if !rows.isEmpty {
      Section {
        ForEach(rows) { HistoryRow(entry: $0.entry, place: place, now: now) }
      } header: {
        Text(verbatim: name)
      }
    }
  }

  private func timeline(_ status: Status) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      HStack {
        Text(verbatim: "History").font(.subheadline.weight(.semibold)).accessibilityAddTraits(.isHeader)
        Spacer(minLength: 8)
        Picker(selection: $range) {
          ForEach(TimelineRange.allCases, id: \.self) { Text(verbatim: $0.word).tag($0) }
        } label: {
          Text(verbatim: "Range")
        }
        .pickerStyle(.segmented).labelsHidden().controlSize(.small).fixedSize()
      }
      RunTimeline(
        bars: Timeline.bars(of: status, now: range.step(now), range: range), range: range, selection: selection,
        leastRows: 3, open: choose
      )
      .equatable()
    }
  }
}

/// What the caller says a run is for and, under it, the command itself: never the one without the other.
struct SaidView: View {
  let entry: Entry

  var body: some View {
    let said = Shown.said(of: entry)
    if !said.isEmpty, let argv = entry.argv {
      VStack(alignment: .leading, spacing: 1) {
        Small(said).lineLimit(1)
        Text(verbatim: Shown.plain(Shown.command(argv), max: 200))
          .font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1)
      }
    }
  }
}

/// A run in the list: its name, how it stands, and its command when the status has it.
private struct HistoryRow: View {
  let entry: Entry
  /// The list it is in. The entry alone does not say it when its data is missing.
  let place: Place
  let now: Date

  enum Place { case holder, waiter, ended }

  var body: some View {
    let isWaiting = place == .waiter
    let isLive = place != .ended
    HStack(alignment: .firstTextBaseline, spacing: 8) {
      if isLive {
        Image(systemName: liveSymbol(entry, isWaiting: isWaiting))
          .foregroundStyle(isWaiting ? Color.secondary : liveColor).frame(width: 16).accessibilityHidden(true)
      } else {
        MarkView(mark: Shown.mark(of: entry))
      }
      VStack(alignment: .leading, spacing: 2) {
        HStack(spacing: 8) {
          Text(verbatim: Shown.name(of: entry)).lineLimit(1)
          Spacer(minLength: 0)
          Small(isLive ? "" : Shown.ago(entry, now: now)).fixedSize()
        }
        if isLive {
          let time = Shown.counting(isWaiting ? entry.elapsedMs : Shown.worked(entry, now: now))
          Small(joined(isWaiting ? "waiting" : Shown.work(of: entry).word, time, Shown.plain(entry.backend)))
          SaidView(entry: entry)
        } else {
          OutcomeView(entry: entry)
          if Shown.said(of: entry).isEmpty { command } else { SaidView(entry: entry) }
        }
      }
    }
    .padding(.vertical, 2)
    .accessibilityElement(children: .combine)
  }

  @ViewBuilder private var command: some View {
    if let argv = entry.argv {
      HStack(spacing: 4) {
        Text(verbatim: Shown.plain(Shown.command(argv), max: 200))
          .font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1)
        if entry.clipped { Small("(cut)").fixedSize() }
      }
    } else {
      Small("no command stored")
    }
  }
}
