// SPDX-License-Identifier: Apache-2.0
import XCTest

@testable import SandboxKit

@MainActor final class DockIconTests: XCTestCase {
  func testWhenTheIconIsThere() {
    let cases: [(DockIcon, Bool, Bool)] = [(.never, false, false), (.withWindow, false, true), (.always, true, true)]
    XCTAssertEqual(cases.count, DockIcon.allCases.count)
    for (choice, without, with) in cases {
      XCTAssertEqual(choice.isShown(hasWindow: false), without, "\(choice)")
      XCTAssertEqual(choice.isShown(hasWindow: true), with, "\(choice)")
    }
  }

  func testItIsWithAWindowUntilChosenAndTheChoiceIsKept() {
    let preferences = Preferences()
    let model = DockModel(preferences: preferences)
    XCTAssertEqual(model.choice, .withWindow)
    for choice in [DockIcon.never, .always, .withWindow] {
      model.choose(choice)
      XCTAssertEqual(DockModel(preferences: preferences).choice, choice)
    }
    for odd in ["later", 7] as [Any] {
      preferences.set(odd, forKey: "dockIcon")
      XCTAssertEqual(DockModel(preferences: preferences).choice, .withWindow)
    }
  }
}
