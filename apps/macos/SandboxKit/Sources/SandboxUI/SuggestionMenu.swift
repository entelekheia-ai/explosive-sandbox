// SPDX-License-Identifier: Apache-2.0
import AppKit
import SandboxKit
import SwiftUI

/// The words a field suggests, in a menu that floats under it. Put it behind the field, whose place it takes.
///
/// macOS has one of its own only from version 15. The menu never takes the keyboard from the field: it opens and
/// closes by what is clicked and typed there, and a click elsewhere, a scroll or another window closes it.
struct SuggestionMenu: NSViewRepresentable {
  let title: String
  let words: [Exact]
  /// Whether the field has the keyboard.
  let isFocused: Bool
  @Binding var isOpen: Bool
  let choose: (Exact) -> Void

  func makeNSView(context: Context) -> SuggestionAnchor { SuggestionAnchor() }

  func updateNSView(_ view: SuggestionAnchor, context: Context) { view.show(self) }

  static func dismantleNSView(_ view: SuggestionAnchor, coordinator: ()) { view.end() }
}

final class SuggestionAnchor: NSView {
  private var given: SuggestionMenu?
  /// A new one for other words, since the one a view holds is not to change while views are updated.
  private var pick = SuggestionPick()
  private(set) var panel: NSPanel?
  private var monitor: Any?
  var isListening: Bool { monitor != nil || leaving != nil }
  private var leaving: NSObjectProtocol?

  func show(_ menu: SuggestionMenu) {
    if menu.words != given?.words { pick = SuggestionPick() }
    given = menu
    if menu.isFocused { listen() } else { stopListening() }
    if menu.isFocused, menu.isOpen, !menu.words.isEmpty { open(menu) } else { close() }
  }

  func end() {
    close()
    stopListening()
    given = nil
  }

  override func viewWillMove(toWindow newWindow: NSWindow?) {
    super.viewWillMove(toWindow: newWindow)
    if newWindow !== window {
      close()
      stopListening()
    }
  }

  private func open(_ menu: SuggestionMenu) {
    guard let window else { return }
    let panel = self.panel ?? NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
    let list = SuggestionList(title: menu.title, words: menu.words, pick: pick) { [weak self] in self?.choose($0) }
    if let host = panel.contentView as? FirstClickHost { host.rootView = list } else {
      panel.contentView = FirstClickHost(rootView: list)
      panel.isOpaque = false
      panel.backgroundColor = .clear
      panel.hasShadow = true
      panel.isReleasedWhenClosed = false
    }
    let field = window.convertToScreen(convert(bounds, to: nil))
    let size = CGSize(width: field.width, height: SuggestionList.height(of: menu.words.count))
    var origin = CGPoint(x: field.minX, y: field.minY - 4 - size.height)
    if let screen = window.screen?.visibleFrame, origin.y < screen.minY { origin.y = field.maxY + 4 }
    panel.setFrame(CGRect(origin: origin, size: size), display: true)
    panel.appearance = window.effectiveAppearance
    if self.panel == nil {
      self.panel = panel
      window.addChildWindow(panel, ordered: .above)
    }
  }

  private func close() {
    guard let panel else { return }
    pick = SuggestionPick()
    self.panel = nil
    panel.parent?.removeChildWindow(panel)
    panel.orderOut(nil)
  }

  private func choose(_ word: Exact) {
    given?.isOpen = false
    given?.choose(word)
  }

  private func listen() {
    guard monitor == nil, let window else { return }
    monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .leftMouseDown, .rightMouseDown, .scrollWheel]) {
      [weak self] event in
      guard let self else { return event }
      return MainActor.assumeIsolated { self.isTaken(event) } ? nil : event
    }
    leaving = NotificationCenter.default.addObserver(
      forName: NSWindow.didResignKeyNotification, object: window, queue: .main
    ) { [weak self] _ in
      MainActor.assumeIsolated { self?.given?.isOpen = false }
    }
  }

  private func stopListening() {
    if let monitor { NSEvent.removeMonitor(monitor) }
    if let leaving { NotificationCenter.default.removeObserver(leaving) }
    monitor = nil
    leaving = nil
  }

  /// What an event means to the menu, and whether the field is not to have it.
  func isTaken(_ event: NSEvent) -> Bool {
    guard let menu = given, let window else { return false }
    if let panel, event.window === panel { return false }
    guard event.type == .keyDown else {
      let isOnField = event.window === window && bounds.contains(convert(event.locationInWindow, from: nil))
      if event.type == .scrollWheel { menu.isOpen = false } else { menu.isOpen = isOnField }
      return false
    }
    // The keys of an input method that is still composing are its own, and those with a modifier are the field's.
    let isComposing = (window.firstResponder as? NSTextInputClient)?.hasMarkedText() == true
    let modifiers = event.modifierFlags.intersection([.shift, .control, .option, .command])
    guard event.window === window, !isComposing, modifiers.isEmpty else { return false }
    let down = 125, up = 126, escape = 53, enter = [36, 76]
    let key = Int(event.keyCode)
    guard panel != nil else {
      guard key == down, !menu.words.isEmpty else { return false }
      menu.isOpen = true
      return true
    }
    let last = menu.words.count - 1
    switch key {
    case down: pick.at = min(last, (pick.at ?? -1) + 1)
    case up: pick.at = max(0, (pick.at ?? last + 1) - 1)
    case escape: menu.isOpen = false
    default:
      guard enter.contains(key), let at = pick.at, menu.words.indices.contains(at) else { return false }
      choose(menu.words[at])
    }
    return true
  }
}

/// Which of the words the arrows are on.
@MainActor final class SuggestionPick: ObservableObject {
  @Published var at: Int?
}

/// The menu's window is never the key one, and a click is still for what it is on.
private final class FirstClickHost: NSHostingView<SuggestionList> {
  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

struct SuggestionList: View {
  private static let row: CGFloat = 24
  private static let head: CGFloat = 24
  private static let mostRows = 7

  let title: String
  let words: [Exact]
  @ObservedObject var pick: SuggestionPick
  let choose: (Exact) -> Void

  static func height(of count: Int) -> CGFloat { head + CGFloat(min(count, mostRows)) * row + 6 }

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      Text(verbatim: title).font(.caption).foregroundStyle(.secondary).padding(.horizontal, 10)
        .frame(height: Self.head)
      ScrollViewReader { scroll in
        ScrollView {
          VStack(spacing: 0) {
            ForEach(words.enumerated().map { (at: $0, word: $1, shown: $1.shown) }, id: \.word) { item in
              Row(shown: item.shown, isPicked: pick.at == item.at) { choose(item.word) }
                .frame(height: Self.row).id(item.at)
            }
          }
        }
        .onChange(of: pick.at) { _, at in if let at { scroll.scrollTo(at) } }
      }
    }
    .padding(.bottom, 6)
    .background(RoundedRectangle(cornerRadius: 8).fill(Color(nsColor: .controlBackgroundColor)))
    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.quaternary))
  }

  private struct Row: View {
    let shown: String
    let isPicked: Bool
    let choose: () -> Void
    @State private var isPointedAt = false

    var body: some View {
      let isLit = isPicked || isPointedAt
      Button(action: choose) {
        Text(verbatim: shown).lineLimit(1).truncationMode(.middle)
          .foregroundStyle(isLit ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
          .padding(.horizontal, 6).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
          .background(RoundedRectangle(cornerRadius: 5).fill(isLit ? Color.accentColor : .clear))
          .contentShape(Rectangle())
      }
      .buttonStyle(.plain).padding(.horizontal, 4)
      .onHover { isPointedAt = $0 }
      .accessibilityLabel(Text(verbatim: "Add \(shown)"))
    }
  }
}
