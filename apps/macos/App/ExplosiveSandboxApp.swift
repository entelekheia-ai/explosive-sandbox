// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCommand
import ExplosiveSandboxCore
import SandboxKit
import SandboxUI
import SwiftUI

/// The one executable of the product. Started as `explosive-sandbox`, the link beside it in the bundle or one that leads to it, it is
/// the command line; by any other name, the app.
@main enum Main {
  static func main() {
    // Before anything of AppKit: a command costs no more than one that is a program of its own.
    if CommandLine.arguments.first.map({ ($0 as NSString).lastPathComponent }) == "explosive-sandbox" {
      exit(explosive_sandbox_command())
    }
    ExplosiveSandboxApp.main()
  }
}

/// The menu-bar app. It only wires: what it knows and decides is in `SandboxKit`, and what it draws in `SandboxUI`.
struct ExplosiveSandboxApp: App {
  @NSApplicationDelegateAdaptor private var delegate: AppDelegate

  var body: some Scene {
    MenuBarExtra {
      MenuRoot(app: delegate, model: delegate.queue, policy: delegate.policy, container: delegate.container, connection: delegate.connection, stopper: delegate.stopper)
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
  @ObservedObject var policy: PolicyModel
  @ObservedObject var container: ContainerSystem
  @ObservedObject var connection: ConnectModel
  @ObservedObject var stopper: StopModel
  @Environment(\.dismiss) private var dismiss
  @StateObject private var clock = SecondClock()
  @State private var isSeen = false
  @State private var maxHeight: CGFloat = 600
  @StateObject private var orchard: OrchardOffer

  init(app: AppDelegate, model: QueueModel, policy: PolicyModel, container: ContainerSystem, connection: ConnectModel, stopper: StopModel) {
    self.app = app
    self.model = model
    self.policy = policy
    self.container = container
    self.connection = connection
    self.stopper = stopper
    _orchard = StateObject(wrappedValue: OrchardOffer(app.orchard))
  }

  var body: some View {
    MenuView(
      state: model.state, system: StartOffer(container, isUsed: policy.usesContainers), connect: connection.offer, now: clock.now,
      offered: orchard.names, note: orchard.note, stop: StopAction(stopper), maxHeight: maxHeight, isAnimated: isSeen,
      actions: .init(
        openRun: { name in leave { app.showRun(name) } }, openInOrchard: orchard.open,
        openHistory: { leave(app.showHistory) }, openSettings: { leave(app.showSettings) },
        openConnect: { leave(app.showConnect) },
        startSystem: { installsKernel in Task { await container.start(installsKernel: installsKernel) } },
        quit: { NSApp.terminate(nil) })
    )
    .background(
      WindowSight { isSeen, screen in
        if let screen { maxHeight = screen.visibleFrame.height - 24 }
        self.isSeen = isSeen
        clock.run(isSeen)
        model.setOpen(.menu, isSeen)
        orchard.forgetNote()
      }
    )
    .task(id: isSeen) { if isSeen { await look(container, policy) } }
    .task(id: OrchardQuestion(isSeen: isSeen, state: model.state)) { orchard.look(model.state, isSeen: isSeen) }
  }

  /// The menu does not close by itself for a button, and would stand before the window.
  private func leave(_ open: () -> Void) {
    dismiss()
    open()
  }
}
