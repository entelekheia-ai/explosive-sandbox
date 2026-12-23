// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// What gives a notice to macOS.
@MainActor public protocol NoticePoster: AnyObject {
  /// Asks the person to allow notices, which macOS does once, and says whether they are allowed.
  func ask() async -> Bool
  /// Whether notices are allowed; nothing while nobody has been asked.
  func isAllowed() async -> Bool?
  func post(_ notice: Notice)
}

/// Whether the notice of a long run is on, its threshold, and the runs already seen. The first two are kept in
/// the app's preferences; the last only in memory.
@MainActor public final class NoticeModel: ObservableObject {
  /// The thresholds a person can choose, in milliseconds.
  public static let thresholds: [UInt64] = [10, 30, 60, 120, 300, 600, 1800].map { $0 * 1000 }

  @Published public private(set) var isOn: Bool
  @Published public private(set) var thresholdMs: UInt64
  /// Whether the notice is on and macOS does not let the app show one.
  @Published public private(set) var isRefused = false

  private static let onKey = "noticeOn"
  private static let thresholdKey = "noticeThresholdMs"

  private let poster: any NoticePoster
  private let preferences: UserDefaults
  /// The runs of the last read; nothing before the first.
  private var seen: Set<String>?
  /// The notices due while the person is being asked, since macOS shows none before the answer.
  private var held: [Notice]?
  /// The question the person has not answered, shared by all who ask meanwhile.
  private var asking: Task<Bool, Never>?

  public init(poster: any NoticePoster, preferences: UserDefaults = .standard) {
    self.poster = poster
    self.preferences = preferences
    let stored = preferences.integer(forKey: Self.thresholdKey)
    isOn = preferences.bool(forKey: Self.onKey)
    thresholdMs = stored > 0 ? UInt64(stored) : Notice.defaultThresholdMs
  }

  /// Turns the notice on or off. Turning it on asks macOS for its permission.
  public func setOn(_ isOn: Bool) async {
    guard isOn != self.isOn else { return }
    self.isOn = isOn
    preferences.set(isOn, forKey: Self.onKey)
    guard isOn else {
      // What ended before it is turned on again is not told.
      if held != nil { held = [] }
      isRefused = false
      return
    }
    let isAllowed = await ask()
    if self.isOn { isRefused = !isAllowed }
  }

  private func ask() async -> Bool {
    if let asking { return await asking.value }
    held = []
    let question = Task { await poster.ask() }
    asking = question
    let isAllowed = await question.value
    asking = nil
    let due = held ?? []
    held = nil
    if isAllowed, isOn { due.forEach(poster.post) }
    return isAllowed
  }

  /// Changes the threshold for the runs that end from now on: a lower one does not tell of those that ended before.
  public func setThreshold(_ milliseconds: UInt64) {
    guard milliseconds != thresholdMs, milliseconds > 0 else { return }
    thresholdMs = milliseconds
    preferences.set(Int(clamping: milliseconds), forKey: Self.thresholdKey)
  }

  /// Asks macOS again whether notices are allowed, which a person changes outside the app. The person is asked only
  /// when the notice is on and nobody was.
  public func refreshPermission() async {
    var isAllowed = await poster.isAllowed()
    // On, and never asked: the preference outlived what macOS knew of the app.
    if isOn, isAllowed == nil { isAllowed = await ask() }
    isRefused = isOn && isAllowed == false
  }

  /// Posts the notices due for the last runs of `status`. To be called on every read, also while the notice is off,
  /// so that turning it on tells nothing of the runs that ended before.
  public func saw(_ status: Status) {
    let due = isOn ? Notice.due(in: status.recent, seen: seen, thresholdMs: thresholdMs) : []
    seen = Set(status.recent.compactMap(\.id))
    if held != nil { held?.append(contentsOf: due) } else { due.forEach(poster.post) }
  }
}
