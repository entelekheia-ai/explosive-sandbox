// SPDX-License-Identifier: Apache-2.0

/// Text that equals only the same bytes. Two `String`s are equal when they differ in how a letter is composed, as "é"
/// can be, and to the core those are two names.
public struct Exact: Hashable, Sendable, ExpressibleByStringLiteral {
  public let text: String

  public init(_ text: String) { self.text = text }
  public init(stringLiteral text: String) { self.text = text }

  public static func == (one: Exact, other: Exact) -> Bool { one.text.utf8.elementsEqual(other.text.utf8) }

  public func hash(into hasher: inout Hasher) {
    for byte in text.utf8 { hasher.combine(byte) }
  }
}
