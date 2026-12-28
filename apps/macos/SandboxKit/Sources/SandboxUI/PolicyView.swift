// SPDX-License-Identifier: Apache-2.0
import AppKit
import ExplosiveSandboxCore
import SandboxKit
import SwiftUI

/// The parts of the policy's settings. Both edit the one draft, and a save writes what was edited in either.
enum PolicyPart: Sendable { case permissions, limits }

/// The policy as a form, with what the core says of the edits, and the save.
public struct PolicyView: View {
  /// What the form shows besides the policy.
  public struct Status {
    var refusal: String?
    var question: PolicyQuestion?
    var isSaving = false
    var canSave = false
    var images: ImageList?

    /// `images` are those on this Mac; nothing when that is not known.
    public init(
      refusal: String? = nil, question: PolicyQuestion? = nil, isSaving: Bool = false, canSave: Bool = false,
      images: ImageList? = nil
    ) {
      self.refusal = refusal
      self.question = question
      self.isSaving = isSaving
      self.canSave = canSave
      self.images = images
    }
  }

  /// What the form asks of the app.
  public struct Actions {
    let edit: ((inout PolicyDraft) -> Void) -> Void
    let save: () -> Void
    let confirm: (PolicyQuestion) -> Void
    let keepEditing: () -> Void
    let reopen: () -> Void
    let showFile: () -> Void
    let chooseFolder: () -> String?

    /// `reopen` lets go of the edits. `chooseFolder` asks the person for one, and gives its absolute path.
    public init(
      edit: @escaping ((inout PolicyDraft) -> Void) -> Void, save: @escaping () -> Void,
      confirm: @escaping (PolicyQuestion) -> Void, keepEditing: @escaping () -> Void, reopen: @escaping () -> Void,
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

  private let part: PolicyPart
  private let state: PolicyState
  private let status: Status
  private let actions: Actions
  /// What was typed for a list and not added to it, in either part: nothing is saved before it is added or cleared.
  @Binding private var pending: [PolicyList: Exact]
  /// The list whose field is being typed in.
  @FocusState private var focused: PolicyList?
  /// Whether the menu under the field of the images is open, for as long as that field has the keyboard.
  @State private var isSuggesting = false

  init(_ part: PolicyPart, state: PolicyState, status: Status, actions: Actions, pending: Binding<[PolicyList: Exact]>) {
    self.part = part
    self.state = state
    self.status = status
    self.actions = actions
    _pending = pending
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
            title: "This version of the app cannot read the policy file.",
            detail: Shown.plain(reason, max: 600) + "\nIt is left as it is. Mend it in an editor, or update the app if a newer version wrote it.", isWarning: true))
      case .open(let draft):
        Group { if part == .limits { form(draft) } else { permissions(draft) } }.disabled(status.isSaving)
      }
      Divider()
      footer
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
        Message(title: part == .limits ? "A marked field is not a number." : "In Policy, a marked field is not a number.", isWarning: true).font(.callout)
      } else if let refusal = status.refusal {
        Message(title: Shown.plain(refusal, max: 600), isWarning: true).font(.callout).textSelection(.enabled)
      } else if draft != nil, isPending {
        Message(title: part == .limits ? "Add what you typed in a list, or clear it." : "In Policy, add what you typed in a list, or clear it.", isWarning: true).font(.callout)
      }
      Spacer(minLength: 0)
      if let draft {
        Button {
          pending = [:]
          actions.reopen()
        } label: {
          Text(verbatim: "Revert")
        }
        .disabled(!(draft.isEdited || isPending) || status.isSaving)
        Button(action: actions.save) { Text(verbatim: "Save") }.disabled(!status.canSave || isPending)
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
        atOnce(draft)
      }
      folders(draft, .projectPaths, "Folders a project may come from", "With none, no project is copied into a run.")
      wordList(draft, .masks, prompt: "Another name or pattern") {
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
      wordList(draft, .images, prompt: "Another, such as node:22-alpine") {
        Text(verbatim: "Images")
      } footer: {
        choice(draft, .image, of: .images, "Used when a run names none")
        Note("Images a run may use, by the name it asks for. They must already be on this Mac: a run never downloads one.")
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
      }
    }
    .formStyle(.grouped)
    .onChange(of: focused) { isSuggesting = focused == .images }
  }

  private func permissions(_ draft: PolicyDraft) -> some View {
    Form {
      ForEach(PolicyPermission.allCases, id: \.self) { permission in
        let choice = draft.choice(of: permission)
        Section {
          Picker(selection: Binding(get: { choice }, set: { to in if let to { actions.edit { $0.set(permission, to: to) } } })) {
            ForEach(PolicyPermission.Choice.allCases, id: \.self) { Text(verbatim: $0.words).tag(Optional($0)) }
          } label: {
            Text(verbatim: permission.title)
          }
          .pickerStyle(.segmented)
          if let choice { Note(permission.words(of: choice)) }
        } footer: {
          note(permission.about)
        }
      }
    }
    .formStyle(.grouped)
  }

  private func atOnce(_ draft: PolicyDraft) -> some View {
    let now = draft.mostAtOnce
    let numbers = Set((1...UInt64(mostAtOnce())) + (now.map { [$0] } ?? [])).sorted()
    return Picker(selection: Binding(get: { now }, set: { number in actions.edit { $0.setMostAtOnce(number) } })) {
      Text(verbatim: "Automatic").tag(UInt64?.none)
      ForEach(numbers, id: \.self) { Text(verbatim: "\($0)").tag(Optional($0)) }
    } label: {
      Text(verbatim: "Runs at once, at the most")
      Text(verbatim: "Automatic is as many as the memory of this Mac allows, and \(mostAtOnce()) at the most.")
    }
  }

  private var isPending: Bool { pending.values.contains { !$0.text.trimmed.isEmpty } }

  // Each works on the list as it is when it runs, which need not be the one that was drawn.
  private func add(_ word: Exact, to list: PolicyList) {
    actions.edit { draft in
      let words = draft.words(of: list)
      if !words.contains(word) { draft.set(list, to: words + [word]) }
    }
  }

  private func remove(_ word: Exact, from list: PolicyList) {
    actions.edit { draft in draft.set(list, to: draft.words(of: list).filter { $0 != word }) }
  }

  private func wordList(
    _ draft: PolicyDraft, _ list: PolicyList, prompt: String, @ViewBuilder header: () -> some View,
    @ViewBuilder footer: () -> some View
  ) -> some View {
    // The field also gives what it holds when it only gets the keyboard.
    let keep = { (text: Exact) in
      guard text != pending[list] ?? "" else { return }
      pending[list] = text
      if list == .images { isSuggesting = true }
    }
    // SwiftUI takes the forms of a letter for one: it is silent when one replaces another, and gives the old one back
    // on Return. So what it gives counts only when it is another text to it too, and the editor below has the last word.
    let typed = Binding(
      get: { pending[list]?.text ?? "" },
      set: { if $0 != pending[list]?.text ?? "" { keep(Exact($0)) } })
    let submit = {
      guard !typed.wrappedValue.trimmed.isEmpty else { return }
      add(Exact(typed.wrappedValue.trimmed), to: list)
      pending[list] = nil
      if list == .images { isSuggesting = false }
    }
    return Section {
      WordRows(words: draft.words(of: list), detail: list == .images ? missing : { _ in nil }) { remove($0, from: list) }
      HStack {
        TextField(text: typed, prompt: Text(verbatim: prompt)) { Text(verbatim: "Another") }
          .labelsHidden().textFieldStyle(.roundedBorder).focused($focused, equals: list).onSubmit(submit)
          .onReceive(NotificationCenter.default.publisher(for: NSText.didChangeNotification)) { note in
            guard focused == list, let editor = note.object as? NSTextView, editor.isFieldEditor, !editor.hasMarkedText()
            else { return }
            keep(Exact(editor.string))
          }
          .background {
            if list == .images {
              SuggestionMenu(
                title: "On this Mac",
                words: Self.suggestions(
                  status.images, allowed: draft.words(of: .images), typed: typed.wrappedValue),
                isFocused: focused == .images, isOpen: $isSuggesting
              ) { image in
                add(image, to: .images)
                pending[.images] = nil
              }
            }
          }
        Button(action: submit) { Text(verbatim: "Add") }.controlSize(.small)
          .disabled(typed.wrappedValue.trimmed.isEmpty)
      }
      footer()
    } header: {
      header()
    }
  }

  /// Every word of `images` that is not allowed yet and has `typed` in it, whatever the case of its letters.
  static func suggestions(_ images: ImageList?, allowed: [Exact], typed: String) -> [Exact] {
    let typed = typed.trimmed.lowercased()
    return (images?.choices ?? []).filter {
      !allowed.contains($0) && (typed.isEmpty || $0.text.lowercased().contains(typed))
    }
  }

  /// What to say of an image that is known not to be on this Mac.
  private func missing(_ image: Exact) -> String? {
    guard let images = status.images, !images.has(image) else { return nil }
    return Self.missingNote(image)
  }

  /// The command is given only for a name that a shell reads as one word, since it is there to be pasted.
  static func missingNote(_ image: Exact) -> String {
    if image.text.contains("@") { return "A run cannot find an image by its digest. Name it by its tag." }
    let isPlain = image.text.range(of: #"\A[A-Za-z0-9][A-Za-z0-9._/:-]*\z"#, options: .regularExpression) != nil
    return isPlain
      ? "Not on this Mac. To download it: container image pull \(image.text)" : "Not on this Mac."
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

  private func toggle(_ draft: PolicyDraft, _ list: PolicyList, _ word: Exact, _ label: String) -> some View {
    Toggle(
      isOn: Binding(
        get: { draft.words(of: list).contains(word) }, set: { isOn in isOn ? add(word, to: list) : remove(word, from: list) })
    ) {
      Text(verbatim: label)
    }
  }

  private func word(
    _ draft: PolicyDraft, _ choice: PolicyChoice, on: Exact, off: Exact, _ label: String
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
    let now = draft.word(of: choice) ?? Exact("")
    let words = draft.words(of: list)
    let all = (words.contains(now) ? words : words + [now]).map { (word: $0, shown: $0.shown) }
    return Picker(selection: Binding(get: { now }, set: { word in actions.edit { $0.set(choice, to: word) } })) {
      ForEach(all, id: \.word) { Text(verbatim: $0.shown).tag($0.word) }
    } label: {
      Text(verbatim: label)
    }
  }

  private func folders(_ draft: PolicyDraft, _ list: PolicyList, _ title: String, _ footer: String) -> some View {
    Section {
      WordRows(words: draft.words(of: list)) { remove($0, from: list) }
      Button {
        if let folder = actions.chooseFolder() { add(Exact(folder), to: list) }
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
  let words: [Exact]
  var detail: (Exact) -> String? = { _ in nil }
  let remove: (Exact) -> Void

  var body: some View {
    ForEach(Array(words.enumerated()), id: \.offset) { _, word in
      let shown = word.shown
      HStack(alignment: .firstTextBaseline) {
        VStack(alignment: .leading, spacing: 2) {
          Text(verbatim: shown)
          if let detail = detail(word) { Text(verbatim: detail).font(.caption).foregroundStyle(.secondary) }
        }
        .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        Spacer(minLength: 8)
        Button {
          remove(word)
        } label: {
          Text(verbatim: "Remove")
        }
        .controlSize(.small).accessibilityLabel(Text(verbatim: "Remove \(shown)"))
      }
    }
  }
}

extension String {
  fileprivate var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
}

extension Exact {
  /// All of it on one line, with each character that would not be seen written out.
  var shown: String {
    // The spaces that look like the common one, and that one where nothing after it shows that it is there.
    let scalars = Array(Shown.visible(text).unicodeScalars)
    var shown = ""
    for (at, scalar) in scalars.enumerated() {
      let isAtAnEnd = at == 0 || at == scalars.count - 1
      if scalar.properties.isWhitespace, scalar != " " || isAtAnEnd {
        let hex = String(scalar.value, radix: 16, uppercase: true)
        shown += "⟨U+\(String(repeating: "0", count: max(0, 4 - hex.count)))\(hex)⟩"
      } else {
        shown.unicodeScalars.append(scalar)
      }
    }
    return shown
  }
}

/// What a save asks before it writes.
struct PolicyQuestionView: View {
  let question: PolicyQuestion
  var isSaving = false
  let actions: PolicyView.Actions

  var body: some View {
    VStack(alignment: .leading, spacing: 12) {
      switch question.kind {
      case .changedElsewhere:
        Message(
          title: "The policy file changed since you opened it.",
          detail: "Writing yours replaces every change made there. Opening it again loses your edits.", isWarning: true)
        HStack {
          Button(action: actions.reopen) { Text(verbatim: "Open it again") }
          Spacer(minLength: 24)
          cancel
          Button { actions.confirm(question) } label: { Text(verbatim: "Write mine") }
        }
      case .loosens(let more):
        list(more)
        answers("Allow and save")
      case .locksOut(let sessions, let more):
        if !more.isEmpty { list(more) }
        Message(
          title: sessions == 1
            ? "One open session of version 0.2.0 cannot read this." : "\(sessions) open sessions of version 0.2.0 cannot read this.",
          detail: "Their runs are refused until they are opened again.", isWarning: true)
        answers(more.isEmpty ? "Save" : "Allow and save")
      }
    }
    .disabled(isSaving)
    .padding(20).frame(width: 420)
  }

  @ViewBuilder private func list(_ more: [PolicyLoosening]) -> some View {
    Message(
      title: "Allow more than before?", detail: "Any run on this Mac can use it, whoever starts it.", isWarning: true)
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
  }

  private func answers(_ yes: String) -> some View {
    HStack {
      Spacer(minLength: 0)
      cancel
      Button { actions.confirm(question) } label: { Text(verbatim: yes) }
    }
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

extension PolicyPermission.Choice {
  var words: String {
    switch self {
    case .ask: return "Ask me"
    case .allow: return "Always allow"
    case .never: return "Never"
    }
  }
}

extension PolicyPermission {
  var title: String {
    self == .verifyNetwork ? "Check packages on the network" : "Start the container system"
  }

  /// What it is that is asked, allowed or refused.
  var about: String {
    switch self {
    case .verifyNetwork:
      return "Comparing a run with the published packages sends the names and versions of its npm packages to "
        + "registry.npmjs.org, those of its vendored crates to crates.io, and the address of each Swift package's repository to "
        + "its own host. Archives that are missing here are downloaded."
    case .containerService:
      return "Apple's container system stops at every logout, and no run works in a container until it is started. A Linux "
        + "kernel is never downloaded for a run without asking you. The Start button of this app works whatever you choose."
    }
  }

  func words(of choice: Choice) -> String {
    switch (self, choice) {
    case (.verifyNetwork, .ask):
      return "Claude Code asks you before each check. Where nobody can answer, the check stays offline and says so."
    case (.verifyNetwork, .allow): return "An agent's check uses the network without a question."
    case (.verifyNetwork, .never): return "Every check stays offline and says so, also one that you start in a terminal."
    case (.containerService, .ask):
      return "Claude Code asks you when a run finds it stopped. Where nobody can answer, the run is refused."
    case (.containerService, .allow): return "A run that finds it stopped starts it."
    case (.containerService, .never): return "A run that finds it stopped is refused, and nobody is asked."
    }
  }
}

extension PolicyLoosening {
  /// One line that hides nothing of what it names.
  var words: String {
    func list(_ words: [Exact]) -> String { words.map(\.shown).joined(separator: ", ") }
    switch self {
    case .more(let number, let old, let new): return "\(number.words): \(number.words(of: old)) → \(number.words(of: new))"
    case .moreAtOnce(let old, let new): return "Runs at once: \(old) → \(new.map(String.init) ?? "as the memory allows, \(mostAtOnce()) at the most")"
    case .added(.backends, let words): return "Runs may work in: \(list(words))"
    case .added(.images, let words): return "New image: \(list(words))"
    case .added(.networks, let words): return "New network: \(list(words))"
    case .added(.nativePaths, let words): return "New folder for macos-native: \(list(words))"
    case .added(_, let words): return "New folder for projects: \(list(words))"
    case .unmasked(let words): return "No longer left out: \(list(words))"
    case .startsContainers: return "A run may start the container system, and you are not asked"
    case .asksToStart: return "You may be asked to let a run start the container system"
    case .asksRegistry: return "Checking a run may ask npm's registry, crates.io and the git hosts of Swift packages about its packages. For an agent you are asked first"
    case .usesRegistry: return "Checking a run may ask npm's registry, crates.io and the git hosts of Swift packages about its packages, and you are not asked"
    case .softDisk: return "The limit of the disk may be a soft one"
    case .usualBackend(let word): return "Used when a run names no backend: \(word.shown), with weaker isolation"
    case .opensNative(let folders): return "macos-native can now work in: \(list(folders))"
    }
  }
}
