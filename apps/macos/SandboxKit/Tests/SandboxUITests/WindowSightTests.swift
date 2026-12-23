// SPDX-License-Identifier: Apache-2.0
import AppKit
import SwiftUI
import XCTest

@testable import SandboxUI

@MainActor final class WindowSightTests: XCTestCase {
  /// A window that is told whether it can be seen, for a machine whose screen is off.
  private final class ToldWindow: NSWindow {
    var isSeen = false {
      didSet { NotificationCenter.default.post(name: NSWindow.didChangeOcclusionStateNotification, object: self) }
    }
    override var isVisible: Bool { true }
    override var occlusionState: NSWindow.OcclusionState { isSeen ? .visible : [] }
  }

  private var seen: [Bool] = []

  private func settle(_ seconds: TimeInterval = 0.05) { RunLoop.main.run(until: Date().addingTimeInterval(seconds)) }

  /// As the app does while it runs: what macOS says of a real window comes with its events.
  private func handleEvents(_ seconds: TimeInterval) {
    let end = Date().addingTimeInterval(seconds)
    while let event = NSApp.nextEvent(matching: .any, until: end, inMode: .default, dequeue: true) {
      NSApp.sendEvent(event)
    }
  }

  private func put(in window: NSWindow) {
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(
      rootView: Text(verbatim: "x").background(WindowSight { isSeen, _ in self.seen.append(isSeen) }))
    settle()
  }

  func testItSaysEachChangeOnce() {
    _ = NSApplication.shared
    let window = ToldWindow(
      contentRect: CGRect(x: 0, y: 0, width: 50, height: 50), styleMask: [], backing: .buffered, defer: false)
    put(in: window)
    XCTAssertEqual(seen, [false])
    window.isSeen = true
    settle()
    window.isSeen = true
    settle()
    XCTAssertEqual(seen, [false, true])
    window.isSeen = false
    settle()
    window.isSeen = true
    settle()
    XCTAssertEqual(seen, [false, true, false, true])
    // The view goes and the window stays.
    window.contentView = nil
    settle()
    XCTAssertEqual(seen, [false, true, false, true, false])
  }

  /// A panel that comes and goes as the menu's does, its content kept.
  func testAPanelOnTheScreenIsSeenAndOneTakenOffIsNot() throws {
    NSApplication.shared.finishLaunching()
    try XCTSkipIf(CGDisplayIsAsleep(CGMainDisplayID()) != 0, "needs a screen that is on")
    let session = CGSessionCopyCurrentDictionary() as? [String: Any]
    try XCTSkipIf(session?["CGSSessionScreenIsLocked"] as? Bool == true, "needs a screen that is not locked")
    let panel = NSPanel(
      contentRect: CGRect(x: 40, y: 40, width: 60, height: 40), styleMask: [.nonactivatingPanel], backing: .buffered,
      defer: false)
    panel.level = .statusBar
    put(in: panel)
    XCTAssertEqual(seen, [false])
    for round in 1...2 {
      panel.orderFrontRegardless()
      handleEvents(1)
      XCTAssertEqual(seen.count, round * 2)
      XCTAssertEqual(seen.last, true)
      panel.orderOut(nil)
      handleEvents(1)
      XCTAssertEqual(seen.count, round * 2 + 1)
      XCTAssertEqual(seen.last, false)
    }
  }

  func testTheClockGivesTheTimeOnlyWhileItRuns() {
    let clock = SecondClock()
    settle(1.2)
    let first = clock.now
    clock.run(true)
    XCTAssertGreaterThan(clock.now, first)
    let started = clock.now
    settle(1.3)
    XCTAssertGreaterThan(clock.now, started)
    clock.run(false)
    let stopped = clock.now
    settle(1.3)
    XCTAssertEqual(clock.now, stopped)
  }
}
