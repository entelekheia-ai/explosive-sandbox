// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import SwiftUI

/// The settings in three parts: the app's own, the two permissions, and the rest of the policy.
///
/// The last two edit one draft, so what a save asks and what is typed and not added belong to both.
public struct SettingsTabs<General: View>: View {
  private let general: General
  private let state: PolicyState
  private let status: PolicyView.Status
  private let actions: PolicyView.Actions
  @State private var pending: [PolicyList: Exact] = [:]

  public init(
    state: PolicyState, status: PolicyView.Status, actions: PolicyView.Actions, @ViewBuilder general: () -> General
  ) {
    self.general = general()
    self.state = state
    self.status = status
    self.actions = actions
  }

  public var body: some View {
    TabView {
      general.frame(maxHeight: .infinity, alignment: .top).tabItem { Text(verbatim: "General") }
      policy(.permissions).tabItem { Text(verbatim: "Permissions") }
      policy(.limits).tabItem { Text(verbatim: "Policy") }
    }
    .padding(.top, 10).frame(width: 580, height: 640)
    .sheet(isPresented: Binding(get: { status.question != nil }, set: { if !$0 { actions.keepEditing() } })) {
      if let question = status.question {
        PolicyQuestionView(question: question, isSaving: status.isSaving, actions: actions)
      }
    }
  }

  private func policy(_ part: PolicyPart) -> some View {
    PolicyView(part, state: state, status: status, actions: actions, pending: $pending)
  }
}

/// The app's settings: Claude Code, the icon in the Dock, the notice of a long run, and the acknowledgements.
public struct SettingsView: View {
  @Binding private var dockIcon: DockIcon
  @Binding private var isOn: Bool
  @Binding private var thresholdMs: UInt64
  private let isRefused: Bool
  private let openSystemSettings: () -> Void
  private let openConnect: () -> Void
  private let updates: Updates?
  private let openLicences: () -> Void

  /// Looking for new versions, in an app that can.
  public struct Updates {
    let isAutomatic: Binding<Bool>
    let check: () -> Void

    public init(isAutomatic: Binding<Bool>, check: @escaping () -> Void) {
      self.isAutomatic = isAutomatic
      self.check = check
    }
  }

  /// `isRefused` says that macOS does not let the app show notices.
  public init(
    dockIcon: Binding<DockIcon>, isOn: Binding<Bool>, thresholdMs: Binding<UInt64>, isRefused: Bool,
    openSystemSettings: @escaping () -> Void, openConnect: @escaping () -> Void,
    updates: Updates?, openLicences: @escaping () -> Void
  ) {
    self.updates = updates
    self.openLicences = openLicences
    _dockIcon = dockIcon
    _isOn = isOn
    _thresholdMs = thresholdMs
    self.isRefused = isRefused
    self.openSystemSettings = openSystemSettings
    self.openConnect = openConnect
  }

  public var body: some View {
    Form {
      Section {
        HStack {
          Text(verbatim: "Claude Code and other harnesses")
          Spacer(minLength: 8)
          Button(action: openConnect) { Text(verbatim: "Connect…") }
        }
      }
      Section {
        Picker(selection: $dockIcon) {
          ForEach(DockIcon.allCases, id: \.self) { Text(verbatim: words($0)).tag($0) }
        } label: {
          Text(verbatim: "Show the icon in the Dock")
        }
      }
      Section {
        Toggle(isOn: $isOn) { Text(verbatim: "Tell me when a long run ends") }
        Picker(selection: $thresholdMs) {
          ForEach(choices, id: \.self) { Text(verbatim: Shown.duration($0)).tag($0) }
        } label: {
          Text(verbatim: "A run is long when it takes more than")
        }
        .disabled(!isOn)
        if isRefused {
          HStack(alignment: .firstTextBaseline) {
            Message(
              title: "macOS does not let this app show notices.", detail: "Allow them in System Settings.",
              isWarning: true)
            Spacer(minLength: 8)
            Button(action: openSystemSettings) { Text(verbatim: "Open System Settings") }
          }
        }
      } header: {
        Text(verbatim: "Notices")
      } footer: {
        Note("A notice has the project's name, the verdict and the duration. It never has the command or the output.")
          .frame(maxWidth: .infinity, alignment: .leading)
      }
      if let updates {
        Section {
          Toggle(isOn: updates.isAutomatic) { Text(verbatim: "Look for new versions") }
          Button(action: updates.check) { Text(verbatim: "Look now…") }
        } header: {
          Text(verbatim: "Updates")
        } footer: {
          Note("Looking asks github.com, which sees your address and the app's version, and nothing of your runs. The app looks only while it is open.")
            .frame(maxWidth: .infinity, alignment: .leading)
        }
      }
      Section {
        Button(action: openLicences) { Text(verbatim: "Open the licences…") }
      } header: {
        Text(verbatim: "Acknowledgements")
      } footer: {
        Note("Of the libraries that are in this app.").frame(maxWidth: .infinity, alignment: .leading)
      }
    }
    .formStyle(.grouped)
    .frame(width: 480)
    .fixedSize(horizontal: false, vertical: true)
  }

  private func words(_ choice: DockIcon) -> String {
    switch choice {
    case .never: return "Never"
    case .withWindow: return "While a window is open"
    case .always: return "Always"
    }
  }

  /// The thresholds to choose from, with the one chosen when a preference holds another.
  private var choices: [UInt64] { Set(NoticeModel.thresholds + [thresholdMs]).sorted() }
}
