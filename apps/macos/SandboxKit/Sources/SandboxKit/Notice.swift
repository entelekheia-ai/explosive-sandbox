// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// The notice that a long run ended. It can appear on a locked screen, so it never holds output, the command or
/// a reason.
public struct Notice: Equatable, Sendable {
  /// How long a run has to be longer than, when the person has chosen nothing.
  public static let defaultThresholdMs: UInt64 = 60_000

  /// The run's identifier.
  public let id: String
  /// The run to show when the notice is clicked; absent when the entry has no name of a run's form.
  public let localName: String?
  /// The project's name.
  public let title: String
  /// The verdict and the duration.
  public let body: String

  /// The notices due for the runs `recent`, given newest first as the status does, and returned oldest first.
  ///
  /// `seen` holds the identifiers of the runs of the read before; nothing when this is the first, which gives no
  /// notice. The journal is written in the order runs end, so the new ones are those before the first run that was
  /// seen, whatever the clock said meanwhile. A new run is due whatever its verdict when it took longer than
  /// `thresholdMs`; one without an identifier or a duration never is.
  public static func due(
    in recent: [Entry], seen: Set<String>?, thresholdMs: UInt64 = defaultThresholdMs
  ) -> [Notice] {
    guard let seen else { return [] }
    let new = recent.prefix { $0.id.map { !seen.contains($0) } ?? true }
    var told = Set<String>()
    return new.reversed().compactMap { entry in
      guard let id = entry.id, let took = entry.durationMs, took > thresholdMs, told.insert(id).inserted
      else { return nil }
      return Notice(
        id: id, localName: entry.localName.flatMap { isRunName(name: $0) ? $0 : nil },
        title: Shown.name(of: entry),
        body: "\(Shown.verdict(of: entry)) · \(Shown.duration(took))")
    }
  }
}
