// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import SwiftUI

/// The menu-bar app. It only draws: what it knows and decides is in `SandboxKit`.
@main struct ExplosiveSandboxApp: App {
  @StateObject private var model: QueueModel

  init() {
    let model = QueueModel()
    model.start()
    _model = StateObject(wrappedValue: model)
  }

  var body: some Scene {
    MenuBarExtra {
      MenuView(model: model)
        .onAppear { model.setOpen(.menu, true) }
        .onDisappear { model.setOpen(.menu, false) }
    } label: {
      Text(verbatim: "Sandbox")
    }
    .menuBarExtraStyle(.window)
  }
}
