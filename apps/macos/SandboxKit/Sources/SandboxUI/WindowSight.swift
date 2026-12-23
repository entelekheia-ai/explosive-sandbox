// SPDX-License-Identifier: Apache-2.0
import AppKit
import SwiftUI

/// A view that draws nothing and says whether the window it is in can be seen: on the screen, and not wholly
/// behind others.
///
/// A menu's window keeps its content while it is closed, so what costs power is stopped by this and not by a view
/// being gone.
public struct WindowSight: NSViewRepresentable {
  private let onChange: @MainActor (_ isSeen: Bool, _ screen: NSScreen?) -> Void

  /// `onChange` is called once the view is in a window and then on each change, and never while a view is being
  /// updated. `screen` is the one the window is on.
  public init(onChange: @escaping @MainActor (_ isSeen: Bool, _ screen: NSScreen?) -> Void) {
    self.onChange = onChange
  }

  public func makeNSView(context: Context) -> NSView { SightView() }

  public func updateNSView(_ view: NSView, context: Context) { (view as? SightView)?.onChange = onChange }
}

final class SightView: NSView {
  var onChange: (@MainActor (Bool, NSScreen?) -> Void)?
  /// What was last said; nothing before the first time.
  private var isSeen: Bool?

  override func viewDidMoveToWindow() {
    NotificationCenter.default.removeObserver(self)
    if let window {
      NotificationCenter.default.addObserver(
        self, selector: #selector(lookSoon), name: NSWindow.didChangeOcclusionStateNotification, object: window)
    }
    lookSoon()
  }

  @objc func lookSoon() {
    // It holds the view, so that one taken out of its window still says so.
    DispatchQueue.main.async { self.look() }
  }

  private func look() {
    let isSeen = window.map { $0.isVisible && $0.occlusionState.contains(.visible) } ?? false
    guard isSeen != self.isSeen else { return }
    self.isSeen = isSeen
    onChange?(isSeen, window?.screen)
  }
}

/// The time, each second while it runs, for what a view shows of it.
@MainActor public final class SecondClock: ObservableObject {
  @Published public private(set) var now = Date()
  private var ticking: Task<Void, Never>?

  public init() {}

  deinit { ticking?.cancel() }

  /// Starts it, giving the time at once, or stops it.
  public func run(_ isOn: Bool) {
    guard isOn != (ticking != nil) else { return }
    ticking?.cancel()
    ticking = nil
    guard isOn else { return }
    now = Date()
    ticking = Task { [weak self] in
      while (try? await Task.sleep(nanoseconds: 1_000_000_000)) != nil { self?.now = Date() }
    }
  }
}
