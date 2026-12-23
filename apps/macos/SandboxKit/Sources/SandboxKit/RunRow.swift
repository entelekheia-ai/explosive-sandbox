// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore

/// A run in a list, known by something no other row has: entries are files other processes write, and two can carry
/// one name, or none.
public struct RunRow: Equatable, Identifiable, Sendable {
  /// The run's name for the first row that has it, else the row's place.
  public let id: String
  public let entry: Entry
  /// The run to show when the row is chosen; absent when the entry has no name of a run's form.
  public var localName: String? { Self.openable(entry) }

  /// The runs of a status as the history lists them.
  public struct Lists: Equatable, Sendable {
    /// Those that hold a slot.
    public let running: [RunRow]
    /// Those that wait for one, the longest wait first. The queue has no order, so a place here is none in it.
    public let waiting: [RunRow]
    /// Those that ended, newest first.
    public let ended: [RunRow]

    /// Rows whose `id` is in one of the three lists only.
    public init(_ status: Status) {
      var ids = Set<String>()
      func rows(_ entries: [Entry], _ list: String) -> [RunRow] {
        entries.enumerated().map { at, entry in
          let name = openable(entry).flatMap { ids.insert($0).inserted ? $0 : nil }
          return RunRow(id: name ?? "\(list)#\(at)", entry: entry)
        }
      }
      running = rows(status.holders, "running")
      waiting = rows(status.waiters.sorted { ($0.elapsedMs ?? 0) > ($1.elapsedMs ?? 0) }, "waiting")
      ended = rows(status.recent, "ended")
    }

    /// All of them, in the order of the lists.
    public var all: [RunRow] { running + waiting + ended }
  }

  static func openable(_ entry: Entry) -> String? {
    entry.localName.flatMap { isRunName(name: $0) ? $0 : nil }
  }
}
