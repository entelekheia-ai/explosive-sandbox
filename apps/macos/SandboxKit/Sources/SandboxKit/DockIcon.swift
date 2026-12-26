// SPDX-License-Identifier: Apache-2.0
import Foundation

/// When the app has an icon in the Dock. The raw value is what the preferences keep.
public enum DockIcon: String, CaseIterable, Sendable {
  case never
  case withWindow
  case always

  /// Whether the icon is there now. `hasWindow` says that a window of the app is open, minimized or not; the menu
  /// is none.
  public func isShown(hasWindow: Bool) -> Bool {
    switch self {
    case .never: return false
    case .withWindow: return hasWindow
    case .always: return true
    }
  }
}

/// The person's choice of `DockIcon`, kept in the app's preferences.
@MainActor public final class DockModel: ObservableObject {
  @Published public private(set) var choice: DockIcon

  private static let key = "dockIcon"
  private let preferences: UserDefaults

  /// The choice is `withWindow` until the person makes one, and when the preference holds none that is known.
  public init(preferences: UserDefaults = .standard) {
    self.preferences = preferences
    choice = (preferences.object(forKey: Self.key) as? String).flatMap(DockIcon.init) ?? .withWindow
  }

  public func choose(_ choice: DockIcon) {
    guard choice != self.choice else { return }
    preferences.set(choice.rawValue, forKey: Self.key)
    self.choice = choice
  }
}
