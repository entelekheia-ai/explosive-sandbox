// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import XCTest

@testable import SandboxKit

final class ShownTests: XCTestCase {
  /// The cases of `hooks/pane.test.tsx`, whose `plain` this one is.
  func testPlainIsOneLineWithNothingHidden() {
    XCTAssertEqual(Shown.plain("a\u{1b}[31m\nb\u{202e}c\u{200b}d\u{2028}e"), "a [31m b c d e")
    XCTAssertEqual(Shown.plain(String(repeating: "x", count: 100), max: 10), "xxxxxxxxx…")
    XCTAssertEqual(Shown.plain(nil), "")
    XCTAssertEqual(Shown.plain("a\u{3164}b\u{115f}c\u{2800}d\u{034f}e\u{fe0f}"), "a b c d e")
    let marks = String(repeating: "\u{301}", count: 50)
    XCTAssertEqual(Array(Shown.plain("e\(marks)x").unicodeScalars), Array("e\u{301}\u{301}x".unicodeScalars))
  }

  func testPlainCountsCodePointsAndTrims() {
    XCTAssertEqual(Shown.plain("  a \r\n\t b\u{a0}\u{3000} "), "a b")
    XCTAssertEqual(Shown.plain(String(repeating: "x", count: 60) + "  \n").count, 60)
    XCTAssertEqual(Shown.plain(String(repeating: "x", count: 60) + " y"), String(repeating: "x", count: 59) + "…")
    XCTAssertEqual(Shown.plain("👩‍🚀👩‍🚀", max: 4).unicodeScalars.count, 4)
    XCTAssertEqual(Shown.plain("\u{202e}\u{200b}\u{0}"), "")
  }

  func testVisibleKeepsLinesAndShowsWhatHides() {
    XCTAssertEqual(Shown.visible("a\tb\nc  d"), "a\tb\nc  d")
    XCTAssertEqual(Shown.visible("\u{1b}[31mred\u{7}\u{7f}\u{0}"), "␛[31mred␇␡␀")
    XCTAssertEqual(Shown.visible("a\r\nb"), "a␍\nb")
    XCTAssertEqual(
      Shown.visible("x\u{202e}y\u{2066}\u{200b}\u{feff}\u{2028}\u{85}\u{e0041}\u{3164}\u{2800}\u{fe0f}"),
      "x⟨U+202E⟩y⟨U+2066⟩⟨U+200B⟩⟨U+FEFF⟩⟨U+2028⟩⟨U+0085⟩⟨U+E0041⟩⟨U+3164⟩⟨U+2800⟩⟨U+FE0F⟩")
    let markup = "**b** [x](https://a.example) `c` &lt; https://a.example ção 日本\u{3000}語 😀"
    XCTAssertEqual(Shown.visible(markup), markup)
    XCTAssertEqual(
      Array(Shown.visible("e\u{301}\u{301}\u{301}").unicodeScalars),
      Array("e\u{301}\u{301}⟨U+0301⟩".unicodeScalars))
  }

  /// Class: every code point. None that hides reaches the screen as itself.
  func testNoHiddenCharacterPasses() {
    let kept: Set<UInt32> = [9, 10]
    for value in (0...0x10FFFF as ClosedRange<UInt32>) where !kept.contains(value) {
      guard let scalar = Unicode.Scalar(value) else { continue }
      let hides: Bool
      switch scalar.properties.generalCategory {
      case .control, .format, .privateUse, .unassigned, .surrogate, .lineSeparator, .paragraphSeparator:
        hides = true
      default: hides = scalar.properties.isDefaultIgnorableCodePoint || value == 0x2800
      }
      let shown = Shown.visible(String(scalar)).unicodeScalars
      if shown.contains(scalar) == hides { return XCTFail("U+\(String(value, radix: 16)): \(hides)") }
    }
  }

  /// Four times the text takes about four times as long, and a mebibyte of the worst text is quick.
  func testVisibleIsLinear() {
    func seconds(_ text: String) -> Double {
      let start = Date()
      XCTAssertFalse(Shown.visible(text).isEmpty)
      return Date().timeIntervalSince(start)
    }
    let mebibyte = 1 << 20
    for unit in ["a", "\u{0}", "\u{200b}", "\u{301}", "é", "\u{1b}[0m\r\n"] {
      let whole = String(repeating: unit, count: mebibyte / unit.utf8.count)
      let quarter = String(repeating: unit, count: mebibyte / unit.utf8.count / 4)
      let (short, long) = (seconds(quarter), seconds(whole))
      print("visible, 1 MiB of \(unit.debugDescription): \(Int(long * 1000)) ms, a quarter: \(Int(short * 1000)) ms")
      XCTAssertLessThan(long, max(short, 0.01) * 12)
      XCTAssertLessThan(long, 3)
    }
  }

  func testDurations() {
    let cases: [(UInt64?, String)] = [
      (nil, ""), (0, "0 ms"), (999, "999 ms"), (1000, "1 s"), (59_999, "59 s"), (60_000, "1 min"),
      (3_599_999, "59 min"), (3_600_000, "1 h"), (86_399_999, "23 h"), (86_400_000, "1 d"),
      (.max, "213503982334 d"),
    ]
    for (ms, text) in cases { XCTAssertEqual(Shown.duration(ms), text) }
  }

  func testATimeThatCountsChangesEachSecondUnderAnHour() {
    let cases: [(UInt64?, String)] = [
      (nil, ""), (0, "0 s"), (999, "0 s"), (59_999, "59 s"), (60_000, "1 min 0 s"), (84_000, "1 min 24 s"),
      (3_599_999, "59 min 59 s"), (3_600_000, "1 h 0 min"), (86_399_999, "23 h 59 min"), (90_000_000, "1 d 1 h"),
    ]
    for (ms, text) in cases { XCTAssertEqual(Shown.counting(ms), text) }
  }

  func testAPeakThatIsAbsentIsNotZero() {
    XCTAssertEqual(Shown.peak(nil), "not measured")
    XCTAssertEqual(Shown.peak(0), "0 MiB")
    XCTAssertEqual(Shown.peak(48), "48 MiB")
  }

  func testNames() {
    XCTAssertEqual(Shown.name(of: entry()), "handbook")
    XCTAssertEqual(Shown.name(of: entry(project: "a\u{202e}b")), "a b")
    XCTAssertEqual(Shown.name(of: entry(project: nil)), "(unknown run)")
    XCTAssertEqual(Shown.name(of: entry(project: "\u{200b}")), "(unknown run)")
    XCTAssertEqual(Shown.name(of: entry(id: nil, project: nil)), "(a run that cannot be read)")
    for (unnamed, text) in [
      ("inline-files", "(inline files)"), ("unnamed-project", "(unnamed project)"),
      ("unreadable-spec", "(unreadable spec)"), ("a-later\nform", "(a-later form)"),
    ] {
      XCTAssertEqual(Shown.name(of: entry(project: "inline-files", unnamed: unnamed)), text)
    }
  }

  func testMarks() {
    func check(_ verdicts: [String?], _ mark: Mark) {
      for verdict in verdicts {
        XCTAssertEqual(Shown.mark(of: entry(verdict: verdict)), mark, "\(verdict ?? "nil")")
      }
    }
    check(["ok"], .ok)
    check(["refused", "interrupted"], .warning)
    check(["exit_nonzero", "oom", "timeout", "disk_limit", "pid_limit"], .error)
    check([nil, "", "a_later_verdict", "OK", "ok ", "ok\u{200b}", "\u{202e}ok"], .neutral)
    XCTAssertEqual(Shown.verdict(of: entry(verdict: "a_later_verdict")), "a_later_verdict")
    XCTAssertEqual(Shown.verdict(of: entry()), "unknown")
  }

  func testTimeLeft() {
    let start = "2026-12-10T14:03:13.123456789Z"
    let began = Shown.moment(start)!
    func left(_ after: TimeInterval, timeoutMs: UInt64? = 60_000, startedAt: String? = start) -> TimeLeft? {
      Shown.timeLeft(
        of: entry(heldSince: "2026-12-10T14:03:12Z", timeoutMs: timeoutMs, startedAt: startedAt),
        now: began.addingTimeInterval(after))
    }
    XCTAssertEqual(left(0), .left(ms: 60_000))
    XCTAssertEqual(left(45), .left(ms: 15_000))
    XCTAssertEqual(left(61), .left(ms: 0))
    // A clock that went back never adds to the timeout.
    XCTAssertEqual(left(-100), .left(ms: 60_000))
    XCTAssertEqual(left(1, startedAt: nil), .preparing)
    XCTAssertNil(left(1, timeoutMs: nil))
    XCTAssertNil(left(1, timeoutMs: nil, startedAt: nil))
    XCTAssertNil(left(1, startedAt: "soon"))
    XCTAssertEqual(left(1, timeoutMs: .max), .left(ms: .max - 1000))
    // A run that waits for a slot is not being prepared.
    XCTAssertNil(Shown.timeLeft(of: entry(timeoutMs: 60_000), now: began))
  }

  func testMoments() {
    XCTAssertEqual(Shown.moment("1970-01-01T00:00:01Z")?.timeIntervalSince1970, 1)
    XCTAssertEqual(Shown.moment("1970-01-01T00:00:01.5Z")?.timeIntervalSince1970, 1.5)
    XCTAssertEqual(Shown.moment("1970-01-01T00:00:01.250000000Z")?.timeIntervalSince1970, 1.25)
    for bad in [
      nil, "", "Z", "1970-01-01T00:00:01", "1970-01-01T00:00:01.Z", "1970-01-01T00:00:01.1234567890Z",
      "1970-01-01T00:00:01.-5Z", "1970-02-31T00:00:01Z", "1970-01-01T00:00:01+01:00Z", "1970-01-01 00:00:01Z",
      "1970-01-01T00:00:01.٣Z",
    ] { XCTAssertNil(Shown.moment(bad), bad ?? "nil") }
  }

  func testHowLongARunWorkedCountsFromItsCommandThenItsSlotThenTheCore() {
    let now = Shown.moment("2026-12-10T14:05:00Z")!
    let started = "2026-12-10T14:04:30Z"
    let held = "2026-12-10T14:04:00Z"
    XCTAssertEqual(Shown.worked(entry(heldSince: held, startedAt: started, elapsedMs: 7), now: now), 30_000)
    XCTAssertEqual(Shown.worked(entry(heldSince: held, elapsedMs: 7), now: now), 60_000)
    XCTAssertEqual(Shown.worked(entry(heldSince: "odd", elapsedMs: 7), now: now), 7)
    XCTAssertEqual(Shown.worked(entry(heldSince: "2027-01-01T00:00:00Z"), now: now), 0)
    XCTAssertNil(Shown.worked(entry(), now: now))
  }

  /// A slot is not a run at work until its entry says so.
  func testWhatASlotSaysOfItsCommand() {
    let held = "2026-12-10T14:04:00Z"
    let reserved = entry(heldSince: held)
    let preparing = entry(heldSince: held, timeoutMs: 1000)
    let running = entry(heldSince: held, timeoutMs: 1000, startedAt: held)
    XCTAssertEqual([reserved, preparing, running].map(Shown.work), [.unknown, .preparing, .running])
    XCTAssertEqual(Shown.title(ofHolders: [preparing, running]), "Running")
    XCTAssertEqual(Shown.title(ofHolders: [running, reserved]), "In a slot")
  }

  func testAgo() {
    let now = Shown.moment("2026-12-10T14:05:00Z")!
    XCTAssertEqual(Shown.ago(entry(endedAt: "2026-12-10T14:01:59Z"), now: now), "3 min ago")
    XCTAssertEqual(Shown.ago(entry(endedAt: "2026-12-10T14:05:00.5Z"), now: now), "just now")
    XCTAssertEqual(Shown.ago(entry(endedAt: "2026-12-10T15:00:00Z"), now: now), "", "the clock was set back")
    XCTAssertEqual(Shown.ago(entry(endedAt: "odd"), now: now), "")
  }

  func testSizes() {
    let sizes: [UInt64] = [0, 1, 1023, 1024, 1536, (1 << 20) - 1, 1 << 20, 3 << 20]
    XCTAssertEqual(
      sizes.map(Shown.size),
      ["0 bytes", "1 byte", "1023 bytes", "1.0 KiB", "1.5 KiB", "1023.9 KiB", "1.0 MiB", "3.0 MiB"])
  }

  func testACommandSaysWhereEachItemEnds() {
    XCTAssertEqual(Shown.command(["cargo", "test", "--jobs=2", "./a_b"]), "cargo test --jobs=2 ./a_b")
    XCTAssertEqual(
      Shown.command(["sh", "-c", "echo it's; rm x", "", "é"]), #"sh -c 'echo it'\''s; rm x' '' 'é'"#)
    XCTAssertNotEqual(Shown.command(["a b"]), Shown.command(["a", "b"]))
    XCTAssertEqual(Shown.command([]), "")
  }
}
