// SPDX-License-Identifier: Apache-2.0
import XCTest

@testable import SandboxKit

final class RunLinkTests: XCTestCase {
  func testALinkGivesTheNameOfARun() throws {
    let url = try XCTUnwrap(URL(string: "explosive-sandbox://run/\(runName)"))
    XCTAssertEqual(RunLink.runName(in: url), runName)
  }

  /// Class: every part of a link but the scheme, the host and one name of a run's form.
  func testAnyOtherLinkGivesNothing() {
    for link in [
      "https://run/\(runName)", "explosive-sandbox2://run/\(runName)", "explosive-sandbox:run/\(runName)",
      "explosive-sandbox:///run/\(runName)", "explosive-sandbox:/run/\(runName)",
      "explosive-sandbox://stop/\(runName)", "explosive-sandbox:///\(runName)",
      "explosive-sandbox://user@run/\(runName)", "explosive-sandbox://user:pw@run/\(runName)",
      "explosive-sandbox://run:80/\(runName)", "explosive-sandbox://run:/\(runName)",
      "explosive-sandbox://run/\(runName)?", "explosive-sandbox://run/\(runName)?a=b",
      "explosive-sandbox://run/\(runName)#", "explosive-sandbox://run/\(runName)#a",
      "explosive-sandbox://run", "explosive-sandbox://run/", "explosive-sandbox://run//\(runName)",
      "explosive-sandbox://run/\(runName)/", "explosive-sandbox://run/\(runName)/stop",
      "explosive-sandbox://run/./\(runName)", "explosive-sandbox://run/../run/\(runName)",
      "explosive-sandbox://run/%72\(runName.dropFirst())", "explosive-sandbox://run/\(runName)%00",
      "explosive-sandbox://run/\(runName)%0A", "explosive-sandbox://run/\(runName);a",
      "explosive-sandbox://run/r1", "explosive-sandbox://run/slot-0", "explosive-sandbox://run/..",
      "explosive-sandbox://run/r+1-0-20261210T140310123456789Z", "explosive-sandbox://run/\(runName)\u{301}",
    ] {
      // Foundation refuses some of these itself, and a link it refuses never reaches the app.
      guard let url = URL(string: link) else { continue }
      XCTAssertNil(RunLink.runName(in: url), link)
    }
  }
}
