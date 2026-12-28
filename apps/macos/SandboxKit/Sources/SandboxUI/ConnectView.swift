// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import SwiftUI

/// Connecting to Claude Code: the steps as they will be done on this Mac, one button that does them, and what to do by
/// hand.
public struct ConnectView: View {
  public struct Status {
    let state: ConnectState
    let findings: ConnectFindings?
    let isWorking: Bool
    let hasChanged: Bool
    let oldSessions: Int
    let missing: [String]
    let system: StartOffer?
    let server: String
    let byHand: [String]

    /// `missing` is what a run still needs, `system` offers the start of the container system, `server` is the command
    /// for another harness, and `byHand` are the ones that connect with no `claude` at hand.
    public init(
      state: ConnectState, findings: ConnectFindings?, isWorking: Bool = false, hasChanged: Bool = false,
      oldSessions: Int = 0, missing: [String] = [], system: StartOffer? = nil, server: String, byHand: [String] = []
    ) {
      self.state = state
      self.findings = findings
      self.isWorking = isWorking
      self.hasChanged = hasChanged
      self.oldSessions = oldSessions
      self.missing = missing
      self.system = system
      self.server = server
      self.byHand = byHand
    }
  }

  public struct Actions {
    let connect: () -> Void
    let lookAgain: () -> Void
    let setUpAgain: () -> Void
    let chooseProgram: () -> Void
    let startSystem: (_ installsKernel: Bool) -> Void
    let copy: (String) -> Void

    public init(
      connect: @escaping () -> Void, lookAgain: @escaping () -> Void, setUpAgain: @escaping () -> Void,
      chooseProgram: @escaping () -> Void, startSystem: @escaping (_ installsKernel: Bool) -> Void,
      copy: @escaping (String) -> Void
    ) {
      self.connect = connect
      self.lookAgain = lookAgain
      self.setUpAgain = setUpAgain
      self.chooseProgram = chooseProgram
      self.startSystem = startSystem
      self.copy = copy
    }
  }

  private static let oldPlugin = "explosive-sandbox@entelekheia"
  private static let path = #"export PATH="$HOME/.local/bin:$PATH""#

  private let status: Status
  private let actions: Actions

  public init(status: Status, actions: Actions) {
    self.status = status
    self.actions = actions
  }

  public var body: some View {
    VStack(spacing: 0) {
      ScrollView {
        VStack(alignment: .leading, spacing: 20) {
          main
          if let findings = status.findings {
            before(findings)
            needed
          }
          if !status.server.isEmpty { others }
        }
        .padding(20).frame(maxWidth: .infinity, alignment: .leading)
      }
      Divider()
      footer.padding(.horizontal, 20).padding(.vertical, 12)
    }
    .frame(width: 540, height: 640)
  }

  @ViewBuilder private var main: some View {
    switch status.state {
    case .looking:
      HStack(spacing: 8) {
        ProgressView().controlSize(.small)
        Text(verbatim: "Looking at what is on this Mac…")
      }
    case .stopped(.app(let reason)):
      Message(title: "The app cannot be connected from here.", detail: Shown.plain(reason, max: 600), isWarning: true)
    case .stopped(.failed(let reason)):
      Message(title: "It cannot be connected yet.", detail: Shown.plain(reason, max: 900), isWarning: true)
    case .stopped(.onlyForProject(let path, let scope)):
      VStack(alignment: .leading, spacing: 8) {
        Message(
          title: "The old plugin is installed only for a project.",
          detail: "Its options can be read only in the folder of that project:", isWarning: true)
        PathLine(path)
        Note("Go there in a terminal and look at secure in what this prints:")
        CommandLine("claude plugin configure \(Self.oldPlugin) --json", copy: actions.copy)
        Note("Then remove the plugin there, and try again here:")
        CommandLine("claude plugin uninstall \(Self.oldPlugin) --scope \(scope)", copy: actions.copy)
        Note("secure is not taken over. If it was true, turn it on in the new plugin with /plugin in Claude Code.")
      }
    case .stopped(.notClaude(let reason)):
      Message(
        title: "The program there does not answer as Claude Code.", detail: Shown.plain(reason, max: 900),
        isWarning: true)
    case .stopped(.noClaude):
      Message(
        title: "Claude Code was not found.",
        detail: "It is looked for in ~/.local/bin, /opt/homebrew/bin, /usr/local/bin and ~/.claude/local. "
          + "If it is somewhere else, choose the file claude.", isWarning: true)
      VStack(alignment: .leading, spacing: 8) {
        title("Or run these two in a terminal")
        ForEach(status.byHand, id: \.self) { CommandLine($0, copy: actions.copy) }
        Note(
          "They install the plugin with its default options. If you have a version from before the app, choose the file "
            + "instead: these do not keep its options.")
      }
    case .steps(let rows):
      VStack(alignment: .leading, spacing: 14) {
        if status.hasChanged {
          Message(
            title: "Something changed on this Mac, so nothing was done.", detail: "Look at the steps again.",
            isWarning: true)
        }
        if let folders = status.findings?.unusualFolders, !folders.isEmpty {
          VStack(alignment: .leading, spacing: 6) {
            Message(
              title: "This is not done in the usual folders.",
              detail: "The app was started with variables that name others.", isWarning: true)
            ForEach(folders, id: \.path) { folder in
              Note(folder.kind == .configuration ? "The configuration of Claude Code:" : "The policy and the journal:")
                .padding(.leading, 24)
              PathLine(folder.path)
            }
          }
        }
        ForEach(rows, id: \.step) { StepView(row: $0) }
      }
      if rows.contains(where: { $0.state == .done }), !status.isWorking {
        Note("Open your Claude Code sessions again. One that already has this app's plugin can run /reload-plugins.")
      }
    }
  }

  /// What there is of the version before the app, and stays.
  @ViewBuilder private func before(_ findings: ConnectFindings) -> some View {
    if status.oldSessions > 0 {
      Message(
        title: status.oldSessions == 1
          ? "One session of the old version is open." : "\(status.oldSessions) sessions of the old version are open.",
        detail: "They keep the old version until they are opened again.")
    }
    if !findings.oldProjects.isEmpty {
      VStack(alignment: .leading, spacing: 6) {
        Message(
          title: "The old plugin is also installed for a project, and stays there.",
          detail: "If secure is on for that project alone, it is not taken over.", isWarning: true)
        ForEach(Array(findings.oldProjects.enumerated()), id: \.offset) { _, path in PathLine(path) }
      }
    }
    if let rules = findings.oldRules {
      if !rules.isEmpty {
        VStack(alignment: .leading, spacing: 10) {
          Message(
            title: "Rules that name the old tools",
            detail: "They do not reach the new tools, so a deny stops nothing. The app does not edit your settings. "
              + "Put the new names in settings.json, in the configuration folder of Claude Code.",
            isWarning: rules.contains { $0.kind == .deny })
          ForEach(Array(rules.enumerated()), id: \.offset) { _, rule in OldRuleView(rule: rule) }
        }
      }
    } else {
      Message(
        title: "The settings of Claude Code cannot be read.",
        detail: "A rule there that names the old tools does not reach the new ones.", isWarning: true)
    }
  }

  @ViewBuilder private var needed: some View {
    if let system = status.system {
      StartSystemView(offer: system, start: actions.startSystem)
    } else if !status.missing.isEmpty {
      HStack(alignment: .firstTextBaseline) {
        Message(
          title: "A run in a container still needs this:",
          detail: status.missing.map { Shown.plain($0, max: 300) }.joined(separator: "\n"), isWarning: true)
        Spacer(minLength: 8)
        Button(action: actions.setUpAgain) { Text(verbatim: "Check again") }.controlSize(.small)
          .disabled(status.isWorking)
      }
    }
  }

  private var others: some View {
    VStack(alignment: .leading, spacing: 8) {
      title("In a terminal and in other harnesses")
      Note("A harness that speaks MCP over standard input and output starts this command:")
      CommandLine(status.server, copy: actions.copy)
      Note("If a terminal does not find explosive-sandbox, add this line to ~/.zprofile:")
      CommandLine(Self.path, copy: actions.copy)
    }
  }

  private func title(_ text: String) -> some View {
    Text(verbatim: text).font(.headline).accessibilityAddTraits(.isHeader)
  }

  private var footer: some View {
    HStack {
      if let version = status.findings?.version { Small("Claude Code \(Shown.plain(version))") }
      Spacer(minLength: 8)
      switch status.state {
      case .looking: EmptyView()
      case .stopped(let stop):
        if stop.isAboutClaude { Button(action: actions.chooseProgram) { Text(verbatim: "Choose claude…") } }
        lookAgain
      case .steps(let rows):
        if status.isWorking {
          ProgressView().controlSize(.small)
        } else if rows.contains(where: \.isFailed) {
          lookAgain
        } else if rows.contains(where: { $0.state == .ahead }) {
          Button(action: actions.connect) { Text(verbatim: "Connect") }.keyboardShortcut(.defaultAction)
        } else {
          MarkView(mark: .ok)
          Text(verbatim: "Connected")
        }
      }
    }
    .frame(minHeight: 24)
  }

  private var lookAgain: some View {
    Button(action: actions.lookAgain) { Text(verbatim: "Try again") }.keyboardShortcut(.defaultAction)
  }
}

extension ConnectStop {
  /// Whether another file for `claude` can help.
  fileprivate var isAboutClaude: Bool {
    switch self {
    case .noClaude, .notClaude: return true
    case .app, .failed, .onlyForProject: return false
    }
  }
}

extension ConnectRow {
  fileprivate var isFailed: Bool { if case .failed = state { return true } else { return false } }
}

extension ConnectStep {
  fileprivate var title: String {
    switch self {
    case .marketplace: return "Add the plugin's folder to Claude Code"
    case .plugin: return "Install the plugin"
    case .policy: return "Keep what a run may do with the container system"
    case .oldPlugin: return "Remove the plugin of the version before the app"
    case .setup: return "Prepare this Mac for runs"
    case .link: return "Make the command explosive-sandbox"
    }
  }
}

private struct StepView: View {
  let row: ConnectRow

  var body: some View {
    HStack(alignment: .firstTextBaseline, spacing: 8) {
      mark.frame(width: 16)
      VStack(alignment: .leading, spacing: 3) {
        Text(verbatim: row.step.title).fontWeight(.medium)
          .foregroundStyle(row.state == .needless ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
        Text(verbatim: detail).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
        if let path = row.path { PathText(path) }
      }
      .fixedSize(horizontal: false, vertical: true)
    }
    .accessibilityElement(children: .combine)
    .accessibilityValue(Text(verbatim: word))
  }

  private var detail: String {
    if case .failed(let reason) = row.state { return Shown.plain(reason, max: 900) }
    return Shown.plain(row.words, max: 600)
  }

  @ViewBuilder private var mark: some View {
    switch row.state {
    case .needless: Image(systemName: "minus.circle").foregroundStyle(.secondary)
    case .ahead: Image(systemName: "circle").foregroundStyle(.secondary)
    case .working: ProgressView().controlSize(.mini)
    case .done: MarkView(mark: .ok)
    case .failed: MarkView(mark: .error)
    }
  }

  private var word: String {
    switch row.state {
    case .needless: return "nothing to do"
    case .ahead: return "to do"
    case .working: return "at work"
    case .done: return "done"
    case .failed: return "failed"
    }
  }
}

private struct OldRuleView: View {
  let rule: OldRule

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(verbatim: kind).font(.caption).foregroundStyle(.secondary)
      Text(verbatim: Exact(rule.text).shown).strikethrough()
      Text(verbatim: rule.new.map { Exact($0).shown } ?? "The new names start with mcp__explosive-sandbox__")
    }
    .font(.callout.monospaced()).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    .padding(.leading, 24)
  }

  private var kind: String {
    switch rule.kind {
    case .deny: return "deny"
    case .ask: return "ask"
    case .allow: return "allow"
    case .hook(let event): return "a hook on \(Shown.plain(event))"
    }
  }
}

/// A path, on a line of its own and in quotes: a folder can have a sentence for a name.
struct PathText: View {
  let path: String
  init(_ path: String) { self.path = path }

  var body: some View {
    Text(verbatim: "\(Shown.inQuotes(Exact(path).shown))").font(.callout.monospaced()).textSelection(.enabled)
      .fixedSize(horizontal: false, vertical: true)
  }
}

/// One under a message that has a mark.
private struct PathLine: View {
  let path: String
  init(_ path: String) { self.path = path }

  var body: some View { PathText(path).padding(.leading, 24) }
}

/// A command with a button that copies it.
private struct CommandLine: View {
  let command: String
  let copy: (String) -> Void

  init(_ command: String, copy: @escaping (String) -> Void) {
    self.command = command
    self.copy = copy
  }

  var body: some View {
    HStack(alignment: .firstTextBaseline) {
      Text(verbatim: Exact(command).shown).font(.callout.monospaced()).textSelection(.enabled)
        .fixedSize(horizontal: false, vertical: true)
      Spacer(minLength: 8)
      Button { copy(command) } label: { Text(verbatim: "Copy") }.controlSize(.small)
        .accessibilityLabel(Text(verbatim: "Copy the command"))
    }
    .padding(8)
    .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary.opacity(0.5)))
  }
}

/// What the app says by itself in the menu about Claude Code.
struct ConnectOfferView: View {
  let offer: ConnectOffer
  let open: () -> Void

  var body: some View {
    HStack(alignment: .firstTextBaseline) {
      VStack(alignment: .leading, spacing: 4) {
        Message(title: title, detail: detail, isWarning: offer != .connect)
        if case .another(let path) = offer { PathLine(path) }
      }
      Spacer(minLength: 8)
      Button(action: open) { Text(verbatim: button) }.controlSize(.small)
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  private var button: String {
    switch offer {
    case .connect: return "Connect…"
    case .unfinished: return "Go on…"
    case .moved, .another: return "Repair…"
    }
  }

  private var title: String {
    switch offer {
    case .connect: return "Use it in Claude Code"
    case .unfinished: return "Connecting to Claude Code was not finished."
    case .moved: return "The app was moved."
    case .another: return "Claude Code uses another copy of the app."
    }
  }

  private var detail: String {
    switch offer {
    case .connect: return "Its sessions get the tools of the sandbox."
    case .unfinished: return "It goes on from where it stopped."
    case .moved: return "Claude Code looks for it in its old place."
    case .another: return "It is in this one:"
    }
  }
}
