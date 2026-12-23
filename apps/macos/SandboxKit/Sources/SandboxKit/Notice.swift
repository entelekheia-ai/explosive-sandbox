// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// The notice that a long run ended. It can appear on a locked screen, so it never holds output, the command or
/// a reason.
public struct Notice: Equatable, Sendable {
  /// How long a run has to be longer than, when the person has chosen nothing.
  public static let defaultThresholdMs: UInt64 = 60_000

  /// The run's identifier, for the runs already told.
  public let id: String
  /// The run to show when the notice is clicked; absent when the entry has no name of a run's form.
  public let localName: String?
  /// The project's name.
  public let title: String
  /// The verdict and the duration.
  public let body: String

  /// The moment after which a run has to end to give a notice: the later of the app's start and of the notice
  /// being turned on. Nothing while it is off, which it is until somebody turns it on.
  public static func moment(appStartedAt: Date, turnedOnAt: Date?) -> Date? {
    turnedOnAt.map { max($0, appStartedAt) }
  }

  /// The notices due for the runs `recent`, given newest first as the status does, and returned oldest first.
  ///
  /// A run is due whatever its verdict when it ended after `moment`, took longer than `thresholdMs` and its
  /// identifier is not in `told`. One without an identifier, an end or a duration never is. With no `moment`
  /// nothing is due.
  public static func due(
    in recent: [Entry], since moment: Date?, thresholdMs: UInt64 = defaultThresholdMs, told: Set<String>
  ) -> [Notice] {
    guard let moment else { return [] }
    var told = told
    return recent.reversed().compactMap { entry in
      guard let id = entry.id, let took = entry.durationMs, took > thresholdMs,
        let ended = Shown.moment(entry.endedAt), ended > moment, told.insert(id).inserted
      else { return nil }
      return Notice(
        id: id, localName: entry.localName.flatMap { isRunName(name: $0) ? $0 : nil },
        title: Shown.name(of: entry),
        body: "\(Shown.verdict(of: entry)) · \(Shown.duration(took))")
    }
  }
}
