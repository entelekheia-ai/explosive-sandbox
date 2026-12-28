// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import SandboxKit
import SwiftUI

/// Checking what ran, as a window asks for it.
public struct VerifyAction {
  let states: [String: VerifyModel.State]
  let choice: VerifyModel.Choice?
  let isNever: Bool
  let verify: (RunFolder) -> Void
  let answer: (RunFolder, VerifyModel.Choice) -> Void
  let choose: (VerifyModel.Choice) -> Void
  let cancel: (String) -> Void
  let stop: (String) -> Void

  /// `states` are by the identifier of the run. `isNever` says that the policy keeps every check offline.
  public init(
    states: [String: VerifyModel.State] = [:], choice: VerifyModel.Choice? = nil, isNever: Bool = false,
    verify: @escaping (RunFolder) -> Void = { _ in },
    answer: @escaping (RunFolder, VerifyModel.Choice) -> Void = { _, _ in },
    choose: @escaping (VerifyModel.Choice) -> Void = { _ in }, cancel: @escaping (String) -> Void = { _ in },
    stop: @escaping (String) -> Void = { _ in }
  ) {
    self.states = states
    self.choice = choice
    self.isNever = isNever
    self.verify = verify
    self.answer = answer
    self.choose = choose
    self.cancel = cancel
    self.stop = stop
  }
}

/// What ran, apart from what happened: what the record says, the answer that stands, and the button that asks for one.
struct WhatRanView: View {
  let run: ShownRun
  let ran: ShownWhatRan
  let verify: VerifyAction
  let certificate: CertificateAction

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      lines(ran.facts)
      VStack(alignment: .leading, spacing: 2) {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
          if let mark = ran.mark { MarkView(mark: mark) }
          Text(verbatim: ran.headline).fontWeight(.medium).foregroundStyle(ran.isAnswered ? .primary : .secondary)
            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
        if !ran.detail.isEmpty { Note(ran.detail) }
      }
      .accessibilityElement(children: .combine)
      ForEach(Array(ran.reasons.enumerated()), id: \.offset) { _, reason in
        HStack(alignment: .firstTextBaseline, spacing: 6) {
          MarkView(mark: reason.mark ?? .neutral)
          Text(verbatim: reason.text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
        .font(.callout)
      }
      lines(ran.vouched)
      if !ran.summary.isEmpty { Note("In the words of verify: \(ran.summary)").textSelection(.enabled) }
      if let target = RunFolder(run) { VerifyView(target: target, isAnswered: ran.isAnswered, action: verify) }
      CertificateView(run: run, action: certificate)
    }
  }

  /// Names and what is said of them, in the columns of the run's other facts.
  @ViewBuilder private func lines(_ lines: [ShownWhatRan.Line]) -> some View {
    if !lines.isEmpty {
      Grid(alignment: .topLeading, horizontalSpacing: 12, verticalSpacing: 4) {
        ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
          GridRow {
            Text(verbatim: line.name).foregroundStyle(.secondary).frame(width: 130, alignment: .leading)
            HStack(alignment: .firstTextBaseline, spacing: 6) {
              if let mark = line.mark { MarkView(mark: mark) }
              Text(verbatim: line.text).monospacedDigit().textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            }
          }
          .accessibilityElement(children: .combine)
        }
      }
      .font(.callout)
    }
  }
}

/// The second line of a run that ended, in a list: what happened, and at its end the answer about what ran, which is never cut.
struct OutcomeView: View {
  let entry: Entry

  var body: some View {
    HStack(spacing: 4) {
      Small(MenuView.outcome(entry))
      if let (word, mark) = ShownWhatRan.result(of: entry) {
        Spacer(minLength: 4)
        Image(systemName: mark.symbol).symbolRenderingMode(.hierarchical).foregroundStyle(mark.color).font(.caption)
          .accessibilityHidden(true)
        Small(word).fixedSize()
      }
    }
  }
}

/// The button that checks what ran, which becomes the question about the network, then says that it is at work or why it has no answer.
struct VerifyView: View {
  /// What a check that may use the network sends, and to whom.
  static let notice =
    "It sends the names and versions of the npm packages that ran to registry.npmjs.org, those of the vendored crates to "
    + "index.crates.io and static.crates.io, and the address of each Swift package's repository to its own host. Archives that are not on this Mac are downloaded from there, "
    + "compared and thrown away. Offline, packages are compared with what is on this Mac only."

  let target: RunFolder
  let isAnswered: Bool
  let action: VerifyAction

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      switch action.states[target.run] {
      case .asked: question
      case .working:
        HStack(spacing: 6) {
          ProgressView().controlSize(.mini)
          Text(verbatim: "Checking what ran…").font(.callout).foregroundStyle(.secondary)
          button("Stop") { action.stop(target.run) }
        }
      case .failed(let why):
        Message(title: "The check gave no answer.", detail: Shown.ends(why), isWarning: true).font(.callout)
        start
      case .unknown:
        Message(
          title: "It is not known how the check ended.",
          detail: "If it kept an answer, that is taken into the one above.", isWarning: true
        ).font(.callout)
        start
      case .ended:
        start
        Note("The check ended. The answer that stands is the one above.")
      case nil: start
      }
    }
  }

  private var start: some View {
    HStack(spacing: 12) {
      let asks = action.choice == nil && !action.isNever
      button((isAnswered ? "Verify again" : "Verify") + (asks ? "…" : "")) { action.verify(target) }
      if action.isNever {
        Note("The policy keeps every check offline.")
      } else if let choice = action.choice {
        Toggle(isOn: Binding(get: { choice == .registries }, set: { action.choose($0 ? .registries : .offline) })) {
          Text(verbatim: "Ask npm's registry, crates.io and the git hosts").font(.callout)
        }
        .toggleStyle(.checkbox).controlSize(.small)
      }
    }
  }

  private var question: some View {
    VStack(alignment: .leading, spacing: 6) {
      Message(
        title: "May the check ask the public registries and the git hosts?",
        detail: Self.notice)
      HStack {
        button("Ask them") { action.answer(target, .registries) }
        button("Stay offline") { action.answer(target, .offline) }
        button("Cancel") { action.cancel(target.run) }
      }
      Note("The choice is kept, and can be changed beside the button.")
    }
    .font(.callout)
  }
}

func button(_ words: String, _ action: @escaping () -> Void) -> some View {
  Button(action: action) { Text(verbatim: words) }.controlSize(.small)
}
