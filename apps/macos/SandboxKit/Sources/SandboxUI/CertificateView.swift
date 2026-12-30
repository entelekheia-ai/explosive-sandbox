// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import SwiftUI

/// Saving a run's certificate, as a window asks for it.
public struct CertificateAction {
  /// Where the file goes.
  public enum Place: Sendable { case repository, chosenFolder }

  let states: [String: CertificateModel.State]
  let texts: [String: CertificateTexts]
  let open: (RunFolder) -> Void
  let close: (String) -> Void
  let edit: (String, CertificateTexts) -> Void
  let save: (RunFolder, Place) -> Void
  let show: (String) -> Void

  /// `states` and `texts` are by the identifier of the run. `show` is given the path of a file that was saved, or of the folder to look for one in.
  public init(
    states: [String: CertificateModel.State] = [:], texts: [String: CertificateTexts] = [:],
    open: @escaping (RunFolder) -> Void = { _ in }, close: @escaping (String) -> Void = { _ in },
    edit: @escaping (String, CertificateTexts) -> Void = { _, _ in },
    save: @escaping (RunFolder, Place) -> Void = { _, _ in }, show: @escaping (String) -> Void = { _ in }
  ) {
    self.states = states
    self.texts = texts
    self.open = open
    self.close = close
    self.edit = edit
    self.save = save
    self.show = show
  }
}

/// The button that saves a certificate, which becomes the form for its two texts, then says where the file is.
struct CertificateView: View {
  let run: ShownRun
  let action: CertificateAction

  var body: some View {
    let obstacle = CertificateModel.obstacle(run)
    let target = RunFolder(run)
    VStack(alignment: .leading, spacing: 6) {
      switch target.flatMap({ action.states[$0.run] }) {
      case .unknown(let folder, let isChosen)?: if let target { unknown(target, folder, isChosen) }
      case .editing(let refusal)?: if let target { form(target, refusal: refusal, obstacle: obstacle) }
      case .saving?:
        HStack(spacing: 6) {
          ProgressView().controlSize(.mini)
          Text(verbatim: "Saving the certificate…").font(.callout).foregroundStyle(.secondary)
        }
      case .saved(let file, let page)?: if let target { saved(target, file, page) }
      case nil: closed(target, obstacle)
      }
    }
  }

  private func closed(_ target: RunFolder?, _ obstacle: String?) -> some View {
    HStack(spacing: 12) {
      button("Save certificate…") { target.map(action.open) }.disabled(obstacle != nil)
      if let obstacle { Note("No certificate. \(obstacle)") }
    }
  }

  private func form(_ target: RunFolder, refusal: SaveRefusal?, obstacle: String?) -> some View {
    let texts = action.texts[target.run] ?? CertificateTexts()
    let problem = texts.problem
    let isReady = obstacle == nil && problem == nil
    return VStack(alignment: .leading, spacing: 6) {
      if let refusal {
        Message(title: "No certificate was saved.", detail: Shown.ends(refusal.reason, max: 600), isWarning: true)
        if let path = refusal.path { PathText(path) }
      }
      Message(
        title: "Both texts are public.",
        detail: "They are in the file, for whoever reads the repository. Leave out how the test was made, and any flaw that is not mended.")
      field(
        "What was tested", most: CertificateTexts.mostAbout,
        Binding(
          get: { texts.about }, set: { action.edit(target.run, CertificateTexts(about: $0, reading: texts.reading)) }))
      field(
        "What you conclude", most: CertificateTexts.mostReading,
        Binding(
          get: { texts.reading }, set: { action.edit(target.run, CertificateTexts(about: texts.about, reading: $0)) }))
      // An empty field needs no reproach.
      if let said = target.description, texts.about == said { Note("“What was tested” starts as what the caller said of the run.") }
      if let problem, !texts.about.isEmpty, !texts.reading.isEmpty { Note(Shown.plain(problem, max: 300)) }
      if let obstacle { Note("No certificate. \(obstacle)") }
      HStack {
        button("Save in the repository") { action.save(target, .repository) }.disabled(!isReady)
        button("Save as…") { action.save(target, .chosenFolder) }.disabled(!isReady)
        button("Cancel") { action.close(target.run) }
      }
    }
    .font(.callout)
  }

  private func field(_ name: String, most: Int, _ text: Binding<String>) -> some View {
    let count = text.wrappedValue.unicodeScalars.count
    return VStack(alignment: .leading, spacing: 2) {
      HStack {
        Text(verbatim: name)
        Spacer(minLength: 8)
        Text(verbatim: "\(count) of \(most)").font(.caption).monospacedDigit().foregroundStyle(count > most ? .red : .secondary)
      }
      TextField(text: text, prompt: Text(verbatim: "")) { Text(verbatim: name) }
        .textFieldStyle(.roundedBorder).labelsHidden()
    }
  }

  private func unknown(_ target: RunFolder, _ folder: String, _ isChosen: Bool) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      Message(
        title: "It is not known whether a certificate was saved.",
        detail: "The command ended without an answer. Look for the file before you save again: it would be in .explosive-sandbox/journal, "
          + (isChosen ? "in this folder." : "at the root of the repository of this folder."), isWarning: true)
      PathText(folder)
      HStack {
        button("Back to the form") { action.open(target) }
        button("Show in Finder") { action.show(folder) }
        button("Done") { action.close(target.run) }
      }
    }
    .font(.callout)
  }

  private func saved(_ target: RunFolder, _ file: String, _ page: String?) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      Message(title: "The certificate is saved.")
      PathText(file)
      if let page { Note(Shown.plain(page, max: 300)) }
      Note("Nothing is committed: adding the file to the repository is yours to do.")
      HStack {
        button("Show in Finder") { action.show(file) }
        button("Done") { action.close(target.run) }
      }
    }
    .font(.callout)
  }
}
