// SPDX-License-Identifier: Apache-2.0
import Foundation

/// New versions of the app, found and installed by Sparkle. It asks the user once whether it may look by itself, at the second start.
///
/// Only a release has the key that updates are signed with. Without one there is nothing here, and nothing is asked of the network.
///
/// Sparkle is in the app and not linked with it: the command is this same executable, and is not to load what it never uses.
@MainActor final class Updates: ObservableObject {
  @Published private(set) var isAutomatic = false
  /// A `SPUStandardUpdaterController`, whose updater has started.
  private let controller: NSObject?

  init(app: Bundle = .main) {
    let key = app.object(forInfoDictionaryKey: "SUPublicEDKey") as? String
    controller = key?.isEmpty == false ? Self.start(in: app) : nil
    isAutomatic = controller?.value(forKeyPath: Self.automatic) as? Bool ?? false
  }

  private static let automatic = "updater.automaticallyChecksForUpdates"

  private static func start(in app: Bundle) -> NSObject? {
    guard let folder = app.privateFrameworksURL,
      Bundle(url: folder.appendingPathComponent("Sparkle.framework"))?.load() == true,
      let type = NSClassFromString("SPUStandardUpdaterController") as? NSObject.Type
    else {
      NSLog("Sparkle cannot be loaded, so this app looks for no new version")
      return nil
    }
    let made = type.perform(NSSelectorFromString("alloc"))?.takeUnretainedValue() as? NSObject
    let start = NSSelectorFromString("initWithUpdaterDelegate:userDriverDelegate:")
    guard let made, made.responds(to: start) else { return nil }
    return made.perform(start, with: nil, with: nil)?.takeUnretainedValue() as? NSObject
  }

  var isThere: Bool { controller != nil }

  func check() { controller?.perform(NSSelectorFromString("checkForUpdates:"), with: nil) }

  func setAutomatic(_ isOn: Bool) {
    controller?.setValue(isOn, forKeyPath: Self.automatic)
    refresh()
  }

  /// Sparkle's own question changes it too.
  func refresh() { isAutomatic = controller?.value(forKeyPath: Self.automatic) as? Bool ?? false }
}
