// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import SwiftUI

/// The policy as a form, with what the core says of the edits, and the save.
public struct PolicyView: View {
  /// What the form shows besides the policy.
  public struct Status {
    var refusal: String?
    var question: PolicyQuestion?
    var isSaving = false
    var canSave = false

    public init(refusal: String? = nil, question: PolicyQuestion? = nil, isSaving: Bool = false, canSave: Bool = false) {
      self.refusal = refusal
      self.question = question
      self.isSaving = isSaving
      self.canSave = canSave
    }
  }

  /// What the form asks of the app.
  public struct Actions {
    let edit: ((inout PolicyDraft) -> Void) -> Void
    let save: () -> Void
    let confirm: () -> Void
    let keepEditing: () -> Void
    let reopen: () -> Void
    let showFile: () -> Void
    let chooseFolder: () -> String?

    /// `reopen` lets go of the edits. `chooseFolder` asks the person for one, and gives its absolute path.
    public init(
      edit: @escaping ((inout PolicyDraft) -> Void) -> Void, save: @escaping () -> Void,
      confirm: @escaping () -> Void, keepEditing: @escaping () -> Void, reopen: @escaping () -> Void,
      showFile: @escaping () -> Void, chooseFolder: @escaping () -> String?
    ) {
      self.edit = edit
      self.save = save
      self.confirm = confirm
      self.keepEditing = keepEditing
      self.reopen = reopen
      self.showFile = showFile
      self.chooseFolder = chooseFolder
    }
  }

  private let state: PolicyState
  private let status: Status
  private let actions: Actions

  public init(state: PolicyState, status: Status, actions: Actions) {
    self.state = state
    self.status = status
    self.actions = actions
  }

  public var body: some View {
    VStack(spacing: 0) {
      switch state {
      case .reading: message(Message(title: "Reading the policy…"))
      case .refused(let key, let reason):
        message(
          Message(
            title: key == "setup" ? "There is no policy to edit yet." : "The policy cannot be read.",
            detail: Shown.plain(reason, max: 600), isWarning: true))
      case .invalid(let reason):
        message(
          Message(
            title: "The policy file is not valid, so every run is refused.",
            detail: Shown.plain(reason, max: 600) + "\nMend the file in an editor.", isWarning: true))
      case .open(let draft): form(draft).disabled(status.isSaving)
      }
      Divider()
      footer
    }
    .sheet(isPresented: Binding(get: { status.question != nil }, set: { if !$0 { actions.keepEditing() } })) {
      if let question = status.question { PolicyQuestionView(question: question, actions: actions) }
    }
  }

  private func message(_ message: Message) -> some View {
    message.padding(20).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
  }

  private var draft: PolicyDraft? { if case .open(let draft) = state { return draft } else { return nil } }

  private var footer: some View {
    HStack(alignment: .firstTextBaseline, spacing: 10) {
      Button(action: actions.showFile) { Text(verbatim: "Show the file") }
      if draft?.unreadable.isEmpty == false {
        Message(title: "A marked field is not a number.", isWarning: true).font(.callout)
      } else if let refusal = status.refusal {
        Message(title: Shown.plain(refusal, max: 600), isWarning: true).font(.callout).textSelection(.enabled)
      }
      Spacer(minLength: 0)
      if let draft {
        Button(action: actions.reopen) { Text(verbatim: "Revert") }.disabled(!draft.isEdited || status.isSaving)
        Button(action: actions.save) { Text(verbatim: "Save") }.disabled(!status.canSave)
          .keyboardShortcut("s")
      }
    }
    .padding(.horizontal, 20).padding(.vertical, 12)
  }

  private func form(_ draft: PolicyDraft) -> some View {
    Form {
      Section {
        ForEach(PolicyNumber.Limit.allCases, id: \.self) { limit in
          LabeledContent {
            number(draft, .usual(limit))
            number(draft, .most(limit))
            // A line with no unit is as high as the others.
            Text(verbatim: limit.unit.isEmpty ? " " : limit.unit).foregroundStyle(.secondary).frame(width: 34, alignment: .leading)
          } label: {
            Text(verbatim: limit.words)
          }
        }
      } header: {
        HStack {
          Text(verbatim: "Limits of a run")
          Spacer()
          Group {
            Text(verbatim: "Usual")
            Text(verbatim: "Most")
          }
          .font(.callout).foregroundStyle(.secondary).frame(width: fieldWidth, alignment: .trailing)
          Color.clear.frame(width: 34, height: 1)
        }
      } footer: {
        note("A run that asks for nothing gets the usual value. None gets more than the most.")
      }
      Section {
        LabeledContent {
          number(draft, .budget)
          Text(verbatim: "MiB").foregroundStyle(.secondary).frame(width: 34, alignment: .leading)
        } label: {
          Text(verbatim: "Memory for all runs together")
        }
      }
      folders(draft, .projectPaths, "Folders a project may come from", "With none, no project is copied into a run.")
      WordList(
        words: draft.words(of: .masks), prompt: "Another name or pattern", set: { words in actions.edit { $0.set(.masks, to: words) } }
      ) {
        Text(verbatim: "Files left out of every run")
      } footer: {
        note("Names or patterns from the project's top folder, such as .env.* or **/*.pem.")
      }
      Section {
        toggle(draft, .backends, "apple-container", "apple-container, in a virtual machine")
        toggle(draft, .backends, "macos-native", "macos-native, with weaker isolation")
        choice(draft, .backend, of: .backends, "Used when a run names none")
      } header: {
        Text(verbatim: "Where runs work")
      }
      folders(
        draft, .nativePaths, "Folders where macos-native may work",
        "Each must be in one of the folders a project may come from.")
      WordList(
        words: draft.words(of: .images), prompt: "Another image", set: { words in actions.edit { $0.set(.images, to: words) } }
      ) {
        Text(verbatim: "Images")
      } footer: {
        choice(draft, .image, of: .images, "Used when a run names none")
      }
      Section {
        toggle(draft, .networks, "offline", "No network")
        toggle(draft, .networks, "net-client", "Connections out")
        toggle(draft, .networks, "net-server", "Connections out, and listening")
      } header: {
        Text(verbatim: "Networks a run may ask for")
      }
      Section {
        word(draft, .disk, on: "hard", off: "soft", "Accept only a strict limit of the disk")
        VStack(alignment: .leading, spacing: 2) {
          word(draft, .containerService, on: "start", off: "refuse", "Let a run start the container system")
          Note("The plugin's own setting must allow it too.")
        }
      }
    }
    .formStyle(.grouped)
  }

  private func note(_ text: String) -> some View { Note(text).frame(maxWidth: .infinity, alignment: .leading) }

  private func number(_ draft: PolicyDraft, _ number: PolicyNumber) -> some View {
    let isUnreadable = draft.unreadable.contains(number)
    return TextField(
      text: Binding(get: { draft.text(of: number) }, set: { text in actions.edit { $0.type(text, for: number) } })
    ) {
      Text(verbatim: number.words)
    }
    .labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.trailing).monospacedDigit()
    .frame(width: fieldWidth)
    .overlay { if isUnreadable { RoundedRectangle(cornerRadius: 5).strokeBorder(.red, lineWidth: 1.5) } }
    .accessibilityLabel(Text(verbatim: number.words + (isUnreadable ? ", not a number" : "")))
  }

  private func toggle(_ draft: PolicyDraft, _ list: PolicyList, _ word: String, _ label: String) -> some View {
    let words = draft.words(of: list)
    return Toggle(
      isOn: Binding(
        get: { words.contains(word) },
        set: { isOn in actions.edit { $0.set(list, to: words.filter { $0 != word } + (isOn ? [word] : [])) } })
    ) {
      Text(verbatim: label)
    }
  }

  private func word(
    _ draft: PolicyDraft, _ choice: PolicyChoice, on: String, off: String, _ label: String
  ) -> some View {
    Toggle(
      isOn: Binding(
        get: { draft.word(of: choice) == on }, set: { isOn in actions.edit { $0.set(choice, to: isOn ? on : off) } })
    ) {
      Text(verbatim: label)
    }
  }

  /// The one of `list` used by default. One that is not in the list is shown, and the core refuses it.
  private func choice(_ draft: PolicyDraft, _ choice: PolicyChoice, of list: PolicyList, _ label: String) -> some View {
    let now = draft.word(of: choice) ?? ""
    let words = draft.words(of: list)
    let all = (words.contains(now) ? words : words + [now]).map { (word: $0, shown: Shown.plain($0, max: 200)) }
    return Picker(selection: Binding(get: { now }, set: { word in actions.edit { $0.set(choice, to: word) } })) {
      ForEach(all, id: \.word) { Text(verbatim: $0.shown).tag($0.word) }
    } label: {
      Text(verbatim: label)
    }
  }

  private func folders(_ draft: PolicyDraft, _ list: PolicyList, _ title: String, _ footer: String) -> some View {
    let words = draft.words(of: list)
    return Section {
      WordRows(words: words) { at in actions.edit { $0.set(list, to: words.without(at)) } }
      Button {
        guard let folder = actions.chooseFolder(), !words.contains(folder) else { return }
        actions.edit { $0.set(list, to: words + [folder]) }
      } label: {
        Text(verbatim: "Add a folder…")
      }
    } header: {
      Text(verbatim: title)
    } footer: {
      note(footer)
    }
  }
}

private let fieldWidth: CGFloat = 92

/// The words of a list, each with a button that takes it out.
private struct WordRows: View {
  let words: [String]
  let remove: (Int) -> Void

  var body: some View {
    ForEach(Array(words.enumerated()), id: \.offset) { at, word in
      let shown = Shown.plain(word, max: 1024)
      HStack(alignment: .firstTextBaseline) {
        Text(verbatim: shown).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        Spacer(minLength: 8)
        Button {
          remove(at)
        } label: {
          Text(verbatim: "Remove")
        }
        .controlSize(.small).accessibilityLabel(Text(verbatim: "Remove \(shown)"))
      }
    }
  }
}

/// A list whose words are typed in.
private struct WordList<Header: View, Footer: View>: View {
  let words: [String]
  let prompt: String
  let set: ([String]) -> Void
  @ViewBuilder let header: Header
  @ViewBuilder let footer: Footer
  @State private var typed = ""

  var body: some View {
    Section {
      WordRows(words: words) { set(words.without($0)) }
      HStack {
        TextField(text: $typed, prompt: Text(verbatim: prompt)) { Text(verbatim: "Another") }
          .labelsHidden().textFieldStyle(.roundedBorder).onSubmit(add)
        Button(action: add) { Text(verbatim: "Add") }.controlSize(.small).disabled(word.isEmpty)
      }
      footer
    } header: {
      header
    }
  }

  private var word: String { typed.trimmingCharacters(in: .whitespacesAndNewlines) }

  private func add() {
    guard !word.isEmpty else { return }
    if !words.contains(word) { set(words + [word]) }
    typed = ""
  }
}

extension Array {
  fileprivate func without(_ at: Int) -> [Element] {
    var rest = self
    if rest.indices.contains(at) { rest.remove(at: at) }
    return rest
  }
}

/// What a save asks before it writes.
struct PolicyQuestionView: View {
  let question: PolicyQuestion
  let actions: PolicyView.Actions

  var body: some View {
    VStack(alignment: .leading, spacing: 12) {
      switch question {
      case .changedElsewhere:
        Message(
          title: "The policy file changed since you opened it.",
          detail: "Writing yours replaces every change made there. Opening it again loses your edits.", isWarning: true)
        HStack {
          Button(action: actions.reopen) { Text(verbatim: "Open it again") }
          Spacer(minLength: 24)
          cancel
          Button(action: actions.confirm) { Text(verbatim: "Write mine") }
        }
      case .loosens(let more):
        Message(
          title: "Allow more than before?", detail: "Any run on this Mac can use it, whoever starts it.",
          isWarning: true)
        ScrollView {
          VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(more.enumerated()), id: \.offset) { _, one in
              Text(verbatim: one.words).fixedSize(horizontal: false, vertical: true)
            }
          }
          .frame(maxWidth: .infinity, alignment: .leading).padding(10)
        }
        .frame(height: min(240, CGFloat(20 + more.reduce(0) { $0 + 22 * max(1, $1.words.count / 48 + 1) })))
        .background(RoundedRectangle(cornerRadius: 8).fill(.quaternary.opacity(0.5)))
        HStack {
          Spacer(minLength: 0)
          cancel
          Button(action: actions.confirm) { Text(verbatim: "Allow and save") }
        }
      }
    }
    .padding(20).frame(width: 420)
  }

  /// The answer to Return too: a yes takes a click.
  private var cancel: some View {
    Button(action: actions.keepEditing) { Text(verbatim: "Cancel") }.keyboardShortcut(.defaultAction)
  }
}

extension PolicyNumber.Limit {
  var words: String {
    switch self {
    case .memory: return "Memory"
    case .time: return "Time"
    case .disk: return "Disk"
    case .cpus: return "Processors"
    case .pids: return "Processes"
    case .output: return "Output"
    }
  }

  var unit: String {
    switch self {
    case .memory, .disk, .output: return "MiB"
    case .time: return "s"
    case .cpus, .pids: return ""
    }
  }
}

extension PolicyNumber {
  var words: String {
    switch self {
    case .usual(let limit): return "\(limit.words), usual"
    case .most(let limit): return "\(limit.words), most"
    case .budget: return "Memory for all runs together"
    }
  }

  fileprivate func words(of value: UInt64) -> String {
    switch self {
    case .usual(let limit), .most(let limit): return text(of: value) + (limit.unit.isEmpty ? "" : " \(limit.unit)")
    case .budget: return "\(text(of: value)) MiB"
    }
  }
}

extension PolicyLoosening {
  /// One line that hides nothing of what it names.
  var words: String {
    func list(_ words: [String]) -> String { words.map { Shown.plain($0, max: 1024) }.joined(separator: ", ") }
    switch self {
    case .more(let number, let old, let new): return "\(number.words): \(number.words(of: old)) → \(number.words(of: new))"
    case .moreAtOnce(let old, let new): return "Runs at once: \(old) → \(new.map(String.init) ?? "no limit")"
    case .added(.backends, let words): return "Runs may work in: \(list(words))"
    case .added(.images, let words): return "New image: \(list(words))"
    case .added(.networks, let words): return "New network: \(list(words))"
    case .added(.nativePaths, let words): return "New folder for macos-native: \(list(words))"
    case .added(_, let words): return "New folder for projects: \(list(words))"
    case .unmasked(let words): return "No longer left out: \(list(words))"
    case .startsContainers: return "A run may start the container system"
    case .softDisk: return "The limit of the disk may be a soft one"
    }
  }
}
