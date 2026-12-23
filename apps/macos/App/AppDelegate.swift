// SPDX-License-Identifier: Apache-2.0
import AppKit
import Combine
import SandboxKit
import SandboxUI
import SwiftUI

/// Owns the models and the two windows, and takes the links and the clicks on notices.
///
/// The windows are AppKit's: a scene could only be opened by a view that is there, and one would open for a link
/// that is refused.
@MainActor final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
  let queue = QueueModel()
  let run = RunModel()
  let orchard = Orchard()
  private let poster = SystemNotices()
  private(set) lazy var notices = NoticeModel(poster: poster)

  private var history: NSWindow?
  private var settings: NSWindow?
  private var watching: AnyCancellable?

  // Before the launch ends: macOS gives the click that started the app only to who is there by then.
  func applicationWillFinishLaunching(_ notification: Notification) {
    poster.open = { [weak self] in self?.showRun($0) }
    poster.start()
    _ = notices
    watching = queue.$state.sink { [weak self] state in self?.changed(state) }
    queue.start()
  }

  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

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
        "Sandbox history", HistoryRoot(app: self, queue: queue, run: run), size: CGSize(width: 960, height: 680),
        name: "history")
    history = window
    queue.setOpen(.history, true)
    front(window)
  }

  func showSettings() {
    let window = settings ?? window("Sandbox settings", SettingsRoot(notices: notices), size: nil, name: "settings")
    settings = window
    front(window)
  }

  func windowWillClose(_ notification: Notification) {
    guard let window = notification.object as? NSWindow, window === history else { return }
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
    if case .current(let status) = state { notices.saw(status) }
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
    NSApp.activate(ignoringOtherApps: true)
    window.makeKeyAndOrderFront(nil)
  }
}

/// The history over the app's state.
private struct HistoryRoot: View {
  let app: AppDelegate
  @ObservedObject var queue: QueueModel
  @ObservedObject var run: RunModel
  @StateObject private var clock = SecondClock()

  var body: some View {
    HistoryView(state: queue.state, run: run.state, selection: run.selection, now: clock.now, choose: app.choose)
      .background(
        WindowSight { isSeen, _ in
          clock.run(isSeen)
          queue.setCovered(.history, !isSeen)
        })
  }
}

/// The settings over the app's preferences.
private struct SettingsRoot: View {
  @ObservedObject var notices: NoticeModel

  var body: some View {
    SettingsView(
      isOn: Binding(get: { notices.isOn }, set: { isOn in Task { await notices.setOn(isOn) } }),
      thresholdMs: Binding(get: { notices.thresholdMs }, set: { notices.setThreshold($0) }),
      isRefused: notices.isRefused,
      openSystemSettings: {
        NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.Notifications-Settings.extension")!)
      }
    )
    .background(WindowSight { isSeen, _ in if isSeen { refresh() } })
    // Back from System Settings, which need not have covered this window.
    .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
      refresh()
    }
  }

  private func refresh() { Task { await notices.refreshPermission() } }
}
