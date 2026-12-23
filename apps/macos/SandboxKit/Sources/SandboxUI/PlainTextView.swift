// SPDX-License-Identifier: Apache-2.0
import AppKit
import SwiftUI

/// Text of a run, which has been through `Shown.visible`, to read, select, search and copy. It has no markup and no
/// links, and a megabyte of it scrolls.
struct PlainTextView: NSViewRepresentable {
  let text: String
  let label: String

  func makeCoordinator() -> Coordinator { Coordinator() }

  /// What the view shows, kept because asking the view would copy the text.
  final class Coordinator { var text = "" }

  func makeNSView(context: Context) -> NSScrollView {
    // TextKit 1: the newer one lays out a long text whole before it can be scrolled to its end.
    let view = NSTextView(usingTextLayoutManager: false)
    view.layoutManager?.allowsNonContiguousLayout = true
    // Not the system's monospaced font: it has none of the signs `visible` writes, and finding another font for
    // each takes a minute in one long line.
    view.font = NSFont(name: "Menlo", size: 11) ?? .userFixedPitchFont(ofSize: 11)
    view.textColor = .labelColor
    view.isRichText = false
    view.importsGraphics = false
    view.isEditable = false
    view.isSelectable = true
    view.isAutomaticLinkDetectionEnabled = false
    view.isAutomaticDataDetectionEnabled = false
    view.usesFindBar = true
    view.drawsBackground = false
    view.textContainerInset = NSSize(width: 11, height: 8)
    view.minSize = .zero
    view.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude)
    view.isVerticallyResizable = true
    view.isHorizontallyResizable = false
    view.autoresizingMask = [.width]
    view.textContainer?.widthTracksTextView = true

    let scroll = NSScrollView()
    scroll.documentView = view
    scroll.hasVerticalScroller = true
    scroll.drawsBackground = true
    scroll.backgroundColor = .textBackgroundColor
    return scroll
  }

  func updateNSView(_ scroll: NSScrollView, context: Context) {
    guard let view = scroll.documentView as? NSTextView else { return }
    view.setAccessibilityLabel(label)
    // A text set again would lose the place and the selection.
    guard context.coordinator.text != text else { return }
    context.coordinator.text = text
    view.string = text
    view.scroll(.zero)
  }
}
