// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import UserNotifications

/// Notices through macOS, and the clicks on them.
@MainActor final class SystemNotices: NSObject, NoticePoster, UNUserNotificationCenterDelegate {
  /// Called with the run of a notice that was clicked, a name of a run's form.
  var open: ((String) -> Void)?

  private nonisolated static let runKey = "run"
  private let center = UNUserNotificationCenter.current()

  /// Starts to take clicks.
  func start() { center.delegate = self }

  func ask() async -> Bool { (try? await center.requestAuthorization(options: [.alert, .sound])) ?? false }

  func isAllowed() async -> Bool? {
    switch await center.notificationSettings().authorizationStatus {
    case .notDetermined: return nil
    case .denied: return false
    default: return true
    }
  }

  func post(_ notice: Notice) {
    let content = UNMutableNotificationContent()
    content.title = notice.title
    content.body = notice.body
    content.sound = .default
    if let name = notice.localName { content.userInfo = [Self.runKey: name] }
    center.add(UNNotificationRequest(identifier: notice.id, content: content, trigger: nil))
  }

  /// Also while a window of the app is in front.
  nonisolated func userNotificationCenter(
    _ center: UNUserNotificationCenter, willPresent notification: UNNotification
  ) async -> UNNotificationPresentationOptions { [.banner, .list, .sound] }

  nonisolated func userNotificationCenter(
    _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
  ) async {
    guard let name = response.notification.request.content.userInfo[Self.runKey] as? String else { return }
    await MainActor.run { open?(name) }
  }
}
