// SPDX-License-Identifier: Apache-2.0
import AppKit
import Combine
import SandboxKit
import SandboxUI
import SwiftUI

/// Owns the models and the windows, and takes the links and the clicks on notices.
///
/// The windows are AppKit's: a scene could only be opened by a view that is there, and one would open for a link
/// that is refused.
@MainActor final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
  let queue = QueueModel()
  let run = RunModel()
  let orchard = Orchard()
  let dock = DockModel()
  let policy = PolicyModel()
  let container = ContainerSystem()
  let images = LocalImages()
  let connection = ConnectModel()
  private(set) lazy var updates = Updates()
  let stopper = StopModel()
  let verifier = VerifyModel()
  let certificates = CertificateModel()
  private let poster = SystemNotices()
  private(set) lazy var notices = NoticeModel(poster: poster)

  private var history: NSWindow?
  private var settings: NSWindow?
  private var connect: NSWindow?
  private var watching: AnyCancellable?
  private var choosing: AnyCancellable?

  // Before the launch ends: macOS gives the click that started the app only to who is there by then.
  func applicationWillFinishLaunching(_ notification: Notification) {
    poster.open = { [weak self] in self?.showRun($0) }
    poster.start()
    _ = notices
    watching = queue.$state.sink { [weak self] state in self?.changed(state) }
    queue.start()
    Task { await connection.start() }
    _ = updates
    choosing = dock.$choice.sink { [weak self] choice in self?.placeInDock(choice) }
  }

  /// Neither a step at work nor edits of the policy are let go of without a word.
  func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
    for question in QuitQuestion.all(isConnecting: connection.isWorking, isEdited: policy.isEdited) {
      let alert = NSAlert()
      alert.messageText = question.title
      alert.informativeText = question.detail
      alert.addButton(withTitle: "Cancel")
      alert.addButton(withTitle: question.yes).hasDestructiveAction = true
      NSApp.activate(ignoringOtherApps: true)
      guard alert.runModal() == .alertFirstButtonReturn else { continue }
      if question == .edits { showSettings() }
      return .terminateCancel
    }
    return .terminateNow
  }

  /// A check that nobody can read goes with the app. A certificate that is being saved is not cut in the middle.
  func applicationWillTerminate(_ notification: Notification) { verifier.stopAll() }

  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

  /// A click on the Dock's icon, or the app opened again: with no window to bring back, the history.
  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
    guard !hasWindow(but: nil) else { return true }
    showHistory()
    return false
  }

  func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool { true }

  /// A link that is refused changes nothing, and opens no window.
  func application(_ application: NSApplication, open urls: [URL]) {
    guard let name = urls.lazy.compactMap(RunLink.runName).last else { return }
    showRun(name)
  }

  /// Shows the window with the run `localName` chosen. There may be no such run.
  func showRun(_ localName: String) {
    choose(localName)
    showHistory()
  }

  /// Chooses a run for the window, open or not.
  func choose(_ localName: String) {
    var isLive = false
    if case .current(let status) = queue.state {
      isLive = (status.holders + status.waiters).contains { $0.localName == localName }
    }
    run.select(localName, isLive: isLive)
  }

  func showHistory() {
    let window =
      history
      ?? window(
        "Sandbox history",
        HistoryRoot(
          app: self, queue: queue, run: run, policy: policy, container: container, stopper: stopper, verifier: verifier,
          certificates: certificates), size: CGSize(width: 960, height: 680),
        name: "history")
    history = window
    queue.setOpen(.history, true)
    front(window)
  }

  func showSettings() {
    let window = settings ?? window("Sandbox settings", SettingsRoot(notices: notices, app: self, dock: dock, policy: policy, images: images, updates: updates), size: nil, name: "settings")
    settings = window
    front(window)
  }

  func showConnect() {
    let window =
      connect
      ?? window(
        "Connect to Claude Code", ConnectRoot(model: connection, policy: policy, container: container), size: nil,
        name: "connect")
    connect = window
    connection.wasOpened()
    // What was done stays on the screen until the window is asked for again.
    Task { await connection.look() }
    front(window)
  }

  func windowWillClose(_ notification: Notification) {
    guard let window = notification.object as? NSWindow else { return }
    placeInDock(dock.choice, closing: window)
    guard window === history else { return }
    queue.setOpen(.history, false)
    // The window goes with the run it showed, whose text can be large. Its place is remembered under its name,
    // which the next one takes.
    history = nil
    run.clear()
    window.setFrameAutosaveName("")
    DispatchQueue.main.async { window.contentViewController = nil }
  }

  private func changed(_ state: QueueState) {
    if history != nil { run.stateChanged(state) }
    if case .current(let status) = state {
      notices.saw(status)
      stopper.saw(status)
    }
  }

  /// A window that outlives its closing for as long as it is referred to, as large as what it holds when it has no `size`.
  private func window(_ title: String, _ content: some View, size: CGSize?, name: String) -> NSWindow {
    let window = NSWindow(contentViewController: NSHostingController(rootView: content))
    window.title = title
    window.styleMask = size == nil ? [.titled, .closable] : [.titled, .closable, .miniaturizable, .resizable]
    window.isReleasedWhenClosed = false
    window.isRestorable = false
    window.delegate = self
    if let size {
      window.setContentSize(size)
      window.contentMinSize = HistoryView.leastSize
    }
    window.center()
    window.setFrameAutosaveName(name)
    return window
  }

  /// An app with no Dock icon is not brought to the front by its window alone.
  private func front(_ window: NSWindow) {
    placeInDock(dock.choice, opening: true)
    NSApp.activate(ignoringOtherApps: true)
    window.makeKeyAndOrderFront(nil)
  }

  /// Whether a window is open, minimized or not, besides `closing`, which is still there while it closes.
  private func hasWindow(but closing: NSWindow?) -> Bool {
    [history, settings, connect].contains { window in
      guard let window, window !== closing else { return false }
      return window.isVisible || window.isMiniaturized
    }
  }

  private func placeInDock(_ choice: DockIcon, opening: Bool = false, closing: NSWindow? = nil) {
    let policy: NSApplication.ActivationPolicy =
      choice.isShown(hasWindow: opening || hasWindow(but: closing)) ? .regular : .accessory
    guard policy != NSApp.activationPolicy() else { return }
    let key = NSApp.keyWindow
    NSApp.setActivationPolicy(policy)
    // macOS takes an app that leaves the Dock from the front, and its windows with it.
    guard policy == .accessory, let key, key !== closing, [history, settings, connect].contains(key) else { return }
    DispatchQueue.main.async {
      NSApp.activate(ignoringOtherApps: true)
      key.makeKeyAndOrderFront(nil)
    }
  }
}

/// The history over the app's state.
private struct HistoryRoot: View {
  let app: AppDelegate
  @ObservedObject var queue: QueueModel
  @ObservedObject var run: RunModel
  @ObservedObject var policy: PolicyModel
  @ObservedObject var container: ContainerSystem
  @ObservedObject var stopper: StopModel
  @ObservedObject var verifier: VerifyModel
  @ObservedObject var certificates: CertificateModel
  @StateObject private var clock = SecondClock()
  @StateObject private var orchard: OrchardOffer
  @State private var isSeen = false

  init(
    app: AppDelegate, queue: QueueModel, run: RunModel, policy: PolicyModel, container: ContainerSystem, stopper: StopModel,
    verifier: VerifyModel, certificates: CertificateModel
  ) {
    self.app = app
    self.queue = queue
    self.run = run
    self.policy = policy
    self.container = container
    self.stopper = stopper
    self.verifier = verifier
    self.certificates = certificates
    _orchard = StateObject(wrappedValue: OrchardOffer(app.orchard))
  }

  private var note: String? { orchard.noted == run.selection ? orchard.note : nil }

  var body: some View {
    HistoryView(
      state: queue.state, system: StartOffer(container, isUsed: policy.usesContainers), run: run.state,
      selection: run.selection, now: clock.now,
      orchard: OrchardAction(offered: orchard.names, note: note, open: orchard.open), stop: StopAction(stopper),
      verify: VerifyAction(verifier, isNever: policy.asksNoRegistry, run: run), certificate: certificate,
      startSystem: { installsKernel in Task { await container.start(installsKernel: installsKernel) } },
      choose: app.choose
    )
    .background(
      WindowSight { isSeen, _ in
        self.isSeen = isSeen
        clock.run(isSeen)
        queue.setCovered(.history, !isSeen)
      }
    )
    .task(id: OrchardQuestion(isSeen: isSeen, state: queue.state)) { orchard.look(queue.state, isSeen: isSeen) }
    .task(id: isSeen) { if isSeen { await look(container, policy) } }
    .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
      if isSeen { Task { await look(container, policy) } }
    }
    .onChange(of: run.selection) { orchard.forgetNote() }
  }

  private var certificate: CertificateAction {
    CertificateAction(
      states: certificates.states, texts: certificates.texts, open: certificates.open, close: certificates.close,
      edit: certificates.edit, save: save,
      show: { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: $0)]) })
  }

  private func save(_ target: RunFolder, to place: CertificateAction.Place) {
    var folder: String?
    if place == .chosenFolder {
      let panel = NSOpenPanel()
      panel.canChooseFiles = false
      panel.canChooseDirectories = true
      panel.canCreateDirectories = true
      panel.prompt = "Save"
      panel.message = "Choose the folder that gets .explosive-sandbox/journal and the certificate in it."
      guard panel.runModal() == .OK, let path = panel.url?.path else { return }
      folder = path
    }
    Task {
      await certificates.save(target, to: folder, isOffline: verifier.isOffline)
      // The certificate is one of the facts of the run, and the check it may have made is kept.
      run.readAgain()
    }
  }
}

/// The settings over the app's preferences and the policy file.
private struct SettingsRoot: View {
  @ObservedObject var notices: NoticeModel
  let app: AppDelegate
  @ObservedObject var dock: DockModel
  @ObservedObject var policy: PolicyModel
  @ObservedObject var images: LocalImages
  @ObservedObject var updates: Updates

  var body: some View {
    SettingsTabs(
      state: policy.state,
      status: .init(
        refusal: policy.refusal, question: policy.question, isSaving: policy.isSaving, canSave: policy.canSave,
        images: images.list),
      actions: .init(
        edit: policy.edit, save: { Task { await policy.save() } },
        confirm: { asked in Task { await policy.confirm(asked) } }, keepEditing: policy.keepEditing,
        reopen: { Task { await policy.reopen() } }, showFile: showFile, chooseFolder: chooseFolder)
    ) {
      general
    }
    .background(WindowSight { isSeen, _ in if isSeen { refresh() } })
    // Back from System Settings, from an editor, or from a terminal that downloaded an image, which need not have covered
    // this window. The file is not read again over an edit.
    .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
      refresh()
    }
  }

  private var general: some View {
    SettingsView(
      dockIcon: Binding(get: { dock.choice }, set: { dock.choose($0) }),
      isOn: Binding(get: { notices.isOn }, set: { isOn in Task { await notices.setOn(isOn) } }),
      thresholdMs: Binding(get: { notices.thresholdMs }, set: { notices.setThreshold($0) }),
      isRefused: notices.isRefused,
      openSystemSettings: {
        NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.Notifications-Settings.extension")!)
      }, openConnect: app.showConnect,
      updates: updates.isThere
        ? .init(isAutomatic: Binding(get: { updates.isAutomatic }, set: { updates.setAutomatic($0) }), check: updates.check) : nil,
      openLicences: {
        if let file = Bundle.main.url(forResource: "Licenses", withExtension: "txt") { NSWorkspace.shared.open(file) }
      }
    )
  }

  private func refresh() {
    updates.refresh()
    Task { await notices.refreshPermission() }
    Task { await policy.refresh() }
    Task { await images.ask() }
  }

  private func showFile() {
    guard let path = policy.path else { return }
    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
  }

  private func chooseFolder() -> String? {
    let panel = NSOpenPanel()
    panel.canChooseFiles = false
    panel.canChooseDirectories = true
    panel.prompt = "Add"
    return panel.runModal() == .OK ? panel.url?.path : nil
  }
}

/// Connecting to Claude Code, over this Mac.
private struct ConnectRoot: View {
  @ObservedObject var model: ConnectModel
  @ObservedObject var policy: PolicyModel
  @ObservedObject var container: ContainerSystem
  @State private var isSeen = false

  var body: some View {
    ConnectView(
      status: .init(
        state: model.state, findings: model.findings, isWorking: model.isWorking, hasChanged: model.hasChanged,
        oldSessions: model.oldSessions, missing: model.missing,
        system: StartOffer(container, isUsed: policy.usesContainers), server: model.server, byHand: model.byHand),
      actions: .init(
        connect: {
          Task {
            await model.connect()
            await policy.refresh()
          }
        }, lookAgain: { Task { await model.look() } }, setUpAgain: { Task { await model.setUpAgain() } },
        chooseProgram: chooseProgram,
        startSystem: { installsKernel in
          Task {
            await container.start(installsKernel: installsKernel)
            // What the setup said was missing is of before.
            await model.setUpAgain()
          }
        },
        copy: { text in
          NSPasteboard.general.clearContents()
          NSPasteboard.general.setString(text, forType: .string)
        })
    )
    .background(WindowSight { isSeen, _ in self.isSeen = isSeen })
    .task(id: isSeen) { if isSeen { await look(container, policy) } }
    // Back from a terminal, where an image was downloaded or the system started.
    .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
      if isSeen { Task { await look(container, policy) } }
    }
  }

  private func chooseProgram() {
    let panel = NSOpenPanel()
    panel.canChooseDirectories = false
    panel.showsHiddenFiles = true
    panel.prompt = "Choose"
    panel.message = "Choose the program claude of Claude Code."
    guard panel.runModal() == .OK, let path = panel.url?.path else { return }
    Task { await model.choose(path) }
  }
}

/// Asks whether the container system runs, when the policy lets a run use it. Once each time a window is seen, and not at
/// intervals: it starts a program.
@MainActor func look(_ container: ContainerSystem, _ policy: PolicyModel) async {
  await policy.refresh()
  if policy.usesContainers { await container.ask() }
}

extension StopAction {
  @MainActor init(_ model: StopModel) {
    self.init(
      states: model.states, ask: model.ask, cancel: model.cancel, confirm: { name in Task { await model.confirm(name) } })
  }
}

extension VerifyAction {
  /// `run` shows the answer, which it is told of as soon as a check ends.
  @MainActor init(_ model: VerifyModel, isNever: Bool, run: RunModel) {
    self.init(
      states: model.states, choice: model.choice, isNever: isNever,
      verify: { target in
        Task {
          await model.verify(target, isNever: isNever)
          run.askAgain()
        }
      },
      answer: { target, choice in
        Task {
          await model.answer(target, choice)
          run.askAgain()
        }
      }, choose: model.choose, cancel: model.cancel, stop: model.stop)
  }
}
