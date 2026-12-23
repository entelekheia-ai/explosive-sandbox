// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// The app's link, `explosive-sandbox://run/<localName>`. Any program and any web page can open one.
public enum RunLink {
  private static let start = "explosive-sandbox://run/"

  /// The run `link` names, or nothing for a link of any other form. There may be no such run.
  ///
  /// Refused: another scheme or host, a user, a port, a query, a fragment, a path that is not one component, and
  /// a percent escape.
  public static func runName(in link: URL) -> String? {
    // Bytes, not parts: the name's form has none of the characters that would begin another part of a link.
    let text = link.absoluteString.utf8
    guard text.starts(with: start.utf8) else { return nil }
    let name = String(decoding: text.dropFirst(start.utf8.count), as: UTF8.self)
    return isRunName(name: name) ? name : nil
  }
}
