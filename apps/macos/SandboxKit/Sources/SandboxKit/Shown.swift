// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// What the class of a verdict says at a glance.
public enum Mark: Equatable, Sendable {
  /// The run ended well.
  case ok
  /// The run did not run, or was stopped from outside.
  case warning
  /// The run failed, or was stopped at a limit.
  case error
  /// The app does not know the verdict, or there is none.
  case neutral
}

/// How long the command of a run that holds a slot may still work.
public enum TimeLeft: Equatable, Sendable {
  /// The command has not started, so its time does not count yet.
  case preparing
  /// Milliseconds until the run is timed out; zero when that is due.
  case left(ms: UInt64)
}

/// What is known of the command of a run that holds a slot.
public enum Work: Equatable, Sendable {
  case running
  /// The command has not started yet.
  case preparing
  /// The entry does not say, as one of version 0.2 or of a slot that is only reserved.
  case unknown

  public var word: String {
    switch self {
    case .running: return "running"
    case .preparing: return "preparing"
    case .unknown: return "holding a slot"
    }
  }
}

/// What the app says of a run, as text.
///
/// The strings of an entry were written by other processes and by the workload. Everything here returns text
/// with nothing hidden in it, which still is to be drawn as it is: with `Text(verbatim:)`, never as a localized
/// key, as markup or as a link.
public enum Shown {
  /// `text` on one line of at most `max` code points, the last of them `…` when it was cut. Control,
  /// bidirectional and invisible characters become a space, and a letter keeps two marks at most. Empty for
  /// nothing. The same as `plain` in `hooks/pane.tsx`.
  public static func plain(_ text: String?, max: Int = 60) -> String {
    var kept = String.UnicodeScalarView()
    var count = 0
    var marks = 0
    var isSpaceDue = false
    for scalar in (text ?? "").unicodeScalars {
      if hides(scalar) || scalar.properties.isWhitespace {
        isSpaceDue = count > 0
        marks = 0
        continue
      }
      marks = isMark(scalar) ? marks + 1 : 0
      if marks > marksKept { continue }
      if isSpaceDue {
        kept.append(" ")
        count += 1
        isSpaceDue = false
      }
      kept.append(scalar)
      count += 1
      if count > max {
        return String(String.UnicodeScalarView(kept.prefix(max - 1))) + "…"
      }
    }
    return String(kept)
  }

  /// `text` as `plain` gives it, and when it is too long its beginning and its end: a sentence can have a long name of another's in it, and its
  /// reason after that.
  public static func ends(_ text: String, max: Int = 400) -> String {
    let all = plain(text, max: Swift.max(max, text.unicodeScalars.count)).unicodeScalars
    guard all.count > max else { return String(all) }
    let half = (max - 1) / 2
    return String(all.prefix(half)) + "…" + String(all.suffix(half))
  }

  /// `text`, which is ready to draw, between quotes that it cannot close.
  public static func inQuotes(_ text: String) -> String {
    "“" + text.replacingOccurrences(of: "“", with: "⟨U+201C⟩").replacingOccurrences(of: "”", with: "⟨U+201D⟩") + "”"
  }

  /// `text` with its lines, for what a run printed. Newlines and tabs stay; every other control, bidirectional
  /// or invisible character is written out, as `␛` or `⟨U+202E⟩`, and so is each mark of a letter after the
  /// second. Takes time in proportion to the text, and makes it at most six times as long in bytes.
  public static func visible(_ text: String) -> String {
    // Bytes: adding to a view of a string copies it each time once it has text beyond ASCII.
    var shown: [UInt8] = []
    shown.reserveCapacity(text.utf8.count)
    var marks = 0
    for scalar in text.unicodeScalars {
      switch scalar.value {
      case 0x09, 0x0A, 0x20..<0x7F:
        marks = 0
        shown.append(UInt8(scalar.value))
      case 0..<0x20:
        marks = 0
        // The control pictures stand in the order of what they picture.
        shown.append(contentsOf: UTF8.encode(Unicode.Scalar(0x2400 + scalar.value)!)!)
      case 0x7F:
        marks = 0
        shown.append(contentsOf: "␡".utf8)
      default:
        marks = isMark(scalar) ? marks + 1 : 0
        if hides(scalar) || marks > marksKept {
          let hex = String(scalar.value, radix: 16, uppercase: true)
          let zeros = String(repeating: "0", count: Swift.max(0, 4 - hex.count))
          shown.append(contentsOf: "⟨U+\(zeros)\(hex)⟩".utf8)
        } else {
          shown.append(contentsOf: UTF8.encode(scalar)!)
        }
      }
    }
    return String(decoding: shown, as: UTF8.self)
  }

  /// `22 s`, `4 min`, `3 h`, `2 d`, rounded down; empty for no duration.
  public static func duration(_ ms: UInt64?) -> String {
    guard let ms else { return "" }
    if ms < 1000 { return "\(ms) ms" }
    let seconds = ms / 1000
    if seconds < 60 { return "\(seconds) s" }
    if seconds < 3600 { return "\(seconds / 60) min" }
    if seconds < 86_400 { return "\(seconds / 3600) h" }
    return "\(seconds / 86_400) d"
  }

  /// `24 s`, `1 min 24 s`, `3 h 5 min`, `2 d 1 h`, rounded down, for a time that is counting; empty for none.
  public static func counting(_ ms: UInt64?) -> String {
    guard let ms else { return "" }
    let seconds = ms / 1000
    if seconds < 60 { return "\(seconds) s" }
    if seconds < 3600 { return "\(seconds / 60) min \(seconds % 60) s" }
    if seconds < 86_400 { return "\(seconds / 3600) h \(seconds % 3600 / 60) min" }
    return "\(seconds / 86_400) d \(seconds % 86_400 / 3600) h"
  }

  /// A peak of memory or disk; `not measured` when it is absent, which is not zero.
  public static func peak(_ mib: UInt64?) -> String {
    mib.map { "\($0) MiB" } ?? "not measured"
  }

  /// The run's name. One in parentheses is no project's: the run had none, or it cannot be read.
  public static func name(of entry: Entry) -> String {
    if entry.id == nil { return "(a run that cannot be read)" }
    switch entry.unnamed {
    // A run with no project says so, since the name in its identifier could be a real folder's.
    case "inline-files": return "(inline files)"
    case "unnamed-project": return "(unnamed project)"
    case "unreadable-spec": return "(unreadable spec)"
    case .some(let other): return "(\(plain(other)))"
    case nil:
      let name = plain(entry.project)
      return name.isEmpty ? "(unknown run)" : name
    }
  }

  /// The verdict by its name, whether or not the app knows it; `unknown` when there is none.
  public static func verdict(of entry: Entry) -> String {
    let name = plain(entry.verdict)
    return name.isEmpty ? "unknown" : name
  }

  /// The class of the verdict. It is told from the verdict as written: one that only looks like `ok` is neutral.
  public static func mark(of entry: Entry) -> Mark {
    switch entry.verdict {
    case "ok": return .ok
    case "refused", "interrupted": return .warning
    case "exit_nonzero", "oom", "timeout", "disk_limit", "pid_limit": return .error
    default: return .neutral
    }
  }

  /// What the entry of a run that holds a slot says of its command. A run writes its timeout before it starts, and
  /// the start once there is one. The start is written only if the queue is free at that moment, so one that runs can
  /// stay `preparing`.
  public static func work(of entry: Entry) -> Work {
    if entry.startedAt != nil { return .running }
    return entry.timeoutMs == nil ? .unknown : .preparing
  }

  /// A title for the runs that hold a slot: `Running`, unless one of them may be running nothing.
  public static func title(ofHolders entries: [Entry]) -> String {
    entries.contains { work(of: $0) == .unknown } ? "In a slot" : "Running"
  }

  /// The time a run that holds a slot has left at `now`, never more than its timeout. Nothing for a run that
  /// waits or ended, for one with no timeout, and for one whose start is no moment.
  public static func timeLeft(of entry: Entry, now: Date) -> TimeLeft? {
    guard entry.heldSince != nil, let timeout = entry.timeoutMs else { return nil }
    guard let startedAt = entry.startedAt else { return .preparing }
    guard let start = moment(startedAt) else { return nil }
    // Rounded: the difference of two dates is not exact, and its last part would take a millisecond.
    let passed = UInt64(Swift.max(0, (now.timeIntervalSince(start) * 1000).rounded()))
    return .left(ms: timeout - Swift.min(timeout, passed))
  }

  /// How long a run that holds a slot has worked at `now`, in milliseconds: from the start of its command, or from
  /// the moment it got its slot while it has none. With neither, what the core counted from the run's start.
  public static func worked(_ entry: Entry, now: Date) -> UInt64? {
    guard let start = began(entry) else { return entry.elapsedMs }
    return UInt64(Swift.max(0, now.timeIntervalSince(start) * 1000))
  }

  /// `510 MiB`, `1.3 GiB`, rounded down.
  public static func memory(_ mib: UInt64) -> String {
    mib < 1024 ? "\(mib) MiB" : mib % 1024 == 0 ? "\(mib / 1024) GiB" : "\(mib / 1024).\(mib % 1024 * 10 / 1024) GiB"
  }

  /// What the runs at work use of the Mac's memory, as far as they said.
  public static func inUse(_ holders: [Entry]) -> String {
    let known = holders.compactMap(\.usage?.hostMib)
    guard !known.isEmpty else { return "use not measured yet" }
    let sum = memory(known.reduce(0) { $0 &+ min($1, 1 << 40) })
    return known.count == holders.count ? "\(sum) in use" : "at least \(sum) in use"
  }

  /// What the runs at work reserve, as the queue compares it with the budget: with the 128 MiB that a virtual machine is
  /// given beyond the ceiling of its run. A run counts as in one unless it says otherwise, as in `claim` of the core; one that
  /// cannot be read has the whole budget already.
  public static func reserved(_ status: Status) -> UInt64 {
    let machines = status.holders.count { $0.id != nil && $0.backend != "macos-native" }
    let (sum, isOver) = status.budget.heldMib.addingReportingOverflow(128 * UInt64(machines))
    return isOver ? .max : sum
  }

  /// The memory of the Mac, and what it leaves for runs.
  public static func mac(_ machine: Machine?) -> String {
    guard let machine else { return "its memory cannot be read, so runs go one at a time" }
    let pressure: String
    switch machine.pressure {
    case .normal: pressure = "normal"
    case .warning: pressure = "high"
    case .critical: pressure = "critical"
    }
    return "\(memory(machine.memoryMib)) · memory pressure \(pressure) · "
      + (machine.roomFor == 0 ? "no room for another run now" : "room for \(machine.roomFor) more")
  }

  /// What a run that waits is waiting for; empty when it did not say.
  public static func waitsFor(_ entry: Entry) -> String {
    switch entry.waitsFor {
    case .slot: return "for a run to end: no more may work at once"
    case .budget: return "for a run to end: they reserve all the memory they may"
    case .memory: return "for this Mac to have more memory available"
    case .pressure: return "for macOS to be less short of memory"
    case .native: return "for the macos-native run at work to end"
    case nil: return ""
    }
  }

  /// When a run in the queue began to work, or got its slot; nothing for one that waits.
  static func began(_ entry: Entry) -> Date? { moment(entry.startedAt) ?? moment(entry.heldSince) }

  /// `3 min ago` for a run that ended, `just now` within a second; empty when its end is not known, or is
  /// to come because the clock was set back.
  public static func ago(_ entry: Entry, now: Date) -> String {
    guard let ended = moment(entry.endedAt) else { return "" }
    let passed = now.timeIntervalSince(ended)
    if passed < -1 { return "" }
    return passed < 1 ? "just now" : duration(UInt64(passed * 1000)) + " ago"
  }

  /// When a run ended, in this machine's time; what the entry says when that is no moment.
  public static func moment(of entry: Entry) -> String {
    guard let ended = moment(entry.endedAt) else { return plain(entry.endedAt) }
    return ended.formatted(date: .abbreviated, time: .standard)
  }

  /// `512 bytes`, `1.5 KiB`, `3.0 MiB`, rounded down.
  public static func size(_ bytes: UInt64) -> String {
    if bytes < 1024 { return bytes == 1 ? "1 byte" : "\(bytes) bytes" }
    let (unit, name): (UInt64, String) = bytes < 1 << 20 ? (1 << 10, "KiB") : (1 << 20, "MiB")
    return "\(bytes / unit).\(bytes % unit * 10 / unit) \(name)"
  }

  /// What the caller says the run is for, in quotes since it is the caller's word. Empty with no command to show beside it.
  public static func said(of entry: Entry) -> String {
    let text = plain(entry.description, max: 120)
    return text.isEmpty || entry.argv?.isEmpty != false ? "" : "“\(text)”"
  }

  /// The command as one text, as a shell would take it: an item that is empty or has more than letters, digits and
  /// `@%+=:,./_-` stands in single quotes, so that where each item ends can be seen. It still is to go through
  /// `plain` or `visible`.
  public static func command(_ argv: [String]) -> String {
    argv.map { item in
      let isBare = !item.isEmpty && item.utf8.allSatisfy { bare.contains($0) }
      return isBare ? item : "'" + item.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }.joined(separator: " ")
  }

  private static let bare = Set(
    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789@%+=:,./_-".utf8)

  /// The moment `text` says in the one form the core writes: RFC 3339 in UTC with a `Z`, with no fraction or one
  /// of one to nine digits. Nothing for any other text.
  static func moment(_ text: String?) -> Date? {
    guard let text, text.utf8.last == UInt8(ascii: "Z") else { return nil }
    let parts = text.dropLast().split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
    let whole = parts[0] + "Z"
    // Written back and compared, since the formatter also takes other forms.
    guard let date = format.date(from: String(whole)), format.string(from: date) == whole else { return nil }
    guard parts.count == 2 else { return date }
    let digits = parts[1].utf8
    guard (1...9).contains(digits.count), digits.allSatisfy({ (0x30...0x39).contains($0) }),
      let fraction = Double("0." + parts[1])
    else { return nil }
    return date.addingTimeInterval(fraction)
  }

  /// Kept, since making one costs more than all it is then asked. It may be used from any thread.
  private nonisolated(unsafe) static let format = ISO8601DateFormatter()

  private static let marksKept = 2

  private static func isMark(_ scalar: Unicode.Scalar) -> Bool {
    switch scalar.properties.generalCategory {
    case .nonspacingMark, .spacingMark, .enclosingMark: return true
    default: return false
    }
  }

  /// Whether nothing on the screen says that `scalar` is there, or it moves what is around it.
  private static func hides(_ scalar: Unicode.Scalar) -> Bool {
    switch scalar.properties.generalCategory {
    case .control, .format, .surrogate, .privateUse, .unassigned, .lineSeparator, .paragraphSeparator:
      return true
    default:
      // The blank Braille pattern is a symbol to Unicode, and draws nothing.
      return scalar.properties.isDefaultIgnorableCodePoint || scalar.value == 0x2800
    }
  }
}
