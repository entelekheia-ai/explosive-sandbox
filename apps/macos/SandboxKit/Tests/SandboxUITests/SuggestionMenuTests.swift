// SPDX-License-Identifier: Apache-2.0
import AppKit
import SwiftUI
import XCTest

@testable import SandboxKit
@testable import SandboxUI

/// The menu under a field, over what is clicked and typed.
@MainActor final class SuggestionMenuTests: XCTestCase {
  private final class Field: ObservableObject {
    @Published var isOpen = false
    @Published var isFocused = true
    @Published var words: [Exact] = ["alpine", "debian:trixie-slim", "node:22-alpine"]
    var chosen: [Exact] = []
  }

  private struct FieldView: View {
    @ObservedObject var field: Field
    var body: some View {
      Color.clear.frame(width: 300, height: 24)
        .background(
          SuggestionMenu(
            title: "On this Mac", words: field.words, isFocused: field.isFocused, isOpen: $field.isOpen,
            choose: { field.chosen.append($0) })
        )
        .padding(100)
    }
  }

  private let field = Field()
  private var drawing: Drawing!
  private var anchor: SuggestionAnchor { drawing.all(SuggestionAnchor.self)[0] }

  override func setUp() async throws {
    drawing = Drawing(FieldView(field: field))
    drawing.window.alphaValue = 0
    drawing.window.setFrameOrigin(CGPoint(x: -9000, y: -9000))
    drawing.window.orderFrontRegardless()
    drawing.settle()
  }

  override func tearDown() async throws {
    field.isFocused = false
    drawing.settle()
    drawing.window.orderOut(nil)
  }

  private func press(_ code: UInt16, _ flags: NSEvent.ModifierFlags = [], in window: NSWindow? = nil) -> Bool {
    let event = NSEvent.keyEvent(
      with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
      windowNumber: (window ?? drawing.window).windowNumber, context: nil, characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: code)!
    defer { drawing.settle() }
    return anchor.isTaken(event)
  }

  private func click(_ point: CGPoint) {
    let event = NSEvent.mouseEvent(
      with: .leftMouseDown, location: point, modifierFlags: [], timestamp: 0,
      windowNumber: drawing.window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
    XCTAssertFalse(anchor.isTaken(event), "a click is always for what it is on")
    drawing.settle()
  }

  func testAClickOnTheFieldOpensItUnderTheFieldAndOneElsewhereClosesIt() throws {
    XCTAssertNil(anchor.panel)
    click(CGPoint(x: 250, y: 112))
    let panel = try XCTUnwrap(anchor.panel)
    XCTAssertEqual(panel.parent, drawing.window)
    XCTAssertFalse(panel.isKeyWindow)
    let place = drawing.window.convertToScreen(anchor.convert(anchor.bounds, to: nil))
    XCTAssertEqual(panel.frame.minX, place.minX)
    XCTAssertEqual(panel.frame.width, place.width)
    XCTAssertTrue(panel.frame.maxY <= place.minY || panel.frame.minY >= place.maxY, "it does not cover the field")
    click(CGPoint(x: 20, y: 20))
    XCTAssertNil(anchor.panel)
    XCTAssertEqual(drawing.window.childWindows ?? [], [])
  }

  func testTheArrowsAndReturnChoose() {
    XCTAssertFalse(press(36), "Return is the field's while the menu is closed")
    XCTAssertTrue(press(125))
    XCTAssertNotNil(anchor.panel)
    XCTAssertFalse(press(36), "and while nothing is picked, so that what was typed is added")
    for _ in 0..<2 { XCTAssertTrue(press(125)) }
    XCTAssertTrue(press(36))
    XCTAssertEqual(field.chosen, ["debian:trixie-slim"])
    XCTAssertNil(anchor.panel)
    _ = press(125)
    XCTAssertTrue(press(126))
    XCTAssertTrue(press(36))
    XCTAssertEqual(field.chosen.last, "node:22-alpine")
  }

  func testEscapeTheLossOfTheKeyboardAndNoWordsCloseIt() {
    _ = press(125)
    XCTAssertTrue(press(53))
    XCTAssertNil(anchor.panel)
    XCTAssertFalse(press(53), "a second one is for the window")
    _ = press(125)
    field.words = []
    drawing.settle()
    XCTAssertNil(anchor.panel)
    field.words = ["alpine"]
    drawing.settle()
    XCTAssertNotNil(anchor.panel)
    field.isFocused = false
    drawing.settle()
    XCTAssertNil(anchor.panel)
  }

  /// The policy's own form: the field of the images, and no other, opens the menu when it gets the keyboard.
  func testTheFieldOfTheImagesOpensItWhenItGetsTheKeyboard() throws {
    let text = """
      { "images": {"default": "alpine", "allowed": ["alpine"]}, "masks": [], "networks": ["offline"],
        "backends": {"default": "apple-container", "allowed": ["apple-container"]} }
      """
    let draft = try XCTUnwrap(PolicyDraft(opened: text, applied: text))
    let edited = Edited(draft)
    let form = Drawing(FormView(edited: edited), size: CGSize(width: 580, height: 1900))
    form.window.alphaValue = 0
    form.window.setFrameOrigin(CGPoint(x: -9000, y: -9000))
    form.window.orderFrontRegardless()
    form.settle()
    defer { form.window.orderOut(nil) }
    let anchor = try XCTUnwrap(form.all(SuggestionAnchor.self).first)
    let fields = form.all(NSTextField.self).filter(\.isEditable)
    func place(_ view: NSView) -> CGRect { view.convert(view.bounds, to: nil) }
    let own = try XCTUnwrap(fields.first { place($0).intersects(place(anchor)) })
    let other = try XCTUnwrap(fields.first { $0 !== own })

    XCTAssertTrue(form.window.makeFirstResponder(other))
    form.settle(0.3)
    XCTAssertNil(anchor.panel)
    XCTAssertTrue(form.window.makeFirstResponder(own))
    form.settle(0.3)
    let panel = try XCTUnwrap(anchor.panel)
    // The one that is typed into keeps the keyboard.
    XCTAssertTrue(form.window.firstResponder === own.currentEditor())
    let height = panel.frame.height
    // What an input method is still composing is not the menu's, nor are its keys.
    let editor = try XCTUnwrap(own.currentEditor() as? NSTextView)
    let nowhere = NSRange(location: NSNotFound, length: 0)
    func press(_ code: UInt16) -> Bool {
      anchor.isTaken(
        NSEvent.keyEvent(
          with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: form.window.windowNumber,
          context: nil, characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: code)!)
    }
    editor.setMarkedText("n", selectedRange: NSRange(location: 1, length: 0), replacementRange: nowhere)
    for code: UInt16 in [125, 126, 36, 53] { XCTAssertFalse(press(code), "\(code)") }
    editor.unmarkText()
    XCTAssertTrue(press(125))
    editor.selectAll(nil)
    editor.insertText("node", replacementRange: editor.selectedRange())
    form.settle(0.3)
    XCTAssertLessThan(try XCTUnwrap(anchor.panel).frame.height, height, "fewer are left")
    XCTAssertTrue(form.window.makeFirstResponder(other))
    form.settle(0.3)
    XCTAssertNil(anchor.panel)
    XCTAssertEqual(edited.draft, draft)

    // A name in its other form is another name, and what is added is what was typed last.
    XCTAssertTrue(form.window.makeFirstResponder(own))
    for name in ["caf\u{E9}", "cafe\u{301}"] {
      let editor = try XCTUnwrap(own.currentEditor() as? NSTextView)
      editor.selectAll(nil)
      editor.insertText(name, replacementRange: editor.selectedRange())
      form.settle(0.2)
    }
    (own.currentEditor() as? NSTextView)?.insertNewline(nil)
    form.settle(0.3)
    XCTAssertEqual(edited.draft.words(of: .images), ["alpine", "cafe\u{301}"])
  }

  private final class Edited: ObservableObject {
    @Published var draft: PolicyDraft
    init(_ draft: PolicyDraft) { self.draft = draft }
  }

  private struct FormView: View {
    @ObservedObject var edited: Edited
    @State private var pending: [PolicyList: Exact] = [:]
    var body: some View {
      PolicyView(
        .limits, state: .open(edited.draft),
        status: .init(images: ImageList(names: ["alpine:latest", "debian:trixie-slim", "node:22-alpine"])),
        actions: .init(
          edit: { $0(&edited.draft) }, save: {}, confirm: { _ in }, keepEditing: {}, reopen: {}, showFile: {},
          chooseFolder: { nil }), pending: $pending)
    }
  }

  func testKeysThatAreNotForItAreLeftAlone() {
    XCTAssertFalse(press(125, .shift))
    XCTAssertNil(anchor.panel)
    XCTAssertTrue(press(125))
    for flags in [NSEvent.ModifierFlags.shift, .command, .option, .control] { XCTAssertFalse(press(126, flags)) }
    let other = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: false)
    other.isReleasedWhenClosed = false
    XCTAssertFalse(press(125, in: other))
    // Of an arrow the system sets these two, and they are no modifier.
    XCTAssertTrue(press(125, [.numericPad, .function]))
  }

  func testAScrollAndAnotherWindowCloseIt() throws {
    _ = press(125)
    let scroll = try XCTUnwrap(
      CGEvent(scrollWheelEvent2Source: nil, units: .line, wheelCount: 1, wheel1: 1, wheel2: 0, wheel3: 0)
        .flatMap(NSEvent.init(cgEvent:)))
    XCTAssertFalse(anchor.isTaken(scroll))
    drawing.settle()
    XCTAssertNil(anchor.panel)
    _ = press(125)
    XCTAssertNotNil(anchor.panel)
    NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: drawing.window)
    drawing.settle()
    XCTAssertNil(anchor.panel)
  }

  func testNothingIsListenedToWithoutTheKeyboard() {
    XCTAssertTrue(anchor.isListening)
    field.isFocused = false
    drawing.settle()
    XCTAssertFalse(anchor.isListening)
    field.isFocused = true
    drawing.settle()
    let anchor = anchor
    XCTAssertTrue(anchor.isListening)
    drawing.window.contentView = nil
    XCTAssertFalse(anchor.isListening)
  }

  func testAClickOnAWordChoosesIt() throws {
    click(CGPoint(x: 250, y: 112))
    let panel = try XCTUnwrap(anchor.panel)
    // The middle of the first row, counted from the bottom.
    let place = CGPoint(x: 60, y: panel.frame.height - 24 - 12)
    for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
      panel.sendEvent(
        NSEvent.mouseEvent(
          with: type, location: place, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
          windowNumber: panel.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!)
      drawing.settle()
    }
    XCTAssertEqual(field.chosen, ["alpine"])
    XCTAssertNil(anchor.panel)
  }
}
