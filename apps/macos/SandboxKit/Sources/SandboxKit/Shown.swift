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

  /// The moment `text` says in the one form the core writes: RFC 3339 in UTC with a `Z`, with no fraction or one
  /// of one to nine digits. Nothing for any other text.
  static func moment(_ text: String?) -> Date? {
    guard let text, text.utf8.last == UInt8(ascii: "Z") else { return nil }
    let parts = text.dropLast().split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
    let whole = parts[0] + "Z"
    let format = ISO8601DateFormatter()
    // Written back and compared, since the formatter also takes other forms.
    guard let date = format.date(from: String(whole)), format.string(from: date) == whole else { return nil }
    guard parts.count == 2 else { return date }
    let digits = parts[1].utf8
    guard (1...9).contains(digits.count), digits.allSatisfy({ (0x30...0x39).contains($0) }),
      let fraction = Double("0." + parts[1])
    else { return nil }
    return date.addingTimeInterval(fraction)
  }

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
