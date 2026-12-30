// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import SandboxKit
import SwiftUI

/// "Open in Orchard" for the runs of the window.
public struct OrchardAction {
  let offered: Set<String>
  let note: String?
  let open: (Entry) -> Void

  /// `offered` names the runs that can be opened, and `note` says why one just was not.
  public init(offered: Set<String> = [], note: String? = nil, open: @escaping (Entry) -> Void = { _ in }) {
    self.offered = offered
    self.note = note
    self.open = open
  }
}

/// The sign of a run in the queue. Only one whose command is known of has the one of a run at work.
func liveSymbol(_ entry: Entry, isWaiting: Bool) -> String {
  if isWaiting { return "hourglass" }
  return Shown.work(of: entry) == .unknown ? "square.dashed" : "play.circle.fill"
}

/// The run that was chosen, or why it is not shown.
struct RunStateView: View {
  let state: RunState
  let now: Date
  let orchard: OrchardAction
  let stop: StopAction
  let verify: VerifyAction
  let certificate: CertificateAction
  @Binding var part: RunPart

  var body: some View {
    switch state {
    case .found(let run):
      RunView(run: run, now: now, orchard: orchard, stop: stop, verify: verify, certificate: certificate, part: $part)
    case .none:
      centred { Text(verbatim: "Choose a run to see it.").foregroundStyle(.secondary) }
    case .loading:
      centred {
        HStack(spacing: 8) {
          ProgressView().controlSize(.small)
          Text(verbatim: "Reading the run…").foregroundStyle(.secondary)
        }
      }
    case .unanswered:
      centred {
        Message(
          title: "The run cannot be read now.", detail: "The queue does not answer. Another process may hold its lock.",
          isWarning: true)
      }
    case .notFound(let wasLive):
      centred {
        Message(
          title: wasLive ? "The run is gone." : "Run not found.",
          detail: wasLive
            ? "It left the queue, and the journal has no record of it."
            : "Neither the queue nor the journal has it. The journal keeps the last runs only.",
          isWarning: true)
      }
    case .refused(let key, let reason):
      centred {
        Message(
          title: "The run cannot be read.", detail: StateMessage.refusal(key: key, reason: reason), isWarning: true)
      }
    }
  }

  private func centred(@ViewBuilder _ content: () -> some View) -> some View {
    content().padding(24).frame(maxWidth: .infinity, maxHeight: .infinity)
  }
}

/// The parts of a run's view.
enum RunPart: String, CaseIterable {
  case details, output, errors, files
}

/// One run: how it ended above, and below it its details, what it printed or what it changed.
struct RunView: View {
  let run: ShownRun
  let now: Date
  let orchard: OrchardAction
  let stop: StopAction
  let verify: VerifyAction
  let certificate: CertificateAction
  @Binding var part: RunPart
  /// The chosen file, by its place.
  @State private var file: Int?
  /// The run whose whole command was asked for.
  @State private var unfolded: String?

  private var entry: Entry { run.run.entry }

  var body: some View {
    // Not made in the loop: SwiftUI keeps the picker's closure after the window is gone, and it would keep the run.
    let names = RunPart.allCases.map { (part: $0, name: name($0)) }
    return VStack(alignment: .leading, spacing: 0) {
      header.padding(.horizontal, 16).padding(.top, 14).padding(.bottom, 10)
      Picker(selection: $part) {
        ForEach(names, id: \.part) { Text(verbatim: $0.name).tag($0.part) }
      } label: {
        Text(verbatim: "Part")
      }
      .pickerStyle(.segmented).labelsHidden()
      .padding(.horizontal, 16).padding(.bottom, 10)
      Divider()
      content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        // The next run's files are others, whose places say nothing of this one's.
        .onChange(of: entry.id) { file = nil }
    }
  }

  private func name(_ part: RunPart) -> String {
    switch part {
    case .details: return "Details"
    case .output: return "Output"
    case .errors: return "Errors"
    case .files:
      let count = UInt64(run.files.count) + run.run.changedFilesLeftOut
      return count == 0 ? "Files" : "Files (\(count))"
    }
  }

  // MARK: How it stands

  private var header: some View {
    VStack(alignment: .leading, spacing: 6) {
      Text(verbatim: Shown.name(of: entry)).font(.title3.weight(.semibold)).lineLimit(1)
        .accessibilityAddTraits(.isHeader)
      if run.isLive {
        live
      } else {
        HStack(spacing: 6) {
          MarkView(mark: Shown.mark(of: entry))
          Text(verbatim: Shown.verdict(of: entry)).fontWeight(.medium).lineLimit(1)
          Small(joined(took, Shown.plain(entry.backend), Shown.ago(entry, now: now)))
        }
      }
      if let why {
        Text(verbatim: why).font(.callout).lineLimit(4).fixedSize(horizontal: false, vertical: true)
          .textSelection(.enabled)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  @ViewBuilder private var live: some View {
    let left = Shown.timeLeft(of: entry, now: now)
    let isWaiting = run.run.isWaiting
    let time = Shown.counting(isWaiting ? entry.elapsedMs : Shown.worked(entry, now: now))
    HStack(spacing: 6) {
      Image(systemName: liveSymbol(entry, isWaiting: isWaiting))
        .foregroundStyle(isWaiting ? Color.secondary : liveColor).accessibilityHidden(true)
      Text(verbatim: isWaiting ? "waiting for a slot" : Shown.work(of: entry).word).fontWeight(.medium)
      Small(joined(time, Shown.plain(entry.backend)))
      Spacer(minLength: 8)
      Small(TimeLeftView.text(left))
    }
    if let left { TimeLeftView(left: left, timeoutMs: entry.timeoutMs ?? 0) }
    if !isWaiting, Shown.work(of: entry) == .unknown {
      Note("The slot does not say whether a command runs in it. It is reserved, or an earlier version holds it.")
    }
    if isWaiting, !Shown.waitsFor(entry).isEmpty { Note("It waits \(Shown.waitsFor(entry)).") }
    if let name = entry.localName {
      HStack(alignment: .top) {
        if orchard.offered.contains(name) {
          Button {
            orchard.open(entry)
          } label: {
            Text(verbatim: "Open in Orchard")
          }
          .controlSize(.small)
        }
        StopView(name: name, isStarted: !isWaiting && Shown.work(of: entry) == .running, action: stop)
      }
    }
    if let note = orchard.note { Message(title: note, isWarning: true).font(.callout) }
  }

  /// How long it took; nothing for a run that never ran.
  private var took: String { entry.verdict == "refused" ? "" : Shown.duration(entry.durationMs) }

  /// Why the run was refused or interrupted.
  private var why: String? {
    if entry.refusalReason != nil || entry.refusalKey != nil {
      return StateMessage.refusal(key: entry.refusalKey, reason: Shown.plain(entry.refusalReason, max: 1000))
    }
    return entry.interruption.map { Shown.plain($0, max: 1000) }
  }

  // MARK: Its parts

  @ViewBuilder private var content: some View {
    switch part {
    case .details: details
    case .output: text(run.stdout, "output", bytes: entry.neverStored?.stdoutBytes)
    case .errors: text(run.stderr, "error output", bytes: entry.neverStored?.stderrBytes)
    case .files: files
    }
  }

  private var details: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 16) {
        section("Command") {
          let said = Shown.said(of: entry)
          if !said.isEmpty { Text(verbatim: said).textSelection(.enabled) }
          if let command = run.command {
            let isLong = command.utf8.count > 400 || command.utf8.reduce(0) { $1 == 0x0A ? $0 + 1 : $0 } >= 6
            let isWhole = !isLong || unfolded == entry.id
            Text(verbatim: command).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
              .lineLimit(isWhole ? nil : 6)
              .frame(maxWidth: .infinity, alignment: .leading)
              .padding(8)
              .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary.opacity(0.5)))
            if isLong {
              Button {
                unfolded = isWhole ? nil : entry.id
              } label: {
                Text(verbatim: isWhole ? "Show less" : "Show the whole command")
              }
              .controlSize(.small)
            }
            if run.run.argvCut { cut("This is not the whole command.") }
          } else {
            Note(
              entry.neverStored == nil
                ? "The command was not stored." : "The command was never stored: the run asked for that.")
          }
        }
        if let ran = run.whatRan {
          section("What ran") { WhatRanView(run: run, ran: ran, verify: verify, certificate: certificate) }
        }
        section("What happened") {
          facts([
            ("Duration", took),
            ("Waited for a slot", Shown.duration(entry.queuedMs)),
            ("Memory now", entry.usage?.memoryMib.map { "\($0) MiB" } ?? ""),
            ("Of the Mac's memory", entry.usage.map { "\($0.hostMib) MiB" } ?? ""),
            ("Memory peak", run.isLive ? "" : Shown.peak(entry.peakMib)),
            ("Disk peak", run.isLive ? "" : Shown.peak(entry.diskPeakMib)),
            ("Memory reserved", entry.ceilingMib.map { "\($0) MiB" } ?? ""),
            ("Timeout", Shown.duration(entry.timeoutMs)),
            ("Exit code", entry.exitCode.map { "\($0)" } ?? ""),
            ("Signal", entry.signal.map { "\($0)" } ?? ""),
            ("Backend", Shown.plain(entry.backend)),
            ("Started from", Shown.plain(entry.entry)),
            ("Ended", Shown.moment(of: entry)),
            ("Name", Shown.plain(entry.localName, max: 100)),
          ])
        }
        if let sizes = entry.neverStored {
          section("Never stored") {
            Note("The run was made with --secure, so only the sizes of what it printed and changed were kept.")
            facts([
              ("Output", Shown.size(sizes.stdoutBytes)), ("Error output", Shown.size(sizes.stderrBytes)),
              ("Changed files", "\(sizes.changedFiles), \(Shown.size(sizes.changedFilesBytes))"),
            ])
          }
        }
        if !run.isLive {
          section("Enforced") {
            let enforced = entry.enforced ?? []
            if enforced.isEmpty { Note("The record does not say what was enforced.") }
            facts(enforced.map { (Shown.plain($0.name), Shown.plain($0.value)) })
            if enforced.contains(where: { $0.name == "disk" && $0.value == "soft" }) {
              Note("The disk ceiling was soft: your Mac measured the folder and could be late. With “hard”, the system refuses the write.")
            }
          }
        }
      }
      .padding(16)
      .frame(maxWidth: .infinity, alignment: .leading)
    }
  }

  private func section(_ title: String, @ViewBuilder _ content: () -> some View) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      Text(verbatim: title).font(.subheadline.weight(.semibold)).accessibilityAddTraits(.isHeader)
      content()
    }
  }

  /// Names and values in two columns, without those that have no value.
  private func facts(_ facts: [(name: String, value: String)]) -> some View {
    Grid(alignment: .topLeading, horizontalSpacing: 12, verticalSpacing: 4) {
      ForEach(Array(facts.enumerated()).filter { !$0.element.value.isEmpty }, id: \.offset) { _, fact in
        GridRow {
          Text(verbatim: fact.name).foregroundStyle(.secondary).frame(width: 130, alignment: .leading)
          Text(verbatim: fact.value).monospacedDigit().textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
      }
    }
    .font(.callout)
  }

  private func cut(_ words: String) -> some View {
    HStack(spacing: 6) {
      Image(systemName: "scissors").accessibilityHidden(true)
      Text(verbatim: words)
    }
    .font(.caption).foregroundStyle(.secondary)
  }

  @ViewBuilder private func text(_ text: ShownRun.Text?, _ what: String, bytes: UInt64?) -> some View {
    if let text {
      if text.text.isEmpty && text.isWhole {
        absent("The run printed no \(what).")
      } else {
        VStack(alignment: .leading, spacing: 0) {
          if !text.isWhole {
            cut("The run's \(what) may not be whole here.").padding(.horizontal, 16).padding(.vertical, 6)
          }
          PlainTextView(text: text.text, label: "The run's \(what)")
        }
      }
    } else if let bytes {
      absent("The \(what) was never stored: the run was made with --secure. It had \(Shown.size(bytes)).")
    } else if run.isLive {
      absent("The \(what) can be read once the run ends.")
    } else {
      absent("The record has no \(what).")
    }
  }

  private func absent(_ words: String) -> some View {
    Text(verbatim: words).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(16)
  }

  @ViewBuilder private var files: some View {
    let leftOut = run.run.changedFilesLeftOut
    if let sizes = entry.neverStored {
      absent(
        "The changed files were never stored: the run was made with --secure. There were "
          + "\(sizes.changedFiles), of \(Shown.size(sizes.changedFilesBytes))."
      )
    } else if run.isLive {
      absent("The changed files can be read once the run ends.")
    } else if run.files.isEmpty && leftOut == 0 {
      absent(
        run.stdout?.isWhole == false
          ? "The record has no changed files, and may not be whole." : "The run changed no files.")
    } else {
      let shown = run.files.first { $0.id == file } ?? run.files.first
      VStack(alignment: .leading, spacing: 0) {
        List(selection: Binding(get: { shown?.id }, set: { file = $0 })) {
          ForEach(run.files) { file in
            Text(verbatim: file.path.isEmpty ? "(a file with no path)" : file.path)
              .font(.system(.callout, design: .monospaced)).lineLimit(1).truncationMode(.middle)
              .padding(.leading, 8)
          }
        }
        .listStyle(.plain)
        .frame(height: min(140, CGFloat(max(1, run.files.count)) * 24 + 8))
        .accessibilityLabel(Text(verbatim: "Changed files"))
        Divider()
        if leftOut > 0 {
          cut("\(leftOut) more \(leftOut == 1 ? "file is" : "files are") not here, for the size.")
            .padding(.horizontal, 16).padding(.vertical, 6)
        }
        if let content = shown?.content {
          if !content.isWhole { cut("This is not the whole file.").padding(.horizontal, 16).padding(.vertical, 6) }
          PlainTextView(text: content.text, label: "The file's content")
        } else if shown != nil {
          absent("This is a binary file, whose content is not kept.")
        }
      }
    }
  }
}
