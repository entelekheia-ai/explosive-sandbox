// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// How far back a timeline goes; the raw value is in seconds.
public enum TimelineRange: Int, CaseIterable, Sendable {
  case halfHour = 1800
  case twoHours = 7200
  case day = 86_400

  /// The last of the moments, a 720th of the range apart, that is not after `now`. A timeline drawn at it is at most
  /// about a point behind, and is drawn again only when it would look different.
  public func step(_ now: Date) -> Date {
    let step = Double(rawValue) / 720
    return Date(timeIntervalSinceReferenceDate: (now.timeIntervalSinceReferenceDate / step).rounded(.down) * step)
  }
}

/// One run on a timeline.
public struct TimelineBar: Equatable, Identifiable, Sendable {
  /// Unlike any other bar's of the same timeline.
  public let id: String
  /// The run to show when the bar is clicked; absent when the entry has no name of a run's form.
  public let localName: String?
  /// From 0, below `Timeline.maxRows`. It says nothing of the slot the run held.
  public let row: Int
  /// Where the bar begins, from 0 at the far end of the range to 1 at now.
  public let start: Double
  /// Where it ends, never before `start`. The two are equal for a run that ended and never ran, or whose duration is
  /// not known: it is drawn as a mark.
  public let end: Double
  /// Whether the run holds a slot now, and so has no verdict yet.
  public let isLive: Bool
  /// Whether it is known that a live run has a command, running or about to.
  public let hasCommand: Bool
  /// The class of the verdict; neutral for a live run.
  public let mark: Mark
  /// The run's name, how it ended and how long it took, or that it runs, on one line.
  public let label: String
}

/// The runs over time.
public enum Timeline {
  /// The most rows there are.
  public static let maxRows = 6

  /// The bars of the runs of `status` that worked in the `range` before `now`, by their start. One that began before
  /// the range is cut at its far end.
  ///
  /// Runs that overlap have rows of their own; what needs a row past the last is in the last. A run that ended has
  /// no bar when its end is not known, nor a live one when its start is not. A run that waits has none.
  public static func bars(of status: Status, now: Date, range: TimelineRange) -> [TimelineBar] {
    let from = now.addingTimeInterval(-Double(range.rawValue))
    var runs: [(entry: Entry, start: Date, end: Date, isLive: Bool)] = []
    for entry in status.holders {
      guard let start = Shown.began(entry) else { continue }
      runs.append((entry, min(start, now), now, true))
    }
    for entry in status.recent {
      guard let ended = Shown.moment(entry.endedAt), ended >= from else { continue }
      let end = min(ended, now)
      let took = entry.verdict == "refused" ? 0 : entry.durationMs ?? 0
      runs.append((entry, end.addingTimeInterval(-Double(took) / 1000), end, false))
    }
    runs.sort { ($0.start, $0.end) < ($1.start, $1.end) }

    var ends: [Date] = []
    var ids = Set<String>()
    return runs.enumerated().map { at, run in
      let row: Int
      if let free = ends.firstIndex(where: { $0 <= run.start }) {
        row = free
        ends[row] = run.end
      } else if ends.count < maxRows {
        row = ends.count
        ends.append(run.end)
      } else {
        row = maxRows - 1
        ends[row] = max(ends[row], run.end)
      }
      func place(_ date: Date) -> Double {
        min(1, max(0, date.timeIntervalSince(from) / Double(range.rawValue)))
      }
      let name = RunRow.openable(run.entry)
      // Not how long a live one has worked: its label would be another each second.
      let took = run.isLive ? nil : run.entry.durationMs
      return TimelineBar(
        id: name.flatMap { ids.insert($0).inserted ? $0 : nil } ?? "#\(at)", localName: name, row: row,
        start: place(run.start), end: place(run.end), isLive: run.isLive,
        hasCommand: run.isLive && Shown.work(of: run.entry) != .unknown,
        mark: run.isLive ? .neutral : Shown.mark(of: run.entry),
        label: [Shown.name(of: run.entry), run.isLive ? Shown.work(of: run.entry).word : Shown.verdict(of: run.entry), Shown.duration(took)]
          .filter { !$0.isEmpty }.joined(separator: " · "))
    }
  }
}
