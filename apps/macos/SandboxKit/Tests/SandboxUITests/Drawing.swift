// SPDX-License-Identifier: Apache-2.0
import AppKit
import SwiftUI
import XCTest

/// A view in a window that is never seen.
@MainActor final class Drawing {
  let window: NSWindow
  private let host: NSHostingView<AnyView>

  /// `size` is the window's; without one it is as large as the view asks to be.
  init(_ view: some View, size: CGSize? = nil, isDark: Bool = false) {
    _ = NSApplication.shared
    host = NSHostingView(rootView: AnyView(view.background(Color(nsColor: .windowBackgroundColor))))
    window = NSWindow(
      contentRect: CGRect(origin: .zero, size: size ?? CGSize(width: 100, height: 100)),
      styleMask: [.titled, .resizable],
      backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.appearance = NSAppearance(named: isDark ? .darkAqua : .aqua)
    window.contentView = host
    window.setContentSize(size ?? host.fittingSize)
    settle()
  }

  var size: CGSize { host.frame.size }

  func settle(_ seconds: TimeInterval = 0.05) {
    for _ in 0..<4 {
      window.layoutIfNeeded()
      RunLoop.main.run(until: Date().addingTimeInterval(seconds / 4))
    }
  }

  func image() -> NSBitmapImageRep { image(of: host) }

  /// With the window's own frame around it.
  func image(titled title: String) -> NSBitmapImageRep {
    window.title = title
    window.styleMask.formUnion([.closable, .miniaturizable])
    settle()
    let square = image(of: host.superview ?? host)
    // The corners that the window server would have cut.
    let rounded = square.copy() as! NSBitmapImageRep
    NSGraphicsContext.saveGraphicsState()
    defer { NSGraphicsContext.restoreGraphicsState() }
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rounded)
    let all = NSRect(origin: .zero, size: square.size)
    NSColor.clear.set()
    all.fill(using: .copy)
    let edge = NSBezierPath(roundedRect: all.insetBy(dx: 0.5, dy: 0.5), xRadius: 14, yRadius: 14)
    NSGraphicsContext.saveGraphicsState()
    edge.addClip()
    square.draw(in: all)
    NSGraphicsContext.restoreGraphicsState()
    NSColor.gray.withAlphaComponent(0.5).setStroke()
    edge.stroke()
    return rounded
  }

  private func image(of host: NSView) -> NSBitmapImageRep {
    let image = NSBitmapImageRep(
      bitmapDataPlanes: nil, pixelsWide: Int(host.bounds.width * 2), pixelsHigh: Int(host.bounds.height * 2),
      bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
      bytesPerRow: 0, bitsPerPixel: 0)!
    image.size = host.bounds.size
    host.cacheDisplay(in: host.bounds, to: image)
    return image
  }

  /// Every view of the class `kind` in it.
  func all<Kind: NSView>(_ kind: Kind.Type) -> [Kind] {
    func under(_ view: NSView) -> [Kind] { [view as? Kind].compactMap { $0 } + view.subviews.flatMap(under) }
    return under(host)
  }

  /// Clicks at `point`, counted from the top left. A window that is ordered out takes no click, so it is ordered in
  /// for as long as that takes, clear and far from any screen.
  func click(_ point: CGPoint) {
    showUnseen { send(point) }
  }

  /// Does `work` while the window is ordered in.
  func showUnseen(_ work: () -> Void) {
    window.alphaValue = 0
    window.setFrameOrigin(CGPoint(x: -9000, y: -9000))
    window.orderFrontRegardless()
    settle()
    defer { window.orderOut(nil) }
    work()
  }

  private func send(_ point: CGPoint) {
    let place = host.convert(host.isFlipped ? point : CGPoint(x: point.x, y: host.bounds.height - point.y), to: nil)
    for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
      window.sendEvent(
        NSEvent.mouseEvent(
          with: type, location: place, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
          windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!)
      settle()
    }
  }

  /// Types a key with a code of its own, as an arrow.
  func type(_ code: UInt16, _ character: Int) {
    let text = String(UnicodeScalar(UInt16(character))!)
    window.sendEvent(
      NSEvent.keyEvent(
        with: .keyDown, location: .zero, modifierFlags: [.numericPad, .function],
        timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
        characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: code)!)
    settle()
  }
}

/// Where to write the drawings, from SANDBOX_SHOTS, to look at them; nothing when it is not set.
let shots = ProcessInfo.processInfo.environment["SANDBOX_SHOTS"]
