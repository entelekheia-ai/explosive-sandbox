// SPDX-License-Identifier: Apache-2.0

/// What is asked before the app quits, each with an answer that goes back.
public enum QuitQuestion: Equatable, Sendable {
  /// A step of connecting is at work.
  case connecting
  /// The policy has edits that were not saved.
  case edits

  public static func all(isConnecting: Bool, isEdited: Bool) -> [QuitQuestion] {
    (isConnecting ? [.connecting] : []) + (isEdited ? [.edits] : [])
  }

  public var title: String {
    switch self {
    case .connecting: return "Quit while Claude Code is being connected?"
    case .edits: return "Quit without saving the policy?"
    }
  }

  public var detail: String {
    switch self {
    case .connecting: 
      return "The steps that are not done yet are left out. A plugin that is being installed may stay with its options not checked, and then its "
        + "setting `secure` may be off. The menu offers to go on the next time."
    case .edits: return "What you changed in the settings is lost."
    }
  }

  public var yes: String {
    switch self {
    case .connecting: return "Quit now"
    case .edits: return "Quit without saving"
    }
  }
}
