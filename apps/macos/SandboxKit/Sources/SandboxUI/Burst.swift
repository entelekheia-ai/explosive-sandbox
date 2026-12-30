// SPDX-License-Identifier: Apache-2.0
import AppKit
import SandboxKit
import SwiftUI

/// The burst of the app's icon, as in `hooks/pane.tsx`.
struct Burst: Shape {
  /// The drawing's points on a square of 100: where it begins, then each curve's control and end.
  private static let start = CGPoint(x: 75, y: 14)
  private static let curves: [(CGPoint, CGPoint)] = [
    (60, 47, 87, 45), (62, 57, 81, 81), (47, 59, 33, 84), (44, 60, 12, 65), (40, 48, 15, 31), (46, 44, 39, 19),
    (47, 43, 75, 14),
  ].map { (CGPoint(x: $0.0, y: $0.1), CGPoint(x: $0.2, y: $0.3)) }

  func path(in rect: CGRect) -> Path {
    var path = Path()
    path.move(to: Self.start)
    for (control, end) in Self.curves { path.addQuadCurve(to: end, control: control) }
    path.closeSubpath()
    let side = min(rect.width, rect.height)
    return path.applying(
      CGAffineTransform(translationX: rect.midX - side / 2, y: rect.midY - side / 2)
        .scaledBy(x: side / 100, y: side / 100))
  }
}

/// The burst beside what runs: lit and slowly glowing while something does, dull when nothing does.
struct BurstMark: View {
  let isRunning: Bool
  let isAnimated: Bool
  @Environment(\.accessibilityReduceMotion) private var reducesMotion

  var body: some View {
    let (light, dark) =
      isRunning
      ? (Color(red: 1, green: 0.83, blue: 0.37), Color(red: 0.94, green: 0.29, blue: 0))
      : (Color(red: 0.73, green: 0.72, blue: 0.69), Color(red: 0.56, green: 0.55, blue: 0.53))
    let drawn = Burst()
      .fill(RadialGradient(colors: [light, dark], center: .center, startRadius: 0, endRadius: 20))
      .overlay(Burst().stroke(dark, style: StrokeStyle(lineWidth: 1.2, lineJoin: .round)))
      .frame(width: 40, height: 40)
    Group {
      // Two views and not one: an animation that repeats goes on, in a window that is closed too, until its view
      // is gone.
      if isRunning && isAnimated && !reducesMotion {
        Glow(light: NSColor(light), dark: NSColor(dark)).frame(width: 40, height: 40)
      } else {
        drawn
      }
    }
    .accessibilityElement()
    .accessibilityLabel(Text(verbatim: isRunning ? "Running" : "Idle"))
  }

  /// The burst that glows, by Core Animation: one of SwiftUI's makes this process draw each of its frames.
  private struct Glow: NSViewRepresentable {
    let light: NSColor
    let dark: NSColor

    func makeNSView(context: Context) -> NSView { GlowView(light: light, dark: dark) }
    func updateNSView(_ view: NSView, context: Context) {}
  }

  private final class GlowView: NSView {
    private let burst = CALayer()

    init(light: NSColor, dark: NSColor) {
      super.init(frame: CGRect(x: 0, y: 0, width: 40, height: 40))
      wantsLayer = true
      let shape = Burst().path(in: bounds).cgPath
      let (ground, mask, line) = (CAGradientLayer(), CAShapeLayer(), CAShapeLayer())
      mask.path = shape
      ground.type = .radial
      ground.colors = [light.cgColor, dark.cgColor]
      ground.startPoint = CGPoint(x: 0.5, y: 0.5)
      ground.endPoint = CGPoint(x: 1, y: 1)
      ground.mask = mask
      line.path = shape
      line.fillColor = nil
      line.strokeColor = dark.cgColor
      line.lineWidth = 1.2
      line.lineJoin = .round
      for layer in [burst, ground, line] { layer.frame = bounds }
      burst.addSublayer(ground)
      burst.addSublayer(line)
      layer?.addSublayer(burst)
    }

    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }

    /// A layer loses its animations with its window.
    override func viewDidMoveToWindow() {
      super.viewDidMoveToWindow()
      burst.removeAllAnimations()
      guard let window else { return }
      for layer in [burst] + (burst.sublayers ?? []) { layer.contentsScale = window.backingScaleFactor }
      for (key, value) in [("transform.scale", 0.88), ("opacity", 0.75)] {
        let glow = CABasicAnimation(keyPath: key)
        glow.fromValue = 1
        glow.toValue = value
        glow.duration = 1.2
        glow.autoreverses = true
        glow.repeatCount = .infinity
        glow.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        burst.add(glow, forKey: key)
      }
    }
  }
}

/// The app's icon in the menu bar.
public enum BarIcon {
  /// The burst for the menu bar's own colours: filled while something runs, an outline while nothing does, and a
  /// broken outline while that is not known.
  public static func image(_ state: QueueState) -> NSImage {
    let running = running(state)
    let isFilled = running.map { $0 > 0 } ?? false
    let image = NSImage(size: NSSize(width: 18, height: 18), flipped: true) { rect in
      guard let context = NSGraphicsContext.current?.cgContext else { return false }
      context.addPath(Burst().path(in: isFilled ? rect.insetBy(dx: -1, dy: -1) : rect).cgPath)
      context.setLineWidth(1.2)
      context.setLineJoin(.round)
      if running == nil { context.setLineDash(phase: 0, lengths: [2, 1.6]) }
      context.drawPath(using: isFilled ? .fill : .stroke)
      return true
    }
    image.isTemplate = true
    return image
  }

  /// The same in words.
  public static func words(_ state: QueueState) -> String {
    switch (state, running(state)) {
    case (.reading, _): return "Sandbox, reading the queue"
    case (.unanswered, _): return "Sandbox, the queue does not answer"
    case (.refused, _): return "Sandbox, the queue cannot be read"
    case (_, let count?) where count > 0: return "Sandbox, slots in use: \(count)"
    default: return "Sandbox, nothing running"
    }
  }

  /// How many runs hold a slot; nothing when that is not known.
  private static func running(_ state: QueueState) -> Int? {
    if case .current(let status) = state { return status.holders.count }
    return nil
  }
}
