// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import SandboxKit
import SandboxUI
import SwiftUI

/// The menu-bar app. It only wires: what it knows and decides is in `SandboxKit`, and what it draws in `SandboxUI`.
@main struct ExplosiveSandboxApp: App {
  @NSApplicationDelegateAdaptor private var delegate: AppDelegate

  var body: some Scene {
    MenuBarExtra {
      MenuRoot(app: delegate, model: delegate.queue)
    } label: {
      BarLabel(model: delegate.queue)
    }
    .menuBarExtraStyle(.window)
    .commands {
      CommandGroup(replacing: .appSettings) {
        Button {
          delegate.showSettings()
        } label: {
          Text(verbatim: "Settings…")
        }
        .keyboardShortcut(",")
      }
      // With no window scene there is no File menu, and so no key that closes a window.
      CommandGroup(replacing: .newItem) {
        Button {
          NSApp.keyWindow?.performClose(nil)
        } label: {
          Text(verbatim: "Close")
        }
        .keyboardShortcut("w")
      }
    }
  }
}

/// The icon in the menu bar, which says whether something runs.
private struct BarLabel: View {
  @ObservedObject var model: QueueModel

  var body: some View {
    Image(nsImage: BarIcon.image(model.state)).accessibilityLabel(Text(verbatim: BarIcon.words(model.state)))
  }
}

/// The menu over the app's state.
private struct MenuRoot: View {
  let app: AppDelegate
  @ObservedObject var model: QueueModel
  @Environment(\.dismiss) private var dismiss
  @StateObject private var clock = SecondClock()
  @State private var isSeen = false
  @State private var maxHeight: CGFloat = 600
  @State private var offered: Set<String> = []
  @State private var note: String?

  var body: some View {
    MenuView(
      state: model.state, now: clock.now, offered: offered, note: note, maxHeight: maxHeight, isAnimated: isSeen,
      actions: .init(
        openRun: { name in leave { app.showRun(name) } }, openInOrchard: openInOrchard,
        openHistory: { leave(app.showHistory) }, openSettings: { leave(app.showSettings) },
        quit: { NSApp.terminate(nil) })
    )
    .background(
      WindowSight { isSeen, screen in
        if let screen { maxHeight = screen.visibleFrame.height - 24 }
        self.isSeen = isSeen
        clock.run(isSeen)
        model.setOpen(.menu, isSeen)
        note = nil
      }
    )
    // Asked again with each state while the menu is open, and never while it is not.
    .task(id: Question(isSeen: isSeen, state: model.state)) {
      guard isSeen, case .current(let status) = model.state else {
        offered = []
        return
      }
      let names = await app.orchard.offered(among: status.holders)
      if !Task.isCancelled { offered = names }
    }
  }

  private struct Question: Equatable {
    let isSeen: Bool
    let state: QueueState
  }

  /// The menu does not close by itself for a button, and would stand before the window.
  private func leave(_ open: () -> Void) {
    dismiss()
    open()
  }

  private func openInOrchard(_ entry: Entry) {
    Task {
      switch await app.orchard.answer(for: entry) {
      case .address(let address):
        note = NSWorkspace.shared.open(address) ? nil : "Orchard could not be opened."
      case .gone: note = "\(Shown.name(of: entry)): the container is gone."
      case .unavailable: note = "Orchard cannot show this container."
      }
    }
  }
}
